//! Static evaluation of oxc expressions into `Val`, following Babel's `evaluate-path.js`.
//! `Ok(None)` is a Babel deopt (reason in `deopt`). `Err` is a hard error (Babel throws).

use crate::fx::{HashMap, HashSet};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use oxc_ast::ast::*;
use oxc_span::GetSpan;
use oxc_syntax::operator::{BinaryOperator, LogicalOperator, UnaryOperator};

use crate::builtins::{self, VALID_CALLEES};
use crate::css::{self, Rule};
use crate::diagnostics::{Res, StxErr};
pub use crate::imports::Imports;
use crate::imports::{BindKind, Bindings};
use crate::options::Opts;
use crate::value::{
  Obj, Val, is_index_key, js_order, js_pow, js_str, less_than, loose_eq, strict_eq, to_int32,
  to_number, to_primitive, to_uint32,
};
use stylex_css::utils::hash::create_hash;

mod callbacks;
mod calls;
mod files;
mod identifiers;
mod members;
mod operators;
mod stylex;

use callbacks::Live;
pub use callbacks::{
  HOST_OP, JsCaller, call_closure, call_js, host_op, host_string, with_js_caller,
};
use files::{CROSS_FILE_EVALUATES, FileExport, file_exports};
use members::{is_blocked, property_span};

// Babel's `evaluation-errors.js`.
pub const IMPORT_FILE_PARSING_ERROR: &str = "There was error when attempting to parse the imported file.\nPlease ensure that the 'babelrc' file is configured to be able to parse this file.\n";
pub const IMPORT_FILE_EVAL_ERROR: &str = "There was an error when attempting to evaluate the imported file.\nPlease ensure that the imported file is self-contained and does not rely on dynamic behavior.\n";
pub const PATH_WITHOUT_NODE: &str =
  "Unexpected error:\nCould not resolve the code being evaluated.\n";
pub const UNEXPECTED_MEMBER_LOOKUP: &str =
  "Unexpected error:\nCould not determine the property being accessed.\n";
pub const BLOCKED_PROPERTY_ACCESS: &str = "Access to this property is not allowed during compilation.\nAccessing prototype-chain properties such as 'constructor', '__proto__', or 'prototype'\nis blocked to prevent arbitrary code execution.\n";
pub const IMPORT_PATH_RESOLUTION_ERROR: &str = "Could not resolve the path to the imported file.\nPlease ensure that the theme file has a .stylex.js or .stylex.ts extension and follows the\nrules for defining variables:\n\nhttps://stylexjs.com/docs/learn/theming/defining-variables/#rules-when-defining-variables\n";
pub const NON_CONSTANT: &str = "Referenced value is not a constant.\n\n";
pub const USED_BEFORE_DECLARATION: &str = "Referenced value is used before declaration.\n\n";
pub const UNINITIALIZED_CONST: &str = "Referenced constant is not initialized.\n\n";
pub const UNDEFINED_CONST: &str = crate::diagnostics::UNDEFINED_CONST;
pub const OBJECT_METHOD: &str = "Unsupported object method.\n\n";
pub const UNKNOWN_ERROR: &str = "unknown error";
const STACK_OVERFLOW: &str = "Maximum call stack size exceeded";

pub fn unsupported_operator(op: &str) -> String {
  format!("Unsupported operator: {op}\n\n")
}
pub fn unsupported_expression(ty: &str) -> String {
  format!("Unsupported expression: {ty}\n\n")
}

pub struct Scope<'p, 'a> {
  pub imports: Imports,
  /// Top-level `const`/`let`/`var` initializers.
  pub consts: HashMap<String, &'p Expression<'a>>,
  /// Values the transform has computed (`defineVars` results, compiled `create` objects...).
  pub values: HashMap<String, Val>,
  /// Every name bound anywhere in the file (imports, functions, classes, variables).
  pub declared: HashSet<String>,
  /// Every binding with its scope, for Babel's `scope.getBinding`.
  pub bindings: Bindings<'p, 'a>,
  /// `.stylex` imports evaluation read (for `treeshakeCompensation`).
  pub used_imports: RefCell<crate::fx::IndexSet<(u32, (u32, u32))>>,
  /// Names exported through `export { a, b }`.
  pub exported: HashSet<String>,
  /// Primitive initializer values by (start, API, imports disabled). Keeps constant chains linear.
  pub const_cache: RefCell<HashMap<(u32, &'static str, bool), Val>>,
  /// Compiled dynamic namespaces, for a call in an evaluated position (a props() branch).
  pub dyn_calls: HashMap<String, HashMap<String, DynCall>>,
  /// Objects whose prototype is not `Object.prototype` (set by a `__proto__` key), with it.
  /// Holding the object keeps its address unique.
  pub protos: RefCell<Vec<(std::rc::Rc<Obj>, Val)>>,
  /// The text spans index (empty for a program the transform does not edit).
  pub code: &'a str,
}

/// What Babel's evaluator does when it calls a compiled dynamic style arrow.
#[derive(Clone, Debug)]
pub enum DynCall {
  /// It throws (a hoisted `_temp` it has no binding for, the unit wrapper call).
  Throw(&'static str),
  /// It runs the arrow text, whose free names are the file's at the `create()` call offset.
  Run(String, u32),
}

/// Why evaluation stopped: Babel's `deoptReason` and the span of its `deoptPath`.
#[derive(Clone, Debug)]
pub struct Deopt {
  pub reason: String,
  pub span: Option<(u32, u32)>,
}

#[derive(Clone)]
struct Closure<'a> {
  binds: usize,
  f: *const ArrowFunctionExpression<'a>,
  // The declaration offset uniquely identifies a parameter even in nested callbacks.
  params: Vec<u32>,
  captured: Vec<HashMap<u32, Val>>,
}

static EVAL_IDS: AtomicU32 = AtomicU32::new(1);

/// Reads of the current defineVars group during evaluation of one variable.
struct VarReads {
  group: std::rc::Rc<(String, String)>,
  keys: RefCell<crate::fx::IndexSet<String>>,
}

pub struct Eval<'s, 'p, 'a> {
  var_reads: Option<VarReads>,
  pub scope: &'s Scope<'p, 'a>,
  pub opts: &'s Opts,
  /// Rules registered while evaluating (inline `keyframes`).
  pub side: Vec<Rule>,
  depth: u32,
  resolving: Vec<u32>,
  /// The call that is the whole initializer of the binding being read, if it is one.
  binding_call: Option<oxc_span::Span>,
  /// Where the API call being compiled starts (`u32::MAX` when not known).
  call_start: u32,
  /// The initializer of the last declarator `resolve_ident` read, parentheses and all.
  last_init: std::cell::Cell<Option<&'p Expression<'a>>>,
  /// Names bound by an enclosing dynamic style function (never static).
  pub shadowed: HashSet<String>,
  /// The first reason evaluation stopped, as Babel words it.
  pub deopt: Option<Deopt>,
  /// Active parameter values keyed by their lexical binding.
  locals: Vec<HashMap<u32, Val>>,
  closures: Vec<Closure<'a>>,
  /// Initializer values in this Babel `evaluate()` call. Objects and functions share
  /// identity within this call, but a fresh evaluation gets its own instances.
  seen: HashMap<u32, Val>,
  id: u32,
  /// Babel's `disableImports` (props, defineConsts): imported names are not evaluated.
  pub disable_imports: bool,
  /// defineVars evaluates `stylex.types.color(v)` calls (inside function values a call made).
  pub types_calls: bool,
  /// Nodes that failed in this `evaluate()`. Babel deopts on them as "Currently evaluating".
  failed: Vec<(u32, u32)>,
  /// The API whose Babel visitor configured `evaluate()`. See `helper_allowed`.
  pub api: &'static str,
  /// Reads names the program does not bind from another program (a compiled dynamic style's file).
  outer: Option<&'s mut dyn FnMut(&str) -> Res<(Option<Val>, Option<Deopt>)>>,
}

/// A literal's value. Lone surrogates survive (`stylex_css::utils::lone`).
pub(crate) fn str_of(s: oxc_str::JSStr) -> String {
  s.as_str().map(String::from).unwrap_or_else(|| {
    let units: Vec<u16> = s.encode_utf16().collect();
    stylex_css::utils::lone::from_units(&units)
  })
}

fn sp(s: oxc_span::Span) -> (u32, u32) {
  (s.start, s.end)
}
fn babel_type(e: &Expression) -> &'static str {
  match e {
    Expression::BooleanLiteral(_) => "BooleanLiteral",
    Expression::NullLiteral(_) => "NullLiteral",
    Expression::NumericLiteral(_) => "NumericLiteral",
    Expression::BigIntLiteral(_) => "BigIntLiteral",
    Expression::RegExpLiteral(_) => "RegExpLiteral",
    Expression::StringLiteral(_) => "StringLiteral",
    Expression::TemplateLiteral(_) => "TemplateLiteral",
    Expression::Identifier(_) => "Identifier",
    Expression::Super(_) => "Super",
    Expression::ArrayExpression(_) => "ArrayExpression",
    Expression::ArrowFunctionExpression(_) => "ArrowFunctionExpression",
    Expression::AssignmentExpression(_) => "AssignmentExpression",
    Expression::AwaitExpression(_) => "AwaitExpression",
    Expression::BinaryExpression(_) => "BinaryExpression",
    Expression::CallExpression(_) => "CallExpression",
    Expression::ChainExpression(c) => match &c.expression {
      ChainElement::CallExpression(_) => "OptionalCallExpression",
      _ => "OptionalMemberExpression",
    },
    Expression::ClassExpression(_) => "ClassExpression",
    Expression::ConditionalExpression(_) => "ConditionalExpression",
    Expression::FunctionExpression(_) => "FunctionExpression",
    Expression::ImportExpression(_) => "ImportExpression",
    Expression::LogicalExpression(_) => "LogicalExpression",
    Expression::NewExpression(_) => "NewExpression",
    Expression::ObjectExpression(_) => "ObjectExpression",
    Expression::ParenthesizedExpression(_) => "ParenthesizedExpression",
    Expression::SequenceExpression(_) => "SequenceExpression",
    Expression::TaggedTemplateExpression(_) => "TaggedTemplateExpression",
    Expression::ThisExpression(_) => "ThisExpression",
    Expression::UnaryExpression(_) => "UnaryExpression",
    Expression::UpdateExpression(_) => "UpdateExpression",
    Expression::YieldExpression(_) => "YieldExpression",
    Expression::PrivateInExpression(_) => "BinaryExpression",
    Expression::JSXElement(_) => "JSXElement",
    Expression::JSXFragment(_) => "JSXFragment",
    Expression::TSAsExpression(_) => "TSAsExpression",
    Expression::TSSatisfiesExpression(_) => "TSSatisfiesExpression",
    Expression::TSTypeAssertion(_) => "TSTypeAssertion",
    Expression::TSNonNullExpression(_) => "TSNonNullExpression",
    Expression::TSInstantiationExpression(_) => "TSInstantiationExpression",
    Expression::V8IntrinsicExpression(_) => "V8IntrinsicExpression",
    Expression::StaticMemberExpression(_)
    | Expression::ComputedMemberExpression(_)
    | Expression::PrivateFieldExpression(_) => "MemberExpression",
    _ => "MetaProperty",
  }
}

impl<'s, 'p, 'a> Eval<'s, 'p, 'a> {
  pub fn new(scope: &'s Scope<'p, 'a>, opts: &'s Opts) -> Self {
    Eval {
      var_reads: None,
      scope,
      opts,
      side: vec![],
      depth: 0,
      resolving: vec![],
      binding_call: None,
      call_start: u32::MAX,
      last_init: Default::default(),
      shadowed: HashSet::default(),
      deopt: None,
      locals: vec![],
      closures: vec![],
      seen: HashMap::default(),
      id: EVAL_IDS.fetch_add(1, Ordering::Relaxed),
      disable_imports: false,
      types_calls: false,
      failed: vec![],
      api: "create",
      outer: None,
    }
  }

  /// An evaluator configured like Babel's visitor for `api` (`defineConsts` disables imports).
  pub fn for_api(scope: &'s Scope<'p, 'a>, opts: &'s Opts, api: &'static str) -> Self {
    let mut ev = Eval::new(scope, opts);
    ev.api = api;
    ev.disable_imports = matches!(
      api,
      "defineConsts" | "unstable_defineConstsNested" | "props" | "attrs" | "default"
    );
    ev
  }

  /// The error for a failed evaluation: Babel's deopt reason at its span, or `fallback`.
  pub fn error_or(&self, fallback: &str) -> StxErr {
    match &self.deopt {
      // A deopt path without a node (an array hole, `let x;`) gives Babel no code frame.
      Some(d) if !d.reason.is_empty() => StxErr::new(
        d.reason.clone(),
        d.span.or(Some(crate::diagnostics::NO_FRAME)),
      ),
      Some(d) => StxErr::new(
        fallback.to_string(),
        d.span.or(Some(crate::diagnostics::NO_FRAME)),
      ),
      None => StxErr::new(fallback.to_string(), None),
    }
  }

  /// Records a deopt (the first one wins, as in Babel) and returns "not static".
  fn fail(&mut self, reason: impl Into<String>, span: Option<(u32, u32)>) -> Res<Option<Val>> {
    if self.deopt.is_none() {
      self.deopt = Some(Deopt {
        reason: reason.into(),
        span,
      });
    }
    Ok(None)
  }

  fn unsupported(&mut self, e: &Expression<'a>) -> Res<Option<Val>> {
    self.fail(unsupported_expression(babel_type(e)), Some(sp(e.span())))
  }

  /// A separate Babel `evaluate()` call: its deopt does not leak into the current one.
  fn sub_eval(&mut self, e: &Expression<'a>) -> Res<(Option<Val>, Option<Deopt>)> {
    let saved = self.deopt.take();
    let r = self.eval(e);
    let d = std::mem::replace(&mut self.deopt, saved);
    Ok((r?, d))
  }

  /// A vars group's class name: the prefix and the hash of `file//export`.
  fn js_str(&self, v: &Val) -> String {
    js_str(v, &|f, e| self.proxy_hash(f, e))
  }

  /// An object key. A failed computed key gets the caller's fallback message, as in Babel.
  pub fn key_of(&mut self, key: &PropertyKey<'a>, computed: bool) -> Res<Option<String>> {
    if !computed {
      return Ok(Some(self.literal_key(key)));
    }
    let Some(e) = key.as_expression() else {
      return Ok(None);
    };
    match self.eval(e)? {
      Some(v) => Ok(Some(self.js_str(&v))),
      None => {
        if let Some(d) = &mut self.deopt {
          d.reason.clear();
        }
        Ok(None)
      },
    }
  }

  fn literal_key(&self, key: &PropertyKey<'a>) -> String {
    match key {
      PropertyKey::NumericLiteral(n) => stylex_css::utils::number::to_js_string(n.value),
      PropertyKey::BigIntLiteral(b) => b.value.to_string(),
      // A UTF-8 name copies straight in. Only a name with a lone surrogate needs `display`.
      k => k
        .static_name()
        .map(|n| match n.as_str() {
          Some(s) => s.to_string(),
          None => str_of(n.as_js_str()),
        })
        .unwrap_or_default(),
    }
  }

  pub(crate) fn track_vars(&mut self, file: &str, name: &str) {
    self.var_reads = Some(VarReads {
      group: std::rc::Rc::new((file.into(), name.into())),
      keys: RefCell::default(),
    });
  }

  pub(crate) fn take_var_reads(&mut self) -> crate::fx::IndexSet<String> {
    self
      .var_reads
      .as_ref()
      .map(|r| r.keys.take())
      .unwrap_or_default()
  }

  /// Track the proxy itself, so aliases, closure arguments and computed keys work
  /// without treating a shadowed binding or a skipped branch as a dependency.
  pub fn eval_call(&mut self, c: &CallExpression<'a>) -> Res<Option<Val>> {
    let api = self.scope.api(&c.callee).map(String::from);
    if api.as_deref() == Some("defaultMarker") {
      return Ok(Some(self.default_marker()));
    }
    Ok(None)
  }

  pub fn eval_member(&mut self, m: &MemberExpression<'a>) -> Res<Option<Val>> {
    if self.depth == 0 {
      self.deopt = None;
      self.failed.clear();
      self.seen.clear();
    }
    self.depth += 1;
    let r = self.member(m);
    self.depth -= 1;
    r
  }

  pub fn eval(&mut self, e: &Expression<'a>) -> Res<Option<Val>> {
    if self.depth == 0 {
      self.deopt = None;
      self.failed.clear();
      self.seen.clear();
    }
    if self.depth > 400 {
      return Err(builtins::thrown(STACK_OVERFLOW.into()));
    }
    let span = sp(e.span());
    if !self.failed.is_empty() && self.failed.contains(&span) {
      return self.fail(
        "Currently evaluating",
        Some(sp(e.without_parentheses().span())),
      );
    }
    self.depth += 1;
    let r = self.eval_inner(e);
    self.depth -= 1;
    if let Ok(None) = r {
      self.failed.push(span);
    }
    r
  }

  /// Babel starts a new `seen` map for array elements, a callee's object and arrow bodies.
  fn eval_fresh(&mut self, e: &Expression<'a>) -> Res<Option<Val>> {
    let saved = std::mem::take(&mut self.failed);
    let seen = std::mem::take(&mut self.seen);
    let r = self.eval(e);
    self.seen = seen;
    self.failed = saved;
    r
  }

  fn eval_inner(&mut self, e: &Expression<'a>) -> Res<Option<Val>> {
    Ok(Some(match e {
      Expression::StringLiteral(s) => Val::Str(str_of(s.value)),
      Expression::NumericLiteral(n) => Val::Num(n.value),
      Expression::BooleanLiteral(b) => Val::Bool(b.value),
      Expression::NullLiteral(_) => Val::Null,
      Expression::ParenthesizedExpression(p) => return self.eval(&p.expression),
      Expression::TSAsExpression(p) => return self.eval(&p.expression),
      Expression::TSSatisfiesExpression(p) => return self.eval(&p.expression),
      Expression::SequenceExpression(s) => match s.expressions.last() {
        Some(last) => return self.eval(last),
        None => return self.unsupported(e),
      },
      Expression::Identifier(id) => return self.ident(id),
      Expression::TemplateLiteral(t) => {
        let mut s = String::new();
        for (i, q) in t.quasis.iter().enumerate() {
          match q.value.cooked {
            Some(c) => s.push_str(&str_of(c)),
            None => s.push_str("undefined"),
          }
          if let Some(ex) = t.expressions.get(i) {
            match self.eval(ex)? {
              Some(v) => {
                let v = self.js_str(&v);
                builtins::check_joined_len([s.as_str(), v.as_str()].into_iter())?;
                s.push_str(&v);
              },
              None => return Ok(None),
            }
          }
        }
        Val::joined(s)
      },
      Expression::ConditionalExpression(c) => {
        let Some(t) = self.eval(&c.test)? else {
          return Ok(None);
        };
        return if t.truthy() {
          self.eval(&c.consequent)
        } else {
          self.eval(&c.alternate)
        };
      },
      Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => {
        return self.member(e.as_member_expression().unwrap());
      },
      Expression::PrivateFieldExpression(p) => {
        return self.fail(UNEXPECTED_MEMBER_LOOKUP, Some(sp(p.field.span)));
      },
      Expression::UnaryExpression(u) => return self.unary(u),
      Expression::ArrayExpression(a) => {
        let mut out = Vec::with_capacity(a.elements.len());
        for el in &a.elements {
          match el {
            ArrayExpressionElement::SpreadElement(s) => {
              return self.fail(unsupported_expression("SpreadElement"), Some(sp(s.span)));
            },
            ArrayExpressionElement::Elision(_) => return self.fail(PATH_WITHOUT_NODE, None),
            el => match self.eval_fresh(el.to_expression())? {
              Some(v) => out.push(v),
              None => return Ok(None),
            },
          }
        }
        Val::Arr(out.into())
      },
      Expression::ObjectExpression(o) => {
        let mut out = Obj::with_capacity_and_hasher(o.properties.len(), Default::default());
        let mut proto: Option<Val> = None;
        for p in &o.properties {
          match p {
            ObjectPropertyKind::ObjectProperty(p) => {
              if p.method || p.kind != PropertyKind::Init {
                return self.fail(OBJECT_METHOD, Some(sp(p.span)));
              }
              let k = if p.computed {
                let Some(ke) = p.key.as_expression() else {
                  return self.fail(UNEXPECTED_MEMBER_LOOKUP, Some(sp(p.key.span())));
                };
                match self.eval(ke)? {
                  Some(v) => self.js_str(&v),
                  None => return Ok(None),
                }
              } else {
                self.literal_key(&p.key)
              };
              let Some(v) = self.eval(&p.value)? else {
                return Ok(None);
              };
              self.set_key(&mut out, &mut proto, k, v);
            },
            ObjectPropertyKind::SpreadProperty(s) => match self.eval(&s.argument)? {
              Some(Val::Obj(m)) => {
                // `Object.assign`: each own key is set, `__proto__` included.
                for (k, v) in std::rc::Rc::unwrap_or_clone(m) {
                  self.set_key(&mut out, &mut proto, k, v);
                }
              },
              Some(Val::Arr(a)) => out.extend(a.entries()),
              Some(Val::Str(st)) => {
                for (i, c) in stylex_css::utils::lone::units(&st).enumerate() {
                  out.insert(
                    i.to_string(),
                    Val::Str(stylex_css::utils::lone::from_units(&[c])),
                  );
                }
              },
              Some(_) => {},
              None => return Ok(None),
            },
          }
        }
        let obj: std::rc::Rc<Obj> = js_order(out).into();
        if let Some(p) = proto {
          self.scope.protos.borrow_mut().push((obj.clone(), p));
        }
        Val::Obj(obj)
      },
      Expression::LogicalExpression(l) => return self.logical(l),
      Expression::BinaryExpression(b) => return self.binary(b),
      Expression::CallExpression(c) => return self.call(c),
      Expression::ArrowFunctionExpression(f) => {
        let params: Option<Vec<u32>> = f
          .params
          .items
          .iter()
          .map(|p| match (&p.pattern, &p.initializer) {
            (BindingPattern::BindingIdentifier(id), None) => Some(id.span.start),
            _ => None,
          })
          .collect();
        match params {
          Some(params) if f.get_expression().is_some() && f.params.rest.is_none() => {
            let idx = self.closures.len() as u32;
            self.closures.push(Closure {
              binds: 0,
              f: &**f as *const _,
              params,
              captured: self.locals.clone(),
            });
            Val::Closure(self.id, idx)
          },
          _ => return self.unsupported(e),
        }
      },
      _ => return self.unsupported(e),
    }))
  }
}

/// The call an initializer is, maybe in parentheses. Not one under a Flow cast, which the parser
/// sees blanked: `code` still has the type between the call and the `)`.
pub(crate) fn whole_call<'b, 'a>(
  mut e: &'b Expression<'a>,
  code: &str,
) -> Option<&'b CallExpression<'a>> {
  while let Expression::ParenthesizedExpression(p) = e {
    let gap = code.get(p.expression.span().end as usize..p.span.end as usize - 1);
    if !gap.is_none_or(only_comments) {
      return None;
    }
    e = &p.expression;
  }
  match e {
    Expression::CallExpression(c) => Some(c),
    _ => None,
  }
}

/// Whether `s` is only whitespace and comments.
fn only_comments(mut s: &str) -> bool {
  loop {
    s = s.trim_start();
    if let Some(rest) = s.strip_prefix("/*") {
      let Some(end) = rest.find("*/") else {
        return false;
      };
      s = &rest[end + 2..];
    } else if let Some(rest) = s.strip_prefix("//") {
      s = rest
        .find(['\n', '\r', '\u{2028}', '\u{2029}'])
        .map_or("", |i| &rest[i..]);
    } else {
      return s.is_empty();
    }
  }
}
