//! Static evaluation of oxc expressions into `Val`, following Babel's `evaluate-path.js`.
//! `Ok(None)` is a Babel deopt (reason in `deopt`). `Err` is a hard error (Babel throws).

use crate::fx::{HashMap, HashSet};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use oxc_ast::ast::*;
use oxc_span::GetSpan;
use oxc_syntax::operator::{BinaryOperator, LogicalOperator, UnaryOperator};

use crate::api::when_markers::{marker, when_call};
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

/// What Babel's `path.resolve()` returns for an identifier.
enum Resolved<'p, 'a> {
  /// An expression to evaluate (an initializer, or an identifier the chain stopped at).
  Expr(&'p Expression<'a>),
  /// A top-level name whose StyleX call the transform already compiled.
  Value(String),
  /// A path without a node (`let x;`).
  NoNode,
  /// A node evaluation refuses, with Babel's type name and its span.
  Node(&'static str, (u32, u32)),
}

#[derive(Clone)]
enum FileExport {
  Value(Val),
  Deopt(String),
  Error(String),
}

struct FileEntry {
  stamp: crate::fscache::Stamp,
  // The text it was parsed from. Windows stamps miss same-size edits that keep the mtime.
  source: String,
  key: String,
  exports: HashMap<String, FileExport>,
  parse_error: Option<String>,
}

/// Babel's `evaluateImportedFile` deopts on every file that parses. Flip once it evaluates them.
const CROSS_FILE_EVALUATES: bool = false;

thread_local! {
  static FILE_CACHE: RefCell<HashMap<PathBuf, FileEntry>> = RefCell::new(HashMap::default());
  static FILES_IN_PROGRESS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

/// Keeps a file on `FILES_IN_PROGRESS` until dropped, so a panic in its parse cleans up.
struct InProgress;

impl InProgress {
  /// `None` when the file is already in progress (an import cycle).
  fn enter(path: &PathBuf) -> Option<InProgress> {
    FILES_IN_PROGRESS.with(|f| {
      let mut f = f.borrow_mut();
      if f.contains(path) {
        return None;
      }
      f.push(path.clone());
      Some(InProgress)
    })
  }
}

impl Drop for InProgress {
  fn drop(&mut self) {
    FILES_IN_PROGRESS.with(|f| f.borrow_mut().pop());
  }
}

/// A value holding a host ref, which is only valid for one transform, so it is never cached.
fn contains_host_ref(v: &Val) -> bool {
  match v {
    Val::JsObj(..) | Val::JsFn(_) => true,
    Val::Arr(a) => a.values().any(contains_host_ref),
    Val::Obj(o) => o.values().any(contains_host_ref),
    _ => false,
  }
}

fn contains_closure(v: &Val) -> bool {
  match v {
    Val::Closure(..) => true,
    Val::Arr(a) => a.values().any(contains_closure),
    Val::Obj(o) => o.values().any(contains_closure),
    _ => false,
  }
}

/// Parses `path` and evaluates its `export const` declarations, once per file version.
fn file_exports(path: &PathBuf, opts: &Opts) -> Result<HashMap<String, FileExport>, String> {
  // Size, change times and inode, taken before the read (fscache).
  let stamp = crate::fscache::probe(path, crate::fscache::Mode::Content);
  let key = format!(
    "{}|{:?}|{}",
    opts.css.class_name_prefix,
    opts
      .module_resolution
      .as_ref()
      .map(|m| (&m.kind, &m.root_dir, &m.theme_file_extension)),
    opts.env.to_bridge_json()
  );
  let code = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
  let hit = FILE_CACHE.with(|c| {
    c.borrow().get(path).and_then(|e| {
      (e.stamp == stamp && e.source == code && e.key == key).then(|| match &e.parse_error {
        Some(m) => Err(m.clone()),
        None => Ok(e.exports.clone()),
      })
    })
  });
  if let Some(h) = hit {
    return h;
  }
  let mut file_opts = opts.clone();
  file_opts.filename = Some(path.to_string_lossy().into_owned());
  file_opts.host_parsed = false;
  let allocator = oxc_allocator::Allocator::default();
  let mut exports = HashMap::default();
  let parse_error = match crate::parse::parse(&allocator, &code, &file_opts) {
    Err(e) => Some(babel_parse_error(&code, &e, path)),
    // Babel deopts first, so evaluating would call env functions Babel never calls.
    Ok(_) if !CROSS_FILE_EVALUATES => None,
    Ok(ret) => {
      let program = &ret.ret.program;
      let scope = crate::imports::build_scope(program, &file_opts);
      for stmt in &program.body {
        let Statement::ExportDeclaration(e) = stmt else {
          continue;
        };
        let Declaration::VariableDeclaration(d) = &e.declaration else {
          continue;
        };
        for v in &d.declarations {
          let (BindingPattern::BindingIdentifier(id), Some(init)) = (&v.id, &v.init) else {
            continue;
          };
          let mut ev = Eval::new(&scope, &file_opts);
          let r = match ev.eval(init) {
            Ok(Some(v)) if !contains_closure(&v) && !contains_host_ref(&v) => FileExport::Value(v),
            Ok(Some(_)) => FileExport::Deopt(IMPORT_FILE_EVAL_ERROR.into()),
            Ok(None) => FileExport::Deopt(
              ev.deopt
                .map(|d| d.reason)
                .unwrap_or(IMPORT_FILE_EVAL_ERROR.into()),
            ),
            Err(e) => FileExport::Error(e.msg),
          };
          exports.insert(id.name.to_string(), r);
        }
      }
      None
    },
  };
  // A file changed within the timestamp resolution can change again and keep its stamp.
  if !stamp.is_racy() {
    FILE_CACHE.with(|c| {
      c.borrow_mut().insert(
        path.clone(),
        FileEntry {
          stamp,
          source: code,
          key,
          exports: exports.clone(),
          parse_error: parse_error.clone(),
        },
      )
    });
  }
  match parse_error {
    Some(m) => Err(m),
    None => Ok(exports),
  }
}

/// The error Babel's `parseSync` throws for a file that does not parse, with its code frame.
fn babel_parse_error(code: &str, e: &StxErr, path: &std::path::Path) -> String {
  // The offset of the first error: the Flow front end reports one, otherwise ask oxc.
  let mut offset = e.span.map(|s| s.0);
  let mut msg = e
    .msg
    .split('\n')
    .next()
    .unwrap_or("")
    .trim_start_matches("oxc parse error: ")
    .to_string();
  // Early errors already end in Babel's ` (line:column)`; it is added again below.
  if e.span.is_some()
    && let Some((m, pos)) = msg.rsplit_once(" (")
    && pos.strip_suffix(')').is_some_and(|p| {
      p.split(':')
        .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
  {
    msg = m.to_string();
  }
  if offset.is_none() {
    let allocator = oxc_allocator::Allocator::default();
    let st = oxc_span::SourceType::from_path(path).unwrap_or_else(|_| oxc_span::SourceType::jsx());
    let ret = oxc_parser::Parser::new(&allocator, code, st).parse();
    if let Some(d) = ret.diagnostics.errors().next() {
      if let Some(e) = crate::early::from_parse_error(d, code) {
        offset = Some(e.at);
        msg = e.msg;
      } else {
        offset = d.labels.first().map(|l| l.offset());
        msg = d.message.to_string();
      }
    }
  }
  let Some(off) = offset else {
    return format!("unknown: {msg}");
  };
  let (line, col) = crate::code_frame::line_col(code, off as usize);
  let index = stylex_css::utils::lone::units(&code[..(off as usize).min(code.len())]).count();
  // After NUL, the position in the imported file, which js/main.js makes the error's `loc`.
  format!(
    "unknown: {msg} ({line}:{col})\n\n{}\u{0}parse:{line}:{col}:{index}",
    crate::code_frame::code_frame(code, line, col)
  )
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

fn is_blocked(key: &str) -> bool {
  matches!(key, "constructor" | "__proto__" | "prototype")
}

/// The key of a member with a static property, borrowed from the AST when it can be.
fn static_key<'m>(m: &'m MemberExpression) -> Option<std::borrow::Cow<'m, str>> {
  use std::borrow::Cow;
  match m {
    MemberExpression::StaticMemberExpression(s) => Some(Cow::Borrowed(s.property.name.as_str())),
    MemberExpression::ComputedMemberExpression(c) => match c.expression.without_parentheses() {
      Expression::StringLiteral(s) => Some(match s.value.as_str() {
        Some(v) => Cow::Borrowed(v),
        None => Cow::Owned(str_of(s.value)),
      }),
      Expression::NumericLiteral(n) => {
        Some(Cow::Owned(stylex_css::utils::number::to_js_string(n.value)))
      },
      _ => None,
    },
    _ => None,
  }
}

/// True when `static_key` has a key for `m` (no allocation).
fn has_static_key(m: &MemberExpression) -> bool {
  match m {
    MemberExpression::StaticMemberExpression(_) => true,
    MemberExpression::ComputedMemberExpression(c) => matches!(
      c.expression.without_parentheses(),
      Expression::StringLiteral(_) | Expression::NumericLiteral(_)
    ),
    _ => false,
  }
}

fn property_span(m: &MemberExpression) -> (u32, u32) {
  match m {
    MemberExpression::StaticMemberExpression(s) => sp(s.property.span),
    MemberExpression::ComputedMemberExpression(c) => sp(c.expression.without_parentheses().span()),
    MemberExpression::PrivateFieldExpression(p) => sp(p.field.span),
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

  /// Whether Babel's visitor for `self.api` passes `helper` to `evaluate()`.
  fn helper_allowed(&self, helper: &str) -> bool {
    api_helper(self.api, helper)
  }

  /// Whether Babel has already replaced the `defaultMarker()` call `c` with its value, as its
  /// traversal does on reaching one before the API call it is compiling.
  fn marker_replaced(&self, helper: &str, c: &CallExpression<'a>) -> bool {
    helper == "defaultMarker" && self.api != "defineConsts" && c.span.end <= self.call_start
  }

  /// Evaluates the arguments of the API call `c` (see `marker_replaced`).
  pub fn at(mut self, c: &CallExpression<'a>) -> Self {
    self.call_start = c.span.start;
    self
  }

  /// Whether Babel's own visitor for `helper` has already replaced `c` with its value: a
  /// `keyframes()` or `positionTry()` before the API call, the whole initializer of a binding read.
  fn compiled_before(&self, helper: &str, c: &CallExpression<'a>) -> bool {
    matches!(helper, "keyframes" | "positionTry")
      && self.binding_call == Some(c.span)
      && c.span.end <= self.call_start
  }

  /// The argument of a `keyframes()` or `positionTry()` call. One that Babel compiled before
  /// (see `compiled_before`) is evaluated as that declaration's own API evaluated it.
  fn eval_api_arg(&mut self, api: &'static str, c: &CallExpression<'a>) -> Res<Option<Val>> {
    let Some(ex) = c.arguments.first().and_then(|a| a.as_expression()) else {
      return self.unsupported_call(c);
    };
    if !self.compiled_before(api, c) {
      return self.eval(ex);
    }
    let outer = (self.api, self.call_start);
    (self.api, self.call_start) = (api, c.span.start);
    let v = self.eval(ex);
    (self.api, self.call_start) = outer;
    // Babel's own compile of that declaration has already failed.
    if let Ok(None) = v {
      return crate::diagnostics::bail_at(&crate::diagnostics::non_static(api), sp(c.span));
    }
    v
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
  fn proxy_hash(&self, file: &str, export: &str) -> String {
    [
      self.opts.css.class_name_prefix.as_str(),
      &create_hash(&[file, "//", export].concat()),
    ]
    .concat()
  }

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
  fn proxy_get(&self, group: &std::rc::Rc<(String, String)>, key: &str) -> Val {
    let (file, export) = (group.0.as_str(), group.1.as_str());
    if let Some(reads) = &self.var_reads
      && std::rc::Rc::ptr_eq(group, &reads.group)
      && !matches!(key, "__IS_PROXY" | "__varGroupHash__" | "toString")
    {
      reads.keys.borrow_mut().insert(key.to_owned());
    }
    if key == "__varGroupHash__" {
      return Val::Str(self.proxy_hash(file, export));
    }
    if key == "__IS_PROXY" {
      return Val::Bool(true);
    }
    if key.starts_with("--") {
      return Val::Str(["var(", key, ")"].concat());
    }
    let export_id = [file, "//", export].concat();
    let name = stylex_css::utils::hash::create_authored_or_hashed_key(
      &self.opts.css.class_name_prefix,
      &export_id,
      key,
    );
    Val::Str(["var(--", &name, ")"].concat())
  }

  /// `object[key]` for objects, arrays and proxies. `None` for other values.
  pub fn get_member(&self, obj: &Val, key: &str) -> Option<Val> {
    match obj {
      Val::Obj(o) => Some(o.get(key).cloned().unwrap_or(Val::Undefined)),
      Val::Arr(a) => key
        .parse::<usize>()
        .ok()
        .map(|i| a.read(i).clone())
        .or_else(|| a.named(key).cloned()),
      Val::VarsProxy(p) => Some(self.proxy_get(p, key)),
      _ => None,
    }
  }

  /// The prototype of an object literal's value when it is not `Object.prototype`.
  fn proto_of(&self, o: &std::rc::Rc<Obj>) -> Option<Val> {
    let protos = self.scope.protos.borrow();
    if protos.is_empty() {
      return None;
    }
    protos
      .iter()
      .find(|(x, _)| std::rc::Rc::ptr_eq(x, o))
      .map(|(_, p)| p.clone())
  }

  /// Whether `Object.prototype`'s `__proto__` setter is on a chain (`None` is `Object.prototype`).
  fn proto_setter(&self, proto: &Option<Val>) -> bool {
    let mut cur = proto.clone();
    for _ in 0..10_000 {
      match cur {
        None => return true,
        Some(Val::Null) => return false,
        Some(Val::Obj(o)) => cur = self.proto_of(&o),
        // Arrays, functions and host objects inherit from `Object.prototype`.
        Some(_) => return true,
      }
    }
    false
  }

  /// `obj[key] = value` on an object literal being built.
  fn set_key(&self, out: &mut Obj, proto: &mut Option<Val>, key: String, value: Val) {
    if key == "__proto__" && !out.contains_key("__proto__") && self.proto_setter(proto) {
      // The setter takes an object or null and ignores anything else.
      if matches!(value, Val::Null) || !value.is_primitive() {
        *proto = Some(value);
      }
      return;
    }
    // A repeated key keeps its first position and takes the last value, as in JS.
    out.insert(key, value);
  }

  fn get_prop(&self, obj: &Val, key: &str) -> Res<Val> {
    Ok(match obj {
      Val::Undefined | Val::Null => {
        return builtins::type_error(format!(
          "Cannot read properties of {} (reading '{key}')",
          if matches!(obj, Val::Null) {
            "null"
          } else {
            "undefined"
          }
        ));
      },
      Val::Str(s) => {
        if key == "length" {
          Val::Num(stylex_css::utils::lone::units(s).count() as f64)
        } else if is_index_key(key) {
          let i: usize = key.parse().unwrap();
          stylex_css::utils::lone::units(s)
            .nth(i)
            .map(|c| Val::Str(stylex_css::utils::lone::from_units(&[c])))
            .unwrap_or(Val::Undefined)
        } else {
          Val::Undefined
        }
      },
      Val::Arr(a) => {
        if key == "length" {
          Val::Num(a.len() as f64)
        } else if is_index_key(key) {
          a.read(key.parse::<usize>().unwrap()).clone()
        } else {
          a.named(key).cloned().unwrap_or(Val::Undefined)
        }
      },
      Val::Obj(o) => match o.get(key) {
        Some(v) => v.clone(),
        None => match self.proto_of(o) {
          Some(p @ (Val::Obj(_) | Val::Arr(_))) => return self.get_prop(&p, key),
          _ => Val::Undefined,
        },
      },
      Val::VarsProxy(p) => self.proxy_get(p, key),
      // Babel's evaluated arrow is its `evaluatedFn` closure, `(...args) => {...}`.
      Val::Closure(owner, idx) if *owner == self.id => {
        let closure = &self.closures[*idx as usize];
        match key {
          "length" => Val::Num(0.0),
          "name" => Val::Str("bound ".repeat(closure.binds) + "evaluatedFn"),
          "__stylexParamCount" if closure.binds == 0 => Val::Num(closure.params.len() as f64),
          _ => Val::Undefined,
        }
      },
      // Host values are read live, as Babel reads them.
      Val::JsObj(id, _) | Val::JsFn(id) => host_op(&[
        Val::Str("get".into()),
        Val::Num(f64::from(*id)),
        Val::Str(key.into()),
      ])?,
      _ => Val::Undefined,
    })
  }

  pub fn eval_call(&mut self, c: &CallExpression<'a>) -> Res<Option<Val>> {
    let api = self.scope.api(&c.callee).map(String::from);
    if api.as_deref() == Some("defaultMarker") {
      return Ok(Some(self.default_marker()));
    }
    Ok(None)
  }

  fn default_marker(&self) -> Val {
    let m = format!("{}-default-marker", self.opts.css.class_name_prefix);
    let mut o = Obj::default();
    o.insert(m.clone(), Val::Str(m));
    o.insert("$$css".into(), Val::Bool(true));
    Val::Obj(o.into())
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

  fn env_obj(&self) -> Val {
    self.opts.env.clone()
  }

  fn ident(&mut self, id: &IdentifierReference<'a>) -> Res<Option<Val>> {
    self.ident_at(id.name.as_str(), id.span)
  }

  fn local(&self, name: &str, pos: u32) -> Option<&Val> {
    if self.locals.is_empty() {
      return None;
    }
    let decl = self.scope.bindings.lookup(name, pos)?.decl.0;
    self.locals.iter().rev().find_map(|frame| frame.get(&decl))
  }

  fn ident_at(&mut self, name: &str, span: oxc_span::Span) -> Res<Option<Val>> {
    let pos = span.start;
    let here = Some(sp(span));
    if let Some(v) = self.local(name, pos) {
      return Ok(Some(v.clone()));
    }
    match self.scope.stylex_ident(name, pos, 0) {
      Some(crate::imports::StylexRef::Api("env")) => return Ok(Some(self.env_obj())),
      Some(crate::imports::StylexRef::Namespace) => {
        let mut o = Obj::default();
        o.insert("env".into(), self.env_obj());
        return Ok(Some(Val::Obj(o.into())));
      },
      _ => {},
    }
    let Some(b) = self.scope.bindings.lookup(name, pos) else {
      if let Some(outer) = self.outer.as_mut() {
        let (v, d) = outer(name)?;
        if self.deopt.is_none() {
          self.deopt = d;
        }
        return Ok(v);
      }
      if self.shadowed.contains(name) {
        return self.fail(unsupported_expression("Identifier"), here);
      }
      return match name {
        "undefined" => Ok(Some(Val::Undefined)),
        "Infinity" => Ok(Some(Val::Num(f64::INFINITY))),
        "NaN" => Ok(Some(Val::Num(f64::NAN))),
        _ => self.fail(UNDEFINED_CONST, here),
      };
    };
    let b = b.clone();
    let top_level = b.scope == (0, u32::MAX);
    // Babel checks the binding first, so a mutated compiled `create` object does not evaluate.
    if top_level && (b.violated || b.mutated) && self.scope.values.contains_key(name) {
      return self.fail(NON_CONSTANT, Some(b.decl));
    }
    if top_level
      && let Some(reads) = &self.var_reads
      && reads.group.1 == name
    {
      return Ok(Some(Val::VarsProxy(reads.group.clone())));
    }
    // Values the transform computed for top-level names (compiled `create` objects...).
    if top_level && let Some(v) = self.scope.values.get(name) {
      return Ok(Some(v.clone()));
    }
    match b.kind {
      BindKind::ImportNamed if !self.disable_imports => {
        if let Some((file, export)) = self.scope.imports.vars.get(name) {
          if let Some(src) = self.scope.imports.var_sources.get(name) {
            self.scope.used_imports.borrow_mut().insert(*src);
          }
          return Ok(Some(Val::VarsProxy(std::rc::Rc::new((
            file.clone(),
            export.clone(),
          )))));
        }
        if let Some((path, export)) = self.scope.imports.files.get(name) {
          let (path, export) = (path.clone(), export.clone());
          return self.import_file(name, &path, &export, b.decl);
        }
        return self.fail(IMPORT_PATH_RESOLUTION_ERROR, Some(b.decl));
      },
      BindKind::ImportDefault => return self.fail(IMPORT_FILE_EVAL_ERROR, Some(b.decl)),
      _ => {},
    }
    if b.violated || b.mutated {
      return self.fail(NON_CONSTANT, Some(b.decl));
    }
    if pos < b.decl.1 {
      return self.fail(USED_BEFORE_DECLARATION, Some(b.decl));
    }
    if matches!(name, "undefined" | "Infinity" | "NaN") {
      return self.fail(UNINITIALIZED_CONST, Some(b.decl));
    }
    let mut visited = vec![];
    match self.resolve_ident(name, sp(span), &mut visited) {
      // `path.resolve()` came back to the identifier itself.
      None => self.fail(UNDEFINED_CONST, here),
      Some(Resolved::Expr(init)) => {
        if let Expression::Identifier(other) = init
          && other.span == span
        {
          return self.fail(UNDEFINED_CONST, here);
        }
        let key = init.span().start;
        if self.resolving.contains(&key) {
          return self.fail("Currently evaluating", Some(sp(init.span())));
        }
        if let Some(v) = self.seen.get(&key) {
          return Ok(Some(v.clone()));
        }
        // Closure arguments can change what an initializer means, so only share
        // primitive results across calls when there are no parameters in scope.
        let cache_key = (key, self.api, self.disable_imports);
        // Re-evaluate shared initializers to record each variable's own dependencies.
        let cacheable = self.locals.is_empty() && self.var_reads.is_none();
        if cacheable && let Some(v) = self.scope.const_cache.borrow().get(&cache_key) {
          return Ok(Some(v.clone()));
        }
        let side = self.side.len();
        let failed = self.failed.len();
        self.resolving.push(key);
        // A call here is a declarator's whole initializer, maybe in parentheses (not a cast).
        let call = self
          .last_init
          .get()
          .and_then(|e| whole_call(e, self.scope.code))
          .filter(|c| c.span == init.span())
          .map(|c| c.span);
        let outer = std::mem::replace(&mut self.binding_call, call);
        let r = self.eval(init);
        self.binding_call = outer;
        self.resolving.pop();
        // A value that met a failure is not cached. Babel records the failure again on each read.
        if self.side.len() == side
          && self.failed.len() == failed
          && let Ok(Some(v)) = &r
        {
          if cacheable && v.is_primitive() {
            self
              .scope
              .const_cache
              .borrow_mut()
              .insert(cache_key, v.clone());
          } else {
            self.seen.insert(key, v.clone());
          }
        }
        r
      },
      Some(Resolved::Value(n)) => Ok(self.scope.values.get(&n).cloned()),
      Some(Resolved::NoNode) => self.fail(PATH_WITHOUT_NODE, None),
      Some(Resolved::Node(ty, span)) => {
        // Babel leaves a failed node in `seen`, so the next read is `Currently evaluating`.
        if self.failed.contains(&span) {
          return self.fail("Currently evaluating", Some(span));
        }
        self.failed.push(span);
        self.fail(unsupported_expression(ty), Some(span))
      },
    }
  }

  /// Babel's `_resolve` for an identifier. `None` is `_resolve` returning `undefined`.
  fn resolve_ident(
    &self,
    name: &str,
    at: (u32, u32),
    visited: &mut Vec<(u32, u32, u8)>,
  ) -> Option<Resolved<'p, 'a>> {
    if visited.contains(&(at.0, at.1, 0)) {
      return None;
    }
    visited.push((at.0, at.1, 0));
    let b = self.scope.bindings.lookup(name, at.0)?;
    if b.violated {
      return None;
    }
    if b.scope == (0, u32::MAX) && self.scope.values.contains_key(name) {
      // Babel has already replaced the StyleX call with its compiled object.
      return Some(Resolved::Value(name.to_string()));
    }
    let ret = match b.kind {
      BindKind::ImportNamed
      | BindKind::ImportDefault
      | BindKind::ImportNamespace
      | BindKind::Unresolvable => {
        return None;
      },
      BindKind::Var(Some(init)) => {
        if visited.contains(&(b.decl.0, b.decl.1, 1)) {
          Resolved::Node("VariableDeclarator", b.decl)
        } else {
          visited.push((b.decl.0, b.decl.1, 1));
          self.last_init.set(Some(init));
          self.resolve_expr(init, visited)
        }
      },
      BindKind::Var(None) => Resolved::NoNode,
      BindKind::Pattern(_) => Resolved::Node("VariableDeclarator", b.decl),
      BindKind::Other(ty) => Resolved::Node(ty, b.decl),
    };
    // `this.find(p => p.node === ret.node)`: the reference sits inside what it resolved to.
    let ret_span = match &ret {
      Resolved::Expr(e) => Some(sp(e.span())),
      Resolved::Node(_, s) => Some(*s),
      _ => None,
    };
    if let Some(s) = ret_span
      && s.0 <= at.0
      && at.1 <= s.1
    {
      return None;
    }
    Some(ret)
  }

  /// Babel's `resolve()` on an expression: `_resolve(path) || path`.
  fn resolve_expr(
    &self,
    e: &'p Expression<'a>,
    visited: &mut Vec<(u32, u32, u8)>,
  ) -> Resolved<'p, 'a> {
    let inner = e.without_parentheses();
    if let Expression::Identifier(id) = inner {
      if self.local(id.name.as_str(), id.span.start).is_some() {
        return Resolved::Expr(inner);
      }
      let at = sp(id.span);
      if visited.contains(&(at.0, at.1, 2)) {
        return Resolved::Expr(inner);
      }
      visited.push((at.0, at.1, 2));
      if let Some(r) = self.resolve_ident(id.name.as_str(), at, visited) {
        return r;
      }
    }
    Resolved::Expr(inner)
  }

  /// A named import under `experimental_crossFileParsing`: the other file's `export const`.
  fn import_file(
    &mut self,
    local: &str,
    path: &PathBuf,
    export: &str,
    decl: (u32, u32),
  ) -> Res<Option<Val>> {
    let Some(_in_progress) = InProgress::enter(path) else {
      return self.fail(IMPORT_FILE_EVAL_ERROR, Some(decl));
    };
    let r = file_exports(path, self.opts);
    let exports = match r {
      Ok(e) => e,
      Err(msg) => return Err(builtins::thrown(msg)),
    };
    if !CROSS_FILE_EVALUATES {
      return self.fail(IMPORT_FILE_PARSING_ERROR, Some(decl));
    }
    let v = match exports.get(export) {
      None => Val::Undefined,
      Some(FileExport::Value(v)) => v.clone(),
      Some(FileExport::Deopt(reason)) => return self.fail(reason.clone(), Some(decl)),
      Some(FileExport::Error(msg)) => return Err(builtins::thrown(msg.clone())),
    };
    if let Some(src) = self.scope.imports.var_sources.get(local) {
      self.scope.used_imports.borrow_mut().insert(*src);
    }
    Ok(Some(v))
  }

  /// The value a top-level computed name holds, by reference (no clone of large objects).
  fn value_ref(&self, e: &Expression<'a>) -> Option<&'s Val> {
    let Expression::Identifier(o) = e.without_parentheses() else {
      return None;
    };
    let name = o.name.as_str();
    let b = self.scope.bindings.lookup(name, o.span.start)?;
    if b.scope != (0, u32::MAX) || b.violated || b.mutated {
      return None;
    }
    self.scope.values.get(name)
  }

  fn member(&mut self, m: &MemberExpression<'a>) -> Res<Option<Val>> {
    let mut chain: Vec<&MemberExpression<'a>> = vec![m];
    let mut base: &Expression<'a> = m.object();
    while let Some(inner) = base.without_parentheses().as_member_expression() {
      chain.push(inner);
      base = inner.object();
    }
    chain.reverse();
    // How many innermost levels have static keys (Babel's `getFullMemberPath`).
    let static_levels = chain.iter().take_while(|l| has_static_key(l)).count();
    let mut cur: Val;
    let mut start = 0;
    if let Some(v) = self.value_ref(base) {
      // Index a computed value in place for the first level instead of cloning it whole.
      let l = chain[0];
      let key: std::borrow::Cow<str> = match l {
        MemberExpression::ComputedMemberExpression(c) => match self.eval(&c.expression)? {
          Some(k) => self.js_str(&k).into(),
          None => return Ok(None),
        },
        _ => match static_key(l) {
          Some(k) => k,
          None => return self.fail(UNEXPECTED_MEMBER_LOOKUP, Some(property_span(l))),
        },
      };
      if is_blocked(&key) {
        return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(l)));
      }
      cur = self.get_prop(v, &key)?;
      start = 1;
    } else {
      cur = match self.eval(base)? {
        Some(v) => v,
        None => return Ok(None),
      };
      if let Val::VarsProxy(p) = &cur
        && static_levels >= 2
      {
        let parts: Vec<std::borrow::Cow<str>> = chain[..static_levels]
          .iter()
          .map(|l| static_key(l).unwrap())
          .collect();
        cur = self.proxy_get(p, &parts.join("."));
        start = static_levels;
      }
    }
    for l in &chain[start..] {
      let key: std::borrow::Cow<str> = match l {
        MemberExpression::ComputedMemberExpression(c) => match self.eval(&c.expression)? {
          Some(k) => self.js_str(&k).into(),
          None => return Ok(None),
        },
        MemberExpression::StaticMemberExpression(s) => s.property.name.as_str().into(),
        MemberExpression::PrivateFieldExpression(p) => {
          return self.fail(UNEXPECTED_MEMBER_LOOKUP, Some(sp(p.field.span)));
        },
      };
      if is_blocked(&key) {
        return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(l)));
      }
      cur = self.get_prop(&cur, &key)?;
    }
    Ok(Some(cur))
  }

  fn unary(&mut self, u: &UnaryExpression<'a>) -> Res<Option<Val>> {
    if u.operator == UnaryOperator::Void {
      return Ok(Some(Val::Undefined));
    }
    if u.operator == UnaryOperator::Typeof
      && matches!(
        u.argument.without_parentheses(),
        Expression::ArrowFunctionExpression(_)
          | Expression::FunctionExpression(_)
          | Expression::ClassExpression(_)
      )
    {
      return Ok(Some(Val::Str("function".into())));
    }
    let Some(v) = self.eval(&u.argument)? else {
      return Ok(None);
    };
    let ps = |f: &str, e: &str| self.proxy_hash(f, e);
    Ok(Some(match u.operator {
      UnaryOperator::LogicalNot => Val::Bool(!v.truthy()),
      UnaryOperator::UnaryPlus => Val::Num(to_number(&to_primitive(&v, &ps))),
      UnaryOperator::UnaryNegation => Val::Num(-to_number(&to_primitive(&v, &ps))),
      UnaryOperator::BitwiseNot => {
        Val::Num(f64::from(!to_int32(to_number(&to_primitive(&v, &ps)))))
      },
      UnaryOperator::Typeof => Val::Str(v.type_of().into()),
      UnaryOperator::Void => Val::Undefined,
      UnaryOperator::Delete => return self.fail(unsupported_operator("delete"), Some(sp(u.span))),
    }))
  }

  fn binary(&mut self, b: &BinaryExpression<'a>) -> Res<Option<Val>> {
    let Some(l) = self.eval(&b.left)? else {
      return Ok(None);
    };
    let Some(r) = self.eval(&b.right)? else {
      return Ok(None);
    };
    let ps = |f: &str, e: &str| self.proxy_hash(f, e);
    let num = |v: &Val| to_number(&to_primitive(v, &ps));
    use BinaryOperator as B;
    Ok(Some(match b.operator {
      B::Addition => {
        let (pl, pr) = (to_primitive(&l, &ps), to_primitive(&r, &ps));
        if matches!(pl, Val::Str(_)) || matches!(pr, Val::Str(_)) {
          let mut s = js_str(&pl, &ps);
          let r = js_str(&pr, &ps);
          builtins::check_joined_len([s.as_str(), r.as_str()].into_iter())?;
          s.push_str(&r);
          Val::joined(s)
        } else {
          Val::Num(to_number(&pl) + to_number(&pr))
        }
      },
      B::Subtraction => Val::Num(num(&l) - num(&r)),
      B::Multiplication => Val::Num(num(&l) * num(&r)),
      B::Division => Val::Num(num(&l) / num(&r)),
      B::Remainder => {
        let (x, y) = (num(&l), num(&r));
        Val::Num(if y.is_infinite() && x.is_finite() {
          x
        } else {
          x % y
        })
      },
      B::Exponential => Val::Num(js_pow(num(&l), num(&r))),
      B::LessThan => Val::Bool(less_than(&l, &r, &ps) == Some(true)),
      B::GreaterThan => Val::Bool(less_than(&r, &l, &ps) == Some(true)),
      B::LessEqualThan => Val::Bool(less_than(&r, &l, &ps) == Some(false)),
      B::GreaterEqualThan => Val::Bool(less_than(&l, &r, &ps) == Some(false)),
      B::Equality => Val::Bool(loose_eq(&l, &r, &ps)),
      // Babel's evaluator implements `!=` as `!==`.
      B::Inequality | B::StrictInequality => Val::Bool(!strict_eq(&l, &r)),
      B::StrictEquality => Val::Bool(strict_eq(&l, &r)),
      B::BitwiseOR => Val::Num(f64::from(to_int32(num(&l)) | to_int32(num(&r)))),
      B::BitwiseAnd => Val::Num(f64::from(to_int32(num(&l)) & to_int32(num(&r)))),
      B::BitwiseXOR => Val::Num(f64::from(to_int32(num(&l)) ^ to_int32(num(&r)))),
      B::ShiftLeft => Val::Num(f64::from(
        to_int32(num(&l)).wrapping_shl(to_uint32(num(&r)) & 31),
      )),
      B::ShiftRight => Val::Num(f64::from(to_int32(num(&l)) >> (to_uint32(num(&r)) & 31))),
      B::ShiftRightZeroFill => Val::Num(f64::from(to_uint32(num(&l)) >> (to_uint32(num(&r)) & 31))),
      B::In => {
        let key = js_str(&l, &ps);
        match &r {
          Val::Obj(o) => Val::Bool(o.contains_key(&key)),
          Val::Arr(a) => Val::Bool(a.has_own(&key)),
          Val::Closure(..) => Val::Bool(
            builtins::has_method(&r, &key) || !matches!(self.get_prop(&r, &key)?, Val::Undefined),
          ),
          Val::VarsProxy(..) | Val::JsFn(_) => Val::Bool(false),
          v => {
            return builtins::type_error(format!(
              "Cannot use 'in' operator to search for '{}' in {}",
              crate::value::v8_name(&l, &ps),
              js_str(v, &ps)
            ));
          },
        }
      },
      B::Instanceof => match &r {
        Val::JsFn(_) | Val::Closure(..) => Val::Bool(false),
        r if r.is_primitive() => {
          return builtins::type_error("Right-hand side of 'instanceof' is not an object".into());
        },
        _ => return builtins::type_error("Right-hand side of 'instanceof' is not callable".into()),
      },
    }))
  }

  fn logical(&mut self, l: &LogicalExpression<'a>) -> Res<Option<Val>> {
    // Babel evaluates both sides, each with its own confidence.
    let (left, ld) = self.sub_eval(&l.left)?;
    // An unexecuted read does not introduce a dependency on another variable.
    if self.var_reads.is_some()
      && let Some(v) = &left
      && match l.operator {
        LogicalOperator::Or => v.truthy(),
        LogicalOperator::And => !v.truthy(),
        LogicalOperator::Coalesce => !matches!(v, Val::Null | Val::Undefined),
      }
    {
      return Ok(left);
    }
    let (right, rd) = self.sub_eval(&l.right)?;
    let decided = match (&left, l.operator) {
      (Some(lv), LogicalOperator::Or) if lv.truthy() || right.is_some() => Some(if lv.truthy() {
        lv.clone()
      } else {
        right.clone().unwrap()
      }),
      (Some(lv), LogicalOperator::And) if !lv.truthy() || right.is_some() => {
        Some(if !lv.truthy() {
          lv.clone()
        } else {
          right.clone().unwrap()
        })
      },
      (Some(lv), LogicalOperator::Coalesce) => {
        let nullish = matches!(lv, Val::Null | Val::Undefined);
        // `!!(left ?? rightConfident)`: a falsy non-nullish left fails, as in Babel.
        if (nullish && right.is_some()) || (!nullish && lv.truthy()) {
          Some(if nullish {
            right.clone().unwrap()
          } else {
            lv.clone()
          })
        } else {
          None
        }
      },
      _ => None,
    };
    if let Some(v) = decided {
      return Ok(Some(v));
    }
    if left.is_none() {
      let reason = ld.map(|d| d.reason).unwrap_or(UNKNOWN_ERROR.into());
      return self.fail(reason, Some(sp(l.left.without_parentheses().span())));
    }
    if right.is_none() {
      let reason = rd.map(|d| d.reason).unwrap_or(UNKNOWN_ERROR.into());
      return self.fail(reason, Some(sp(l.right.without_parentheses().span())));
    }
    self.fail(UNKNOWN_ERROR, Some(sp(l.span)))
  }

  fn eval_args(&mut self, args: &oxc_allocator::Vec<'a, Argument<'a>>) -> Res<Option<Vec<Val>>> {
    let mut out = Vec::with_capacity(args.len());
    for a in args {
      match a {
        Argument::SpreadElement(s) => {
          self.fail(unsupported_expression("SpreadElement"), Some(sp(s.span)))?;
          return Ok(None);
        },
        a => match self.eval(a.to_expression())? {
          Some(v) => out.push(v),
          None => return Ok(None),
        },
      }
    }
    Ok(Some(out))
  }

  /// The parameter count of a closure this evaluator made, if `f` is one.
  pub(crate) fn closure_arity(&self, f: &Val) -> Option<usize> {
    match f {
      Val::Closure(owner, idx) if *owner == self.id => {
        let closure = &self.closures[*idx as usize];
        Some(if closure.binds == 0 {
          closure.params.len()
        } else {
          0
        })
      },
      _ => None,
    }
  }

  /// Calls a closure this evaluator made with no arguments (defineVars function values).
  pub(crate) fn call_no_args(&mut self, f: &Val) -> Res<Val> {
    self.call_value(f, vec![])
  }

  fn call_value(&mut self, f: &Val, args: Vec<Val>) -> Res<Val> {
    match f {
      Val::Closure(owner, idx) if *owner == self.id => {
        let c = &self.closures[*idx as usize];
        let body_fn = c.f;
        let mut frame = HashMap::default();
        for (i, p) in c.params.iter().enumerate() {
          frame.insert(*p, args.get(i).cloned().unwrap_or(Val::Undefined));
        }
        let mut locals = c.captured.clone();
        locals.push(frame);
        // Valid: closures only come from arrows in the program this evaluator walks.
        let f: &ArrowFunctionExpression<'a> = unsafe { &*body_fn };
        let Some(body) = f.get_expression() else {
          return Err(builtins::thrown(NON_CONSTANT.into()));
        };
        let saved_locals = std::mem::replace(&mut self.locals, locals);
        let saved_deopt = self.deopt.take();
        let saved_resolving = std::mem::take(&mut self.resolving);
        let r = self.eval_fresh(body);
        self.locals = saved_locals;
        self.resolving = saved_resolving;
        let d = std::mem::replace(&mut self.deopt, saved_deopt);
        match r? {
          Some(v) => Ok(v),
          None => Err(builtins::thrown(
            d.map(|d| d.reason).unwrap_or(NON_CONSTANT.into()),
          )),
        }
      },
      Val::JsFn(id) => {
        let id = *id;
        // The callback may call this evaluator's closures (`call_closure`).
        let me: *mut Self = self;
        let _live = Live::push(self.id, me.cast());
        match call_js(id, &args) {
          Some(Ok(v)) => Ok(v),
          Some(Err(msg)) => Err(builtins::thrown(msg)),
          None => Err(builtins::thrown(
            "stylex.env functions need the JS host callback (js/main.js callJs)".into(),
          )),
        }
      },
      Val::Obj(o) if matches!(o.get("fn"), Some(Val::JsFn(_) | Val::Closure(..))) => {
        let inner = o.get("fn").cloned().unwrap();
        self.call_value(&inner, args)
      },
      _ => builtins::type_error("func.apply is not a function".into()),
    }
  }

  fn builtin_static(&mut self, obj: &str, method: Option<&str>, args: Vec<Val>) -> Res<Val> {
    if obj == "Object" && method == Some("hasOwn") && matches!(args.first(), Some(Val::Closure(..)))
    {
      return self.closure_has_own(&args[0], args.get(1));
    }
    let me: *mut Self = self;
    // Array.from on a live JS iterable can call a mapper from the compiled file.
    let _live = self.live_callback(me, &args);
    let mut call = |f: &Val, a: Vec<Val>| unsafe { (*me).call_value(f, a) };
    let ps = |f: &str, e: &str| unsafe { (*me).proxy_hash(f, e) };
    builtins::call_static(obj, method, &args, &mut call, &ps)
  }

  fn builtin_method(&mut self, this: &Val, name: &str, args: Vec<Val>) -> Res<Val> {
    if let Val::Closure(owner, idx) = this
      && *owner == self.id
    {
      // Arrow functions ignore the thisArg of call, apply and bind.
      let mut rest = args.iter().skip(1);
      return match name {
        "call" => self.call_value(this, rest.cloned().collect()),
        "apply" => self.call_value(
          this,
          self.apply_args(rest.next(), self.closures[*idx as usize].params.len())?,
        ),
        "bind" => {
          // Capture the leading parameters on a fresh closure. Later calls
          // (or another bind) supply only the remaining parameters.
          let mut bound = self.closures[*idx as usize].clone();
          bound.binds += 1;
          let n = rest.len().min(bound.params.len());
          if n > 0 {
            bound
              .captured
              .push(bound.params.drain(..n).zip(rest.cloned()).collect());
          }
          let idx = self.closures.len() as u32;
          self.closures.push(bound);
          Ok(Val::Closure(self.id, idx))
        },
        "hasOwnProperty" => self.closure_has_own(this, args.first()),
        "toString" if self.closures[*idx as usize].binds > 0 => {
          Ok(Val::Str("function () { [native code] }".into()))
        },
        "toString" => Ok(Val::Str(crate::value::CLOSURE_SOURCE.into())),
        "valueOf" => Ok(this.clone()),
        _ => builtins::type_error(format!("this.{name} is not a function")),
      };
    }
    let me: *mut Self = self;
    // A regular expression replacement can call a closure through the host.
    let _live = self.live_callback(me, &args);
    let mut call = |f: &Val, a: Vec<Val>| unsafe { (*me).call_value(f, a) };
    let ps = |f: &str, e: &str| unsafe { (*me).proxy_hash(f, e) };
    builtins::call_method(this, name, &args, &mut call, &ps)
  }

  fn closure_has_own(&self, f: &Val, key: Option<&Val>) -> Res<Val> {
    let key = js_str(key.unwrap_or(&Val::Undefined), &|file, export| {
      self.proxy_hash(file, export)
    });
    Ok(Val::Bool(!matches!(
      self.get_prop(f, &key)?,
      Val::Undefined
    )))
  }

  fn live_callback(&self, me: *mut Self, args: &[Val]) -> Option<Live> {
    matches!(args, [Val::JsObj(..), Val::Closure(..), ..]).then(|| Live::push(self.id, me.cast()))
  }

  /// Function.prototype.apply reads indexed properties, even on non-iterable objects.
  fn apply_args(&self, list: Option<&Val>, params: usize) -> Res<Vec<Val>> {
    match list {
      None | Some(Val::Null | Val::Undefined) => Ok(vec![]),
      Some(v) if v.is_primitive() => {
        builtins::type_error("CreateListFromArrayLike called on non-object".into())
      },
      Some(Val::Arr(a)) => Ok(a.elements().take(params).cloned().collect()),
      Some(obj) => {
        let len = to_number(&self.get_prop(obj, "length")?) as usize;
        // Supported arrows have no rest parameter. Don't allocate based on an arbitrary length.
        (0..len.min(params))
          .map(|i| self.get_prop(obj, &i.to_string()))
          .collect()
      },
    }
  }

  fn call(&mut self, c: &CallExpression<'a>) -> Res<Option<Val>> {
    if let Some(f) = self
      .scope
      .helper(&c.callee, "when")
      .filter(|_| self.api == "create")
    {
      let Some(args) = self.eval_args(&c.arguments)? else {
        return Ok(None);
      };
      let Some(Val::Str(pseudo)) = args.first() else {
        return self.unsupported_call(c);
      };
      let m = match args.get(1) {
        None | Some(Val::Undefined | Val::Null) => stylex_css::utils::when::Marker {
          class_name_prefix: Some(self.opts.css.class_name_prefix.clone()),
          ..Default::default()
        },
        Some(m) => marker(m, self),
      };
      let r = when_call(f, pseudo, &m);
      return match r {
        Ok(s) => Ok(Some(Val::Str(s))),
        // host: Babel throws when() selector errors as plain errors (no frame).
        Err(e) => crate::diagnostics::plain(crate::diagnostics::bail(&e)),
      };
    }
    let api = self
      .scope
      .api(&c.callee)
      .filter(|a| {
        self.helper_allowed(a) || self.compiled_before(a, c) || self.marker_replaced(a, c)
      })
      .map(String::from);
    match api.as_deref() {
      Some("unstable_conditional") => {
        let Some(ex) = c.arguments.first().and_then(|a| a.as_expression()) else {
          return self.unsupported_call(c);
        };
        return self.eval(ex);
      },
      Some("defaultMarker") => return Ok(Some(self.default_marker())),
      Some("firstThatWorks") => {
        let Some(args) = self.eval_args(&c.arguments)? else {
          return Ok(None);
        };
        return Ok(Some(css::first_that_works(args)));
      },
      Some("positionTry") => {
        let Some(v) = self.eval_api_arg("positionTry", c)? else {
          return Ok(None);
        };
        let Val::Obj(style) = v else {
          return self.unsupported_call(c);
        };
        let (name, inj) = crate::api::position_try::stylex_position_try(&style, self.opts)?;
        // Read through a binding that compiled it, the rule is already out.
        if self.helper_allowed("positionTry") && !self.side.iter().any(|(n, _)| n == &name) {
          self.side.push((name.clone(), inj));
        }
        return Ok(Some(Val::Str(name)));
      },
      Some("keyframes") => {
        let Some(v) = self.eval_api_arg("keyframes", c)? else {
          return Ok(None);
        };
        let Val::Obj(frames) = v else {
          return self.unsupported_call(c);
        };
        let (name, inj) = crate::api::keyframes::stylex_keyframes(&frames, self.opts)?;
        if self.helper_allowed("keyframes") && !self.side.iter().any(|(n, _)| n == &name) {
          self.side.push((name.clone(), inj));
        }
        return Ok(Some(Val::Str(name)));
      },
      _ => {},
    }
    if self.types_calls
      && let Some(name) = self.scope.helper(&c.callee, "types")
    {
      let Some(arg) = c.arguments.first().and_then(|a| a.as_expression()) else {
        return self.unsupported_call(c);
      };
      let Some(v) = self.eval(arg)? else {
        return Ok(None);
      };
      return match crate::api::vars::make_type(name, &v) {
        Some(t) => Ok(Some(t)),
        None => self.unsupported_call(c),
      };
    }
    let callee = c.callee.without_parentheses();
    let pos = c.span.start;
    // Babel calls the compiled arrow, after `styles` evaluates (it fails if the file mutates it).
    // `styles.fill(x)` itself counts as a mutation (`isMutated` counts array methods).
    if let Some(m) = callee.as_member_expression()
      && let Expression::Identifier(o) = m.object().without_parentheses()
      && let Some(prop) = m
        .static_property_name()
        .and_then(|n| n.as_str().map(String::from))
      && let Some(call) = self
        .scope
        .dyn_calls
        .get(o.name.as_str())
        .and_then(|ns| ns.get(&prop))
        .cloned()
      && self
        .scope
        .bindings
        .lookup(o.name.as_str(), o.span.start)
        .is_some_and(|b| b.scope == (0, u32::MAX) && !b.violated && !b.mutated)
    {
      let Some(args) = self.eval_args(&c.arguments)? else {
        return Ok(None);
      };
      return match call {
        DynCall::Throw(msg) => Err(builtins::thrown(msg.to_string())),
        DynCall::Run(text, at) => run_compiled_arrow(&text, at, args, self),
      };
    }
    // What Babel's `func` and `context` end up as.
    enum Func {
      Value(Val),
      Global(&'static str),
      Static(&'static str, String),
      Method(Val, String),
      UnboundNumberMethod(String),
    }
    let mut func: Option<Func> = None;
    match callee {
      Expression::Identifier(id) => {
        let name = id.name.as_str();
        if !self.scope.bindings.is_bound(name, id.span.start)
          && let Some(g) = VALID_CALLEES.iter().find(|g| **g == name)
        {
          func = Some(Func::Global(g));
        } else {
          match self.eval(callee)? {
            Some(v) => func = Some(Func::Value(v)),
            None => return self.fail(NON_CONSTANT, Some(sp(id.span))),
          }
        }
      },
      _ => {
        if let Some(m) = callee.as_member_expression() {
          let object = m.object().without_parentheses();
          let prop_ident = match m {
            MemberExpression::StaticMemberExpression(s) => Some(s.property.name.as_str()),
            _ => None,
          };
          let prop_str = match m {
            MemberExpression::ComputedMemberExpression(cm) => match &cm.expression {
              Expression::StringLiteral(s) => Some(str_of(s.value)),
              _ => None,
            },
            _ => None,
          };
          if let (Expression::Identifier(o), Some(p)) = (object, prop_ident)
            && let Some(g) = VALID_CALLEES.iter().find(|g| **g == o.name.as_str())
            && !self.scope.bindings.is_bound(o.name.as_str(), o.span.start)
            && builtins::is_valid_callee_method(g, p)
          {
            func = Some(Func::Static(g, p.to_string()));
          }
          if func.is_none()
            && let Some(p) = prop_ident
          {
            match object {
              Expression::StringLiteral(s) => {
                if is_blocked(p) {
                  return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(m)));
                }
                let this = Val::Str(str_of(s.value));
                if builtins::has_method(&this, p) {
                  func = Some(Func::Method(this, p.to_string()));
                }
              },
              Expression::NumericLiteral(n) => {
                if is_blocked(p) {
                  return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(m)));
                }
                if builtins::has_method(&Val::Num(n.value), p) {
                  func = Some(Func::UnboundNumberMethod(p.to_string()));
                }
              },
              _ => {},
            }
          }
          if func.is_none()
            && let Some(p) = prop_ident.map(String::from).or(prop_str)
          {
            // A separate `evaluate()`: a failure here is not the call's reason.
            let saved = self.deopt.take();
            let obj = self.eval_fresh(m.object());
            self.deopt = saved;
            if let Some(obj) = obj? {
              if is_blocked(&p) {
                return self.fail(BLOCKED_PROPERTY_ACCESS, Some(property_span(m)));
              }
              let own = match &obj {
                Val::Obj(o) => o.get(&p).cloned(),
                _ => None,
              };
              func = Some(match own {
                Some(v) => Func::Value(v),
                None if builtins::has_method(&obj, &p) => Func::Method(obj, p),
                None => Func::Value(self.get_prop(&obj, &p)?),
              });
            }
          }
        }
      },
    }
    let _ = pos;
    let func = match func {
      Some(Func::Value(v)) if !v.truthy() => None,
      f => f,
    };
    let Some(func) = func else {
      return self.unsupported_call(c);
    };
    let Some(args) = self.eval_args(&c.arguments)? else {
      return Ok(None);
    };
    let v = match func {
      Func::Value(f) => self.call_value(&f, args)?,
      Func::Global(g) => self.builtin_static(g, None, args)?,
      Func::Static(g, m) => self.builtin_static(g, Some(&m), args)?,
      Func::Method(this, m) => self.builtin_method(&this, &m, args)?,
      Func::UnboundNumberMethod(m) => {
        return builtins::type_error(builtins::unbound_number_method(&m));
      },
    };
    Ok(Some(v))
  }

  fn unsupported_call(&mut self, c: &CallExpression<'a>) -> Res<Option<Val>> {
    self.fail(unsupported_expression("CallExpression"), Some(sp(c.span)))
  }
}

/// Calls a JS function by id with evaluated arguments. Built by the host from the napi callback.
pub type JsCaller<'a> = dyn Fn(u32, &[Val]) -> Result<Val, String> + 'a;

thread_local! {
  static JS_CALLER: std::cell::Cell<Option<*const JsCaller<'static>>> =
    const { std::cell::Cell::new(None) };
}

/// Runs `f` with `caller` installed for this thread. Restores the previous one, even on unwind.
pub fn with_js_caller<R>(caller: &JsCaller<'_>, f: impl FnOnce() -> R) -> R {
  struct Reset(Option<*const JsCaller<'static>>);
  impl Drop for Reset {
    fn drop(&mut self) {
      JS_CALLER.with(|c| c.set(self.0));
    }
  }
  // SAFETY: the pointer is only dereferenced inside `f`, which `caller` outlives.
  let ptr: *const JsCaller<'static> = unsafe { std::mem::transmute(caller as *const JsCaller<'_>) };
  let _reset = Reset(JS_CALLER.with(|c| c.replace(Some(ptr))));
  f()
}

thread_local! {
  /// Evaluators waiting on a JS callback, innermost last, by id.
  static LIVE: RefCell<Vec<(u32, *mut ())>> = const { RefCell::new(Vec::new()) };
}

struct Live;

impl Live {
  fn push(id: u32, eval: *mut ()) -> Live {
    LIVE.with(|l| l.borrow_mut().push((id, eval)));
    Live
  }
}

impl Drop for Live {
  fn drop(&mut self) {
    LIVE.with(|l| l.borrow_mut().pop());
  }
}

/// Runs closure `idx` of evaluator `owner` for a JS callback. The evaluator waits up the stack.
pub fn call_closure(owner: u32, idx: u32, args: Vec<Val>) -> Result<Val, String> {
  let Some(ptr) = LIVE.with(|l| {
    l.borrow()
      .iter()
      .rev()
      .find(|(id, _)| *id == owner)
      .map(|&(_, p)| p)
  }) else {
    return Err("A function from a StyleX file can only be called while the file compiles.".into());
  };
  // SAFETY: the evaluator is suspended in `call_value`, waiting on the callback that runs
  // this, and touches nothing of its own until the callback returns. Only lifetimes change.
  let eval = unsafe { &mut *ptr.cast::<Eval<'static, 'static, 'static>>() };
  eval
    .call_value(&Val::Closure(owner, idx), args)
    .map_err(|e| e.msg)
}

/// The id js/main.js reads as a request on a host value, not a function to call.
pub const HOST_OP: u32 = u32::MAX;

/// A request on host values, answered by js/main.js: `["get", id, key]`, `["string", id]`,
/// or `["static", "Object", name, ...args]` with the live values.
pub fn host_op(args: &[Val]) -> Res<Val> {
  match call_js(HOST_OP, args) {
    Some(Ok(v)) => Ok(v),
    Some(Err(msg)) => Err(builtins::thrown(msg)),
    None => Err(builtins::thrown(
      "host values need the JS host callback (js/main.js callJs)".into(),
    )),
  }
}

/// `String(value)` for a host value.
pub fn host_string(id: u32) -> String {
  match host_op(&[Val::Str("string".into()), Val::Num(f64::from(id))]) {
    Ok(Val::Str(s)) => s,
    _ => "[object Object]".into(),
  }
}

/// Calls JS function `id`. `None` when no caller is installed.
pub fn call_js(id: u32, args: &[Val]) -> Option<Result<Val, String>> {
  let ptr = JS_CALLER.with(std::cell::Cell::get)?;
  // SAFETY: see `with_js_caller`.
  Some(unsafe { (*ptr)(id, args) })
}

/// Runs a compiled dynamic style arrow on evaluated arguments, as Babel does in a props() branch.
fn run_compiled_arrow(
  text: &str,
  at: u32,
  args: Vec<Val>,
  file: &mut Eval<'_, '_, '_>,
) -> Res<Option<Val>> {
  let opts = file.opts;
  let allocator = oxc_allocator::Allocator::default();
  let src = allocator.alloc_str(&format!("const __f = {text};"));
  let ret = oxc_parser::Parser::new(&allocator, src, oxc_span::SourceType::mjs()).parse();
  let program = if ret.diagnostics.errors().next().is_none() {
    ret.program
  } else {
    // Parameter types (`(v: number) => ...`): parse it as the file is parsed, types and all.
    match crate::parse::parse(&allocator, src, opts) {
      Ok(p) => p.ret.program,
      Err(_) => return Ok(None),
    }
  };
  let Some(Statement::VariableDeclaration(d)) = program.body.first() else {
    return Ok(None);
  };
  let Some(init) = d.declarations.first().and_then(|d| d.init.as_ref()) else {
    return Ok(None);
  };
  let mut outer = move |name: &str| {
    let saved = file.deopt.take();
    let v = file.ident_at(name, oxc_span::Span::new(at, at));
    let d = std::mem::replace(&mut file.deopt, saved);
    Ok((v?, d))
  };
  let scope = crate::imports::build_scope(&program, opts);
  let mut ev = Eval::new(&scope, opts);
  ev.outer = Some(&mut outer);
  let Some(f) = ev.eval(init)? else {
    return Ok(None);
  };
  ev.call_value(&f, args).map(Some)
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

/// Whether Babel's visitor for `api` passes `helper` to `evaluate()`.
fn api_helper(api: &str, helper: &str) -> bool {
  match api {
    "create" => matches!(
      helper,
      "firstThatWorks" | "keyframes" | "positionTry" | "defaultMarker"
    ),
    "defineVars" | "createTheme" | "unstable_defineVarsNested" | "unstable_createThemeNested" => {
      matches!(helper, "keyframes" | "positionTry" | "unstable_conditional")
    },
    "keyframes" | "positionTry" => helper == "firstThatWorks",
    "viewTransitionClass" => matches!(helper, "firstThatWorks" | "keyframes"),
    "props" | "attrs" | "default" => helper == "defaultMarker",
    _ => false,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_panic_during_an_imported_file_leaves_it_not_in_progress() {
    let path = PathBuf::from("/app/src/a.stylex.js");
    let r = std::panic::catch_unwind(|| {
      let _g = InProgress::enter(&path).unwrap();
      panic!("parse");
    });
    assert!(r.is_err());
    assert!(FILES_IN_PROGRESS.with(|f| f.borrow().is_empty()));
    let g = InProgress::enter(&path);
    assert!(g.is_some());
    assert!(InProgress::enter(&path).is_none());
  }
}
