//! Dynamic styles, as in `stylex.create({ root: (color) => ({ color }) })`.

use crate::fx::IndexMap;
use oxc_ast::ast::*;
use oxc_span::GetSpan;
use oxc_syntax::operator::{BinaryOperator, LogicalOperator, UnaryOperator};
use stylex_css::constants::{
  length_units::LENGTH_UNITS, number_properties::NUMBER_PROPERTY_SUFFIXIES,
};
use stylex_css::css::common::get_number_suffix;
use stylex_css::utils::hash::create_hash;

use stylex_css::order::constants::legacy_expand_shorthands_order;

use crate::css::{ClassPaths, Compiled, Injectable, TRawValue};
use crate::diagnostics::{Res, bail};
use crate::eval::Eval;
use crate::value::{Obj, Val, js_key, js_string};

pub const ONLY_NAMED_PARAMETERS: &str = "Only named parameters are allowed in Dynamic Style functions. Destructuring, spreading or default values are not allowed.";

pub struct InlineStyle<'b, 'a> {
  pub var_name: String,
  pub path: Vec<String>,
  pub expr: &'b Expression<'a>,
}

/// Babel's `inlineStyles[varName] = ...`. A repeat keeps its first slot and the last expression.
fn set_inline<'b, 'a>(inline: &mut Vec<InlineStyle<'b, 'a>>, style: InlineStyle<'b, 'a>) {
  match inline.iter_mut().find(|s| s.var_name == style.var_name) {
    Some(slot) => *slot = style,
    None => inline.push(style),
  }
}

pub struct DynFn<'b, 'a> {
  pub params_text: String,
  pub inline: Vec<InlineStyle<'b, 'a>>,
}

pub type DynFns<'b, 'a> = IndexMap<String, DynFn<'b, 'a>>;

/// The first top-level `,` in `text[from..limit]`, or `limit`. Runs over the Flow-typed original.
fn annotation_end(text: &str, from: usize, limit: usize) -> usize {
  let b = text.as_bytes();
  let end = limit.min(b.len());
  let mut depth = 0i32;
  let mut i = from;
  while i < end {
    match b[i] {
      b',' if depth == 0 => return i,
      b'(' | b'[' | b'{' | b'<' => depth += 1,
      b'>' if i > 0 && b[i - 1] == b'=' => {},
      b')' | b']' | b'}' | b'>' => depth -= 1,
      q @ (b'"' | b'\'' | b'`') => {
        i += 1;
        while i < end && b[i] != q {
          if b[i] == b'\\' {
            i += 1;
          }
          i += 1;
        }
      },
      b'/' if b.get(i + 1) == Some(&b'*') => {
        i = text[i + 2..].find("*/").map_or(end, |k| i + 2 + k + 2);
        continue;
      },
      b'/' if b.get(i + 1) == Some(&b'/') => {
        i = text[i..].find('\n').map_or(end, |k| i + k);
        continue;
      },
      _ => {},
    }
    i += 1;
  }
  limit
}

/// The whole `create` argument as one value, for shapes Babel does not read per namespace.
fn eval_whole<'b, 'a>(
  ev: &mut Eval<'_, '_, 'a>,
  arg: &Expression<'a>,
) -> Res<Option<(Obj, DynFns<'b, 'a>)>> {
  Ok(match ev.eval(arg)? {
    Some(Val::Obj(v)) => Some((std::rc::Rc::unwrap_or_clone(v), DynFns::default())),
    _ => None,
  })
}

/// `evaluateStyleXCreateArg`. Returns the plain object and the dynamic functions in it.
/// Parameters come from `original`, since Babel keeps `(v: number) =>` as written.
pub fn evaluate_create_arg<'b, 'a>(
  ev: &mut Eval<'_, '_, 'a>,
  arg: &'b Expression<'a>,
  code: &str,
  original: &str,
  lowered: Option<&[crate::parse::Seg]>,
) -> Res<Option<(Obj, DynFns<'b, 'a>)>> {
  let source_of = |start: u32, end: u32| -> String {
    let (a, b) = match lowered {
      Some(segs) => (
        crate::parse::to_original(segs, start),
        crate::parse::to_original(segs, end),
      ),
      None if original.len() == code.len() => (start, end),
      None => return code[start as usize..end as usize].to_string(),
    };
    original
      .get(a as usize..b as usize)
      .unwrap_or(&code[start as usize..end as usize])
      .to_string()
  };
  let Expression::ObjectExpression(o) = arg.without_parentheses() else {
    return Ok(match ev.eval(arg)? {
      Some(Val::Obj(v)) => Some((std::rc::Rc::unwrap_or_clone(v), DynFns::default())),
      Some(_) => bail(&crate::diagnostics::non_style_object("create"))?,
      None => None,
    });
  };
  let mut value = Obj::default();
  let mut fns = DynFns::default();
  for p in &o.properties {
    // Babel's ObjectMethod is not an ObjectProperty: evaluate the whole argument.
    let ObjectPropertyKind::ObjectProperty(p) = p else {
      return eval_whole(ev, arg);
    };
    if p.method || p.kind != PropertyKind::Init {
      return eval_whole(ev, arg);
    }
    let Some(key) = ev.key_of(&p.key, p.computed)? else {
      return Ok(None);
    };
    let Expression::ArrowFunctionExpression(f) = p.value.without_parentheses() else {
      match ev.eval(&p.value)? {
        // Babel's `value[key] = v`: `__proto__` sets the prototype and is never a namespace.
        Some(_) if key == "__proto__" => {},
        Some(v) => {
          value.insert(key, v);
        },
        None => return Ok(None),
      }
      continue;
    };
    let mut names = vec![];
    // host: Babel's code frame points at the arrow function.
    let at_fn = (f.span.start, f.span.end);
    if f.params.rest.is_some() {
      crate::diagnostics::bail_at(ONLY_NAMED_PARAMETERS, at_fn)?;
    }
    for param in &f.params.items {
      match (&param.pattern, &param.initializer) {
        (BindingPattern::BindingIdentifier(id), None) => names.push(id.name.to_string()),
        _ => crate::diagnostics::bail_at(ONLY_NAMED_PARAMETERS, at_fn)?,
      }
    }
    let Some(Expression::ObjectExpression(body)) =
      f.get_expression().map(|e| e.without_parentheses())
    else {
      // Babel evaluates the whole argument, so the evaluator gives the reason.
      return eval_whole(ev, arg);
    };
    let saved = std::mem::take(&mut ev.shadowed);
    ev.shadowed = saved.iter().cloned().chain(names.iter().cloned()).collect();
    let r = evaluate_partial(ev, body, &[]);
    ev.shadowed = saved;
    let Some((v, inline)) = r? else {
      // Babel drops the body's deopt reason, so create() reports its generic error here.
      if let Some(d) = ev.deopt.as_mut() {
        d.reason.clear();
      }
      return Ok(None);
    };
    if key == "__proto__" {
      continue;
    }
    value.insert(key.clone(), Val::Obj(v.into()));
    let params_text = f
      .params
      .items
      .iter()
      .enumerate()
      .map(|(i, p)| {
        // With Flow types blanked, an annotation runs to the next top-level comma or `)`.
        let limit = match f.params.items.get(i + 1) {
          Some(next) => next.span.start,
          None
            if code
              .as_bytes()
              .get(f.params.span.end.saturating_sub(1) as usize)
              == Some(&b')') =>
          {
            f.params.span.end - 1
          },
          None => p.span.end,
        };
        let (start, name_end, limit) = match lowered {
          Some(segs) => (
            crate::parse::to_original(segs, p.span.start),
            crate::parse::to_original(segs, p.span.end),
            crate::parse::to_original(segs, limit),
          ),
          None if original.len() == code.len() => (p.span.start, p.span.end, limit),
          None => return source_of(p.span.start, p.span.end),
        };
        let end = annotation_end(original, name_end as usize, limit as usize);
        original.get(start as usize..end).map_or_else(
          || source_of(p.span.start, p.span.end),
          |t| {
            let t = t.trim_end();
            // The parameter node Babel's plugin reuses: its tokens map to themselves.
            let start = start as usize;
            if lowered.is_none() && code.get(start..start + t.len()) == Some(t) {
              crate::emit::reused_text(code, start, start + t.len())
            } else {
              t.to_string()
            }
          },
        )
      })
      .collect::<Vec<_>>()
      .join(", ");
    fns.insert(
      key,
      DynFn {
        params_text,
        inline,
      },
    );
  }
  Ok(Some((crate::value::js_order(value), fns)))
}

fn evaluate_partial<'b, 'a>(
  ev: &mut Eval<'_, '_, 'a>,
  o: &'b ObjectExpression<'a>,
  key_path: &[String],
) -> Res<Option<(Obj, Vec<InlineStyle<'b, 'a>>)>> {
  let mut obj = Obj::default();
  let mut inline = vec![];
  for p in &o.properties {
    match p {
      ObjectPropertyKind::SpreadProperty(s) => match ev.eval(&s.argument)? {
        Some(Val::Obj(m)) => obj.extend(std::rc::Rc::unwrap_or_clone(m)),
        _ => return Ok(None),
      },
      ObjectPropertyKind::ObjectProperty(p) => {
        if p.method {
          return Ok(None);
        }
        let Some(mut key) = ev.key_of(&p.key, p.computed)? else {
          return Ok(None);
        };
        if key.starts_with("var(") && key.ends_with(')') && key_path.is_empty() {
          key = key[4..key.len() - 1].to_string();
        }
        let mut path = key_path.to_vec();
        path.push(key.clone());
        if let Expression::ObjectExpression(inner) = p.value.without_parentheses() {
          let Some((v, styles)) = evaluate_partial(ev, inner, &path)? else {
            return Ok(None);
          };
          obj.insert(key, Val::Obj(v.into()));
          for style in styles {
            set_inline(&mut inline, style);
          }
        } else {
          match ev.eval(&p.value)? {
            Some(v) => {
              obj.insert(key, v);
            },
            None => {
              let var_name = if key_path.is_empty() {
                format!("--x-{key}")
              } else {
                format!("--x-{}", create_hash(&path.join("_")))
              };
              obj.insert(key, Val::Str(format!("var({var_name})")));
              set_inline(
                &mut inline,
                InlineStyle {
                  var_name,
                  path,
                  expr: &p.value,
                },
              );
            },
          }
        }
      },
    }
  }
  Ok(Some((crate::value::js_order(obj), inline)))
}

fn safe_to_skip_null_check(e: &Expression) -> bool {
  match e.without_parentheses() {
    Expression::TemplateLiteral(_)
    | Expression::StringLiteral(_)
    | Expression::NumericLiteral(_)
    | Expression::BooleanLiteral(_) => true,
    Expression::BinaryExpression(b) => matches!(
      b.operator,
      BinaryOperator::Addition
        | BinaryOperator::Subtraction
        | BinaryOperator::Multiplication
        | BinaryOperator::Division
        | BinaryOperator::Remainder
        | BinaryOperator::Exponential
    ),
    Expression::UnaryExpression(u) => matches!(
      u.operator,
      UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus
    ),
    Expression::ConditionalExpression(c) => {
      safe_to_skip_null_check(&c.consequent) && safe_to_skip_null_check(&c.alternate)
    },
    Expression::LogicalExpression(l) => match l.operator {
      LogicalOperator::Coalesce | LogicalOperator::Or => {
        safe_to_skip_null_check(&l.left) || safe_to_skip_null_check(&l.right)
      },
      LogicalOperator::And => safe_to_skip_null_check(&l.left) && safe_to_skip_null_check(&l.right),
    },
    _ => false,
  }
}

fn has_explicit_nullish_fallback(e: &Expression) -> bool {
  match e.without_parentheses() {
    Expression::NullLiteral(_) => true,
    Expression::Identifier(i) => i.name == "undefined",
    Expression::UnaryExpression(u) => u.operator == UnaryOperator::Void,
    Expression::ConditionalExpression(c) => {
      has_explicit_nullish_fallback(&c.consequent) || has_explicit_nullish_fallback(&c.alternate)
    },
    Expression::LogicalExpression(l) => {
      has_explicit_nullish_fallback(&l.left) || has_explicit_nullish_fallback(&l.right)
    },
    _ => false,
  }
}

fn rule_vars(rule: &str) -> Vec<String> {
  let mut out = vec![];
  let mut rest = rule;
  while let Some(i) = rest.find("var(--x-") {
    let after = &rest[i + 4..];
    let end = after.find([',', ')']).unwrap_or(after.len());
    out.push(after[..end].to_string());
    rest = &after[end..];
  }
  out
}

/// The `@property` rules dynamic variables need.
pub fn inherit_rules(fns: &DynFns) -> Vec<(String, Injectable)> {
  let mut out = vec![];
  for f in fns.values() {
    for s in &f.inline {
      let pe = s.path.iter().any(|p| p.starts_with("::"));
      out.push((
        s.var_name.clone(),
        Injectable::new(
          format!(
            "@property {} {{ syntax: \"*\"; inherits: {};}}",
            s.var_name,
            if pe { "true" } else { "false" }
          ),
          None,
          0.0,
        ),
      ));
    }
  }
  out
}

struct DynStyle<'b, 'a> {
  expr: &'b Expression<'a>,
  var_name: &'b str,
  path: String,
}

/// Babel's `dynamicStyles` list, with `legacyExpandShorthands` applied in that mode.
fn dynamic_styles<'b, 'a>(
  inline: &'b [InlineStyle<'b, 'a>],
  legacy: bool,
) -> Vec<DynStyle<'b, 'a>> {
  let mut out = Vec::with_capacity(inline.len());
  for s in inline {
    let path = s.path.join("_");
    if !legacy {
      out.push(DynStyle {
        expr: s.expr,
        var_name: &s.var_name,
        path,
      });
      continue;
    }
    let end = s
      .path
      .iter()
      .position(|p| !p.starts_with(':') && !p.starts_with('@'))
      .map_or(0, |i| i + 1);
    let key = s.path[..end].join("_");
    let bare = if key.starts_with("var(") && key.ends_with(')') {
      &key[4..key.len() - 1]
    } else {
      key.as_str()
    };
    let expanded: Vec<String> = match legacy_expand_shorthands_order::expansion(bare) {
      None => vec![bare.to_string()],
      Some(f) => match f.apply(Some(TRawValue::String("p".into()))) {
        Ok(pairs) => pairs
          .into_iter()
          .filter(|p| matches!(p.1, Some(TRawValue::String(_))))
          .map(|p| p.0.into_owned())
          .collect(),
        Err(_) => vec![],
      },
    };
    for k in expanded {
      let p = if path == key {
        k
      } else if path.contains(&format!("{key}_")) {
        path.replacen(&format!("{key}_"), &format!("{k}_"), 1)
      } else {
        path.replacen(&format!("_{key}"), &format!("_{k}"), 1)
      };
      out.push(DynStyle {
        expr: s.expr,
        var_name: &s.var_name,
        path: p,
      });
    }
  }
  out
}

/// The unit for a number in an inline style, from the first non-condition key of `path`.
fn inline_unit(path: &[String]) -> &'static str {
  let prop = path
    .iter()
    .find(|k| !k.starts_with(':') && !k.starts_with('@') && k.as_str() != "default")
    .or(path.last())
    .map_or("", String::as_str);
  // `get_time_units()` is the key set of NUMBER_PROPERTY_SUFFIXIES.
  if NUMBER_PROPERTY_SUFFIXIES.contains_key(prop) || LENGTH_UNITS.contains(prop) {
    get_number_suffix(prop)
  } else {
    ""
  }
}

/// Each condition doubles the number of hoisted objects. With more conditions, cache the first
/// object for each class string.
const MAX_HOISTED_CONDITIONS: usize = 3;

/// Picks the hoisted object for the values that are nullish, asking about one value at a time.
fn select_style(
  exprs: &[&Expression],
  nullish: &mut Vec<bool>,
  print: &dyn Fn(&Expression, bool) -> String,
  style: &mut dyn FnMut(&[bool]) -> String,
) -> String {
  let Some(expr) = exprs.get(nullish.len()) else {
    return style(nullish);
  };
  let test = print(expr, !nullish.contains(&true));
  let mut branch = |is_nullish| {
    nullish.push(is_nullish);
    let selected = select_style(exprs, nullish, print, style);
    nullish.pop();
    selected
  };
  let (on, off) = (branch(false), branch(true));
  format!("{test} != null ? {on} : {off}")
}

/// What `build_fn` hoists. Equal hoists of the same `create` share one constant, if they say so.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Hoist {
  Object {
    text: String,
    is_shared: bool,
  },
  /// A function that returns the first style it got with the same classes. The classes are at
  /// `key`. `css` keeps styles with other debug strings apart.
  Cache {
    key: String,
    css: String,
  },
}

/// The arrow a dynamic namespace compiles to. `hoist` names a hoisted constant.
pub fn build_fn(
  ns: &Compiled,
  tag: &str,
  f: &DynFn,
  class_paths: &ClassPaths,
  ns_name: &str,
  injected: &IndexMap<String, Injectable>,
  code: &str,
  comments: &[oxc_ast::Comment],
  legacy: bool,
  hoist: &mut dyn FnMut(Hoist) -> String,
) -> String {
  // Babel's `t.cloneNode` copy (the guard) keeps its own comments, leading ones included.
  let text = |e: &Expression| {
    let start = leading_comments_start(code, comments, e.span().start);
    format!(
      "({})",
      crate::emit::reused_text(code, start as usize, e.span().end as usize)
    )
  };
  // Original-node uses print their comments once. They are marked here and filled in at the end.
  let originals: std::cell::RefCell<Vec<(u32, u32)>> = Default::default();
  // A file that holds the mark character itself keeps every comment.
  let marks = memchr::memchr(ORIG_MARK as u8, code.as_bytes()).is_none();
  let original = |e: &Expression| {
    if !marks {
      return text(e);
    }
    let mut o = originals.borrow_mut();
    o.push((
      leading_comments_start(code, comments, e.span().start),
      e.span().end,
    ));
    format!("{ORIG_MARK}{}{ORIG_MARK}", o.len() - 1)
  };
  let empty = IndexMap::default();
  let paths = class_paths.get(ns_name).unwrap_or(&empty);
  let dyn_styles = dynamic_styles(&f.inline, legacy);
  let nullish: Vec<&DynStyle> = dyn_styles
    .iter()
    .filter(|s| has_explicit_nullish_fallback(s.expr))
    .collect();
  let mut static_props: Vec<String> = vec![];
  let mut single: Vec<String> = vec![];
  let mut multiple: Vec<String> = vec![];
  // Properties with several classes add the debug string once between them.
  let mut is_tagged = false;
  for (key, value) in ns {
    let k = js_key(key);
    let Some(value) = value else {
      static_props.push(format!("{k}: null"));
      continue;
    };
    let classes: Vec<&str> = value.split(' ').collect();
    let mut is_static = true;
    let mut controlling: Vec<&Expression> = vec![];
    let mut choices: Vec<(String, Option<usize>)> = vec![];
    let mut pieces: Vec<String> = vec![];
    for (i, cls) in classes.iter().enumerate() {
      let orig = paths.get(*cls).map(|p| p.join("_"));
      let mut expr = orig
        .as_ref()
        .and_then(|o| dyn_styles.iter().find(|s| &s.path == o))
        .map(|s| s.expr);
      if expr.is_none()
        && !nullish.is_empty()
        && let Some(inj) = injected.get(*cls)
      {
        for v in rule_vars(&inj.ltr) {
          if let Some(s) = nullish.iter().find(|s| s.var_name == v) {
            expr = Some(s.expr);
            break;
          }
        }
      }
      let with_space = if i == classes.len() - 1 {
        cls.to_string()
      } else {
        format!("{cls} ")
      };
      match expr {
        Some(e) if !safe_to_skip_null_check(e) => {
          is_static = false;
          let at = controlling
            .iter()
            .position(
              |c| match (c.without_parentheses(), e.without_parentheses()) {
                (Expression::Identifier(a), Expression::Identifier(b)) => a.name == b.name,
                _ => std::ptr::eq(*c, e),
              },
            )
            .unwrap_or_else(|| {
              controlling.push(e);
              controlling.len() - 1
            });
          choices.push((with_space.clone(), Some(at)));
          pieces.push(format!(
            "({} != null ? {} : \"\")",
            original(e),
            js_string(&with_space)
          ));
        },
        _ => {
          choices.push((with_space.clone(), None));
          pieces.push(js_string(&with_space));
        },
      }
    }
    let joined = if pieces.is_empty() {
      "\"\"".to_string()
    } else {
      pieces.join(" + ")
    };
    if is_static {
      static_props.push(format!("{k}: {joined}"));
    } else {
      let is_single = classes.len() == 1;
      let css = if is_single || !is_tagged { tag } else { "true" };
      is_tagged |= !is_single;
      let mut style = |nullish: &[bool]| {
        let class: String = choices
          .iter()
          .filter(|(_, at)| at.is_none_or(|at| !nullish[at]))
          .map(|(class, _)| class.as_str())
          .collect();
        hoist(Hoist::Object {
          text: format!("{{\n{k}: {},\n$$css: {css}\n}}", js_string(&class)),
          is_shared: true,
        })
      };
      if controlling.len() > MAX_HOISTED_CONDITIONS {
        let create_style = format!("{{\n{k}: {joined},\n$$css: {css}\n}}");
        let cache = hoist(Hoist::Cache {
          key: js_string(key),
          css: css.to_string(),
        });
        multiple.push(format!("{cache}({create_style})"));
        continue;
      }
      let select = select_style(
        &controlling,
        &mut vec![],
        &|e, is_first| if is_first { original(e) } else { text(e) },
        &mut style,
      );
      if is_single {
        single.push(format!(
          "{} !== undefined && ({select})",
          text(controlling[0])
        ));
      } else {
        multiple.push(select);
      }
    }
  }
  let inline_obj = {
    let entries: Vec<String> = f
      .inline
      .iter()
      .map(|s| {
        let unit = inline_unit(&s.path);
        let v = if !unit.is_empty() {
          let e = original(s.expr);
          format!(
            "(val => typeof val === \"number\" ? val + {} : val != null ? val : undefined)({e})",
            js_string(unit)
          )
        } else {
          let (a, b) = (original(s.expr), original(s.expr));
          format!("{a} != null ? {b} : undefined")
        };
        format!("{}: {v}", js_string(&s.var_name))
      })
      .collect();
    format!("{{\n{}\n}}", entries.join(",\n"))
  };
  let mut items: Vec<String> = vec![];
  if !static_props.is_empty() {
    static_props.push(format!("\"$$css\": {tag}"));
    items.push(hoist(Hoist::Object {
      text: format!("{{\n{}\n}}", static_props.join(",\n")),
      is_shared: false,
    }));
  }
  // Properties with several classes come last in the class name.
  items.extend(single);
  items.extend(multiple);
  let out = if items.is_empty() {
    format!("({}) => ({inline_obj})", f.params_text)
  } else {
    items.push(inline_obj);
    format!("({}) => [{}]", f.params_text, items.join(", "))
  };
  fill_originals(&out, &originals.borrow(), code)
}

/// Marks an original-node use in `build_fn`'s text. Used only when `code` does not hold it.
const ORIG_MARK: char = '\u{1}';

/// Fills the marks in `out`. Babel prints a comment only at an expression's first use.
fn fill_originals(out: &str, spans: &[(u32, u32)], code: &str) -> String {
  if spans.is_empty() {
    return out.to_string();
  }
  let mut seen = crate::fx::HashSet::default();
  let mut res = String::with_capacity(out.len());
  let mut parts = out.split(ORIG_MARK);
  res.push_str(parts.next().unwrap_or(""));
  while let (Some(idx), Some(rest)) = (parts.next(), parts.next()) {
    let (s, e) = spans[idx.parse::<usize>().unwrap_or(0)];
    res.push('(');
    if seen.insert((s, e)) {
      res.push_str(&crate::emit::reused_text(code, s as usize, e as usize));
    } else {
      // Each piece is reused source text, without comments.
      for (a, b) in without_comments(&code[s as usize..e as usize]) {
        res.push_str(&crate::emit::reused_text(
          code,
          s as usize + a,
          s as usize + b,
        ));
      }
    }
    res.push(')');
    res.push_str(rest);
  }
  res
}

/// Where Babel's leading comments of a property value start, or `start` when there are none.
fn leading_comments_start(code: &str, comments: &[oxc_ast::Comment], start: u32) -> u32 {
  let b = code.as_bytes();
  let mut i = comments.partition_point(|c| c.span.end <= start);
  let (mut at, mut first) = (start, start);
  loop {
    while at > 0 && b[at as usize - 1].is_ascii_whitespace() {
      at -= 1;
    }
    if i > 0 && comments[i - 1].span.end == at {
      i -= 1;
      at = comments[i].span.start;
      first = at;
      continue;
    }
    break;
  }
  if first < start && at > 0 && b[at as usize - 1] == b':' {
    first
  } else {
    start
  }
}

/// `src` (an expression) with its comments removed, as the ranges of `src` to keep.
fn without_comments(src: &str) -> Vec<(usize, usize)> {
  if !src.contains("//") && !src.contains("/*") {
    return vec![(0, src.len())];
  }
  let allocator = oxc_allocator::Allocator::default();
  let wrapped = format!("({src}\n)");
  let ret = oxc_parser::Parser::new(&allocator, &wrapped, oxc_span::SourceType::tsx()).parse();
  if ret.diagnostics.has_errors() || ret.program.comments.is_empty() {
    return vec![(0, src.len())];
  }
  let mut out = vec![];
  let mut pos = 1usize;
  for c in ret.program.comments.iter() {
    let (a, b) = (c.span.start as usize, c.span.end as usize);
    if a < pos || b > wrapped.len() - 2 {
      continue;
    }
    out.push((pos - 1, a - 1));
    pos = b;
  }
  out.push((pos - 1, wrapped.len() - 3));
  out.retain(|(a, b)| a < b);
  out
}
