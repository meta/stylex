//! Shared style compilation over `Val`, ported from Babel's `shared/`. CSS comes from `stylex_css`.

use std::borrow::Cow;

use crate::fx::IndexMap;
pub(crate) use stylex_css::css::common::{
  CssDecls, generate_css_decls, get_number_suffix, normalize_css_property_value,
};
pub(crate) use stylex_css::css::{generate_ltr::generate_ltr, generate_rtl::generate_rtl};
pub(crate) use stylex_css::enums::{
  property_validation_mode::PropertyValidationMode, style_resolution::StyleResolution,
};
use stylex_css::order::constants::{
  application_order, legacy_expand_shorthands_order, property_specificity_order,
};
pub(crate) use stylex_css::structures::{
  order::Expansion, order_pair::OrderPair, pair::Pair, raw_value::TRawValue,
};
pub(crate) use stylex_css::utils::hash::{create_hash, create_short_hash};
pub(crate) use stylex_css::utils::math::round_f64;
pub(crate) use stylex_css::utils::number::to_js_string;
pub(crate) use stylex_css::utils::pre_rule::{sort_at_rules, sort_pseudos};
pub(crate) use stylex_css::utils::string::{dashify, is_blank_css_text};
pub(crate) use stylex_css::values::content::transform_content_value;
use stylex_css_parser::at_queries::media_query::{
  MediaAndRules, MediaNotRule, MediaOrRules, MediaQuery, MediaQueryRule, validate_media_query,
};

use crate::diagnostics::{Res, bail};
use crate::options::Opts;
use crate::value::{Obj, Val};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Injectable {
  pub ltr: String,
  pub rtl: Option<String>,
  pub priority: f64,
  pub const_key: Option<String>,
  pub const_val: Option<Val>,
}

impl Injectable {
  pub fn new(ltr: String, rtl: Option<String>, priority: f64) -> Injectable {
    Injectable {
      ltr,
      rtl,
      priority,
      ..Default::default()
    }
  }
}

pub type Rule = (String, Injectable);

/// Rules in JS object key order. With an empty classNamePrefix a name can be integer-like.
pub(crate) fn js_order_rules(rules: Vec<Rule>) -> Vec<Rule> {
  if !rules.iter().any(|(k, _)| crate::value::is_index_key(k)) {
    return rules;
  }
  let (mut idx, rest): (Vec<Rule>, Vec<Rule>) = rules
    .into_iter()
    .partition(|(k, _)| crate::value::is_index_key(k));
  idx.sort_by_key(|(k, _)| k.parse::<u64>().unwrap_or(u64::MAX));
  idx.extend(rest);
  idx
}

pub(crate) fn val_to_raw(v: &Val) -> Option<TRawValue> {
  match v {
    Val::Num(n) => Some(TRawValue::Number(*n)),
    Val::Str(s) => Some(TRawValue::String(s.clone())),
    _ => None,
  }
}

/// The key `expand` works on (`var(--x)` becomes `--x`).
fn expand_key(key: &str) -> &str {
  if key.starts_with("var(") && key.ends_with(')') {
    &key[4..key.len() - 1]
  } else {
    key
  }
}

fn expansion(key: &str, opts: &Opts) -> Option<Expansion> {
  let key = expand_key(key);
  match opts.css.style_resolution {
    StyleResolution::ApplicationOrder => application_order::expansion(key),
    // Babel's legacy table comments these out, so they are not shorthands (fallbacks allowed).
    StyleResolution::LegacyExpandShorthands => match key {
      "marginInlineStart" | "marginInlineEnd" | "paddingInlineStart" | "paddingInlineEnd" => None,
      _ => legacy_expand_shorthands_order::expansion(key),
    },
    StyleResolution::PropertySpecificity => property_specificity_order::expansion(key),
  }
}

pub(crate) fn expand(key: &str, value: &Val, opts: &Opts) -> Res<Vec<(String, Val)>> {
  let f = expansion(key, opts);
  let key = expand_key(key);
  let Some(f) = f else {
    return Ok(vec![(key.to_string(), value.clone())]);
  };
  if matches!(value, Val::Arr(_)) {
    bail("Cannot use fallbacks for shorthands. Use the expansion instead.")?;
  }
  // Babel's `splitValue` gives `[]` for text of only spaces, `,`, `/` or `:`.
  // Each destructured longhand is then `undefined` and still becomes a rule with no value.
  let splits_to_nothing = |s: &str| {
    s.chars()
      .all(|c| stylex_css::utils::number::is_js_whitespace(c) || matches!(c, ',' | '/' | ':'))
  };
  // Only the legacy expansions that destructure `splitValue(rawValue)`. Others pass raw text on.
  const SPLIT: [&str; 22] = [
    "borderColor",
    "borderStyle",
    "borderWidth",
    "borderRadius",
    "containIntrinsicSize",
    "inset",
    "insetInline",
    "insetBlock",
    "gap",
    "listStyle",
    "margin",
    "marginHorizontal",
    "marginVertical",
    "overflow",
    "padding",
    "paddingHorizontal",
    "paddingVertical",
    "gridGap",
    "marginBlock",
    "marginInline",
    "paddingBlock",
    "paddingInline",
  ];
  let split =
    opts.css.style_resolution == StyleResolution::LegacyExpandShorthands && SPLIT.contains(&key);
  let empty = split && matches!(value, Val::Str(s) if splits_to_nothing(s));
  // splitValue calls `value.trim()` on anything but text, a number or null (an object or a
  // boolean in keyframes(), say), and the TypeError goes to propertyValidationMode.
  let not_text = matches!(
    value,
    Val::Bool(_)
      | Val::Obj(_)
      | Val::Closure(..)
      | Val::JsFn(_)
      | Val::JsObj(..)
      | Val::VarsProxy(_)
  );
  let pairs = if split && not_text {
    Err("str.trim is not a function".to_string())
  } else {
    f.apply(val_to_raw(value))
  };
  match pairs {
    Ok(pairs) => {
      let all_missing = empty && pairs.iter().all(|OrderPair(_, v)| v.is_none());
      Ok(
        pairs
          .into_iter()
          .map(|OrderPair(k, v)| {
            let v = match v {
              None if all_missing => Val::Undefined,
              None => Val::Null,
              Some(TRawValue::String(s)) if empty && splits_to_nothing(&s) => Val::Undefined,
              Some(TRawValue::Number(n)) => Val::Num(n),
              Some(TRawValue::String(s)) => Val::Str(s),
            };
            (k.into_owned(), v)
          })
          .collect(),
      )
    },
    Err(e) => match opts.css.property_validation_mode {
      PropertyValidationMode::Throw => bail(&e),
      // host: Babel's warn mode is `console.warn(`[stylex] ${message}`)`.
      PropertyValidationMode::Warn => {
        crate::diagnostics::warn(format!("[stylex] {e}"));
        Ok(vec![])
      },
      PropertyValidationMode::Silent => Ok(vec![]),
    },
  }
}

#[derive(Clone, Debug)]
pub enum PreRule {
  Null,
  Rule {
    property: String,
    value: Val,
    key_path: Vec<String>,
  },
  Set(Vec<PreRule>),
}

#[cfg(test)]
type Computed = Option<(String, Injectable, Vec<String>)>;

/// A cached rule without its class name prefix: `None` for a rule that compiles to nothing.
type CachedRule = Option<std::rc::Rc<Prepared>>;

/// The CSS flags a prefix-free rule reads. The prefix is added later, so a new prefix still hits.
#[derive(PartialEq, Clone)]
struct RuleOpts {
  resolution: StyleResolution,
  flip: bool,
  polyfill: bool,
  rem: bool,
}

impl RuleOpts {
  fn of(opts: &Opts) -> RuleOpts {
    let c = &opts.css;
    RuleOpts {
      resolution: c.style_resolution.clone(),
      flip: c.enable_legacy_value_flipping,
      polyfill: c.enable_logical_styles_polyfill,
      rem: c.enable_font_size_px_to_rem,
    }
  }
  fn matches(&self, opts: &Opts) -> bool {
    let c = &opts.css;
    self.resolution == c.style_resolution
      && self.flip == c.enable_legacy_value_flipping
      && self.polyfill == c.enable_logical_styles_polyfill
      && self.rem == c.enable_font_size_px_to_rem
  }
}

/// Option sets kept at once, so a build alternating dev and prod keeps each one's rules.
const RULE_SLOTS: usize = 4;
/// Rules kept per option set before it starts over.
const RULE_CAP: usize = 1 << 16;

thread_local! {
  /// Prefix-free rules across files, per option set, most recently used first.
  static RULES: std::cell::RefCell<Vec<(RuleOpts, crate::fx::HashMap<String, CachedRule>)>> =
    Default::default();
}

fn rule_cache_get(opts: &Opts, key: &str) -> Option<CachedRule> {
  // With lone surrogates on, the same text hashes differently (`utils::lone`). Not cached.
  if stylex_css::utils::lone::is_on() {
    return None;
  }
  RULES.with(|r| {
    let mut r = r.borrow_mut();
    let i = r.iter().position(|(o, _)| o.matches(opts))?;
    if i > 0 {
      let slot = r.remove(i);
      r.insert(0, slot);
    }
    r[0].1.get(key).cloned()
  })
}

fn rule_cache_put(opts: &Opts, key: String, rule: CachedRule) {
  if stylex_css::utils::lone::is_on() {
    return;
  }
  RULES.with(|r| {
    let mut r = r.borrow_mut();
    match r.iter().position(|(o, _)| o.matches(opts)) {
      Some(0) => {},
      Some(i) => {
        let slot = r.remove(i);
        r.insert(0, slot);
      },
      None => {
        if r.len() >= RULE_SLOTS {
          r.pop();
        }
        r.insert(0, (RuleOpts::of(opts), Default::default()));
      },
    }
    let map = &mut r[0].1;
    if map.len() >= RULE_CAP {
      map.clear();
    }
    map.insert(key, rule);
  })
}

/// A rule cache key part. Its byte length, then the text.
fn push_key_part(out: &mut String, s: &str) {
  push_key_count(out, s.len());
  out.push_str(s);
}

/// A count in a rule cache key, one byte below 64, else `!` and 16 hex digits. Prefix-free.
fn push_key_count(out: &mut String, n: usize) {
  if n < 0x40 {
    out.push(char::from(0x40 + n as u8));
  } else {
    out.push('!');
    push_hex64(out, n as u64);
  }
}

fn push_hex64(out: &mut String, n: u64) {
  const HEX: &[u8; 16] = b"0123456789abcdef";
  let mut buf = [0u8; 16];
  for (i, b) in buf.iter_mut().enumerate() {
    *b = HEX[((n >> (60 - 4 * i)) & 0xf) as usize];
  }
  // SAFETY: every byte is an ASCII hex digit.
  out.push_str(unsafe { std::str::from_utf8_unchecked(&buf) });
}

/// A value in a rule cache key: a type tag, then a length-prefixed or fixed-width body.
fn push_raw(v: &Val, out: &mut String) {
  match v {
    Val::Str(s) => {
      out.push('s');
      push_key_part(out, s);
    },
    Val::Num(n) => {
      out.push('n');
      push_hex64(out, n.to_bits());
    },
    Val::Arr(a) => {
      out.push('[');
      push_key_count(out, a.len());
      for x in a.iter() {
        push_raw(x, out);
      }
    },
    Val::Null => out.push('0'),
    other => {
      out.push('?');
      push_key_part(out, &format!("{other:?}"));
    },
  }
}

fn cached_rule(
  property: &str,
  value: &Val,
  pseudos: &[String],
  at_rules: &[String],
  const_rules: &[String],
  opts: &Opts,
) -> Res<CachedRule> {
  // Every part is length-prefixed, so no text inside a value can pass for another part.
  let mut key = String::with_capacity(property.len() + 32);
  push_key_part(&mut key, property);
  push_raw(value, &mut key);
  for part in [pseudos, at_rules, const_rules] {
    push_key_count(&mut key, part.len());
    for p in part.iter() {
      push_key_part(&mut key, p);
    }
  }
  Ok(match rule_cache_get(opts, &key) {
    Some(r) => r,
    None => {
      let r =
        prepare_rule(property, value, pseudos, at_rules, const_rules, opts)?.map(std::rc::Rc::new);
      rule_cache_put(opts, key, r.clone());
      r
    },
  })
}

/// Borrows flat declarations when each property either sets one value or resets related properties.
pub(crate) fn static_declarations<'a>(
  ns: &'a Obj,
  opts: &Opts,
  flat: &mut Vec<(&'a str, Option<&'a Val>)>,
) -> bool {
  if opts.css.style_resolution == StyleResolution::LegacyExpandShorthands {
    return false;
  }
  flat.clear();
  let mut expanded = false;
  for (key, value) in ns {
    if !is_simple(value) || key.starts_with([':', '@', '[']) || key.contains('(') {
      return false;
    }
    let raw = (!matches!(value, Val::Null)).then_some(value);
    match expansion(key, opts) {
      None => flat.push((key, raw)),
      Some(Expansion::Resets([first, rest @ ..])) => {
        flat.push((first, raw));
        flat.extend(rest.iter().map(|&name| (name, None)));
        expanded = true;
      },
      _ => return false,
    }
  }
  if expanded {
    // Match the last-occurrence order of the general flattening path.
    let mut seen = crate::fx::HashSet::with_capacity_and_hasher(flat.len(), Default::default());
    flat.reverse();
    flat.retain(|&(key, _)| seen.insert(key));
    flat.reverse();
  }
  true
}

pub(crate) fn static_rule(property: &str, value: &Val, opts: &Opts) -> Res<Option<Rule>> {
  Ok(
    cached_rule(property, value, &[], &[], &[], opts)?
      .map(|p| p.finish(&opts.css.class_name_prefix, &mut [], &mut [], &mut [])),
  )
}

impl PreRule {
  fn set(rules: Vec<PreRule>) -> PreRule {
    let mut flat = vec![];
    for r in rules {
      match r {
        PreRule::Set(inner) => flat.extend(inner),
        r => flat.push(r),
      }
    }
    match flat.len() {
      0 => PreRule::Null,
      1 => flat.pop().unwrap(),
      _ => PreRule::Set(flat),
    }
  }

  #[cfg(test)]
  fn compiled(&self, opts: &Opts) -> Res<Vec<Computed>> {
    let mut out = vec![];
    self.compile_into(opts, true, &mut out)?;
    Ok(if out.is_empty() {
      vec![None]
    } else {
      out.into_iter().map(Some).collect()
    })
  }

  /// Pushes each compiled rule onto `out`. Key paths only with `want_paths` (dynamic namespaces).
  pub(crate) fn compile_into(
    &self,
    opts: &Opts,
    want_paths: bool,
    out: &mut Vec<(String, Injectable, Vec<String>)>,
  ) -> Res<()> {
    match self {
      PreRule::Null => {},
      PreRule::Rule {
        property,
        value,
        key_path,
      } => {
        let mut pseudos: Vec<String> = key_path
          .iter()
          .filter(|k| k.starts_with(':') || k.starts_with('['))
          .cloned()
          .collect();
        pseudos = sort_pseudos(&pseudos);
        let mut at_rules: Vec<String> = key_path
          .iter()
          .filter(|k| k.starts_with('@'))
          .cloned()
          .collect();
        at_rules = sort_at_rules(&at_rules);
        let mut const_rules: Vec<String> = key_path
          .iter()
          .filter(|k| k.starts_with("var(--"))
          .cloned()
          .collect();
        let prepared = cached_rule(property, value, &pseudos, &at_rules, &const_rules, opts)?;
        if let Some(p) = prepared {
          let (c, i) = p.finish(
            &opts.css.class_name_prefix,
            &mut pseudos,
            &mut at_rules,
            &mut const_rules,
          );
          out.push((
            c,
            i,
            if want_paths {
              key_path.clone()
            } else {
              Vec::new()
            },
          ));
        }
      },
      PreRule::Set(rules) => {
        for r in rules {
          r.compile_into(opts, want_paths, out)?;
        }
      },
    }
    Ok(())
  }
}

const ILLEGAL_PROP_VALUE: &str = "A style value can only contain an array, string or number.";
const DUPLICATE_CONDITIONAL: &str =
  "The same pseudo selector or at-rule cannot be used more than once.";

fn is_simple(v: &Val) -> bool {
  matches!(v, Val::Null | Val::Str(_) | Val::Num(_))
}

/// `validateNamespace` from `basic-validation.js`.
pub fn validate_namespace(ns: &Obj, conditions: &mut Vec<String>) -> Res<()> {
  // Babel's isPlainObject is `obj.constructor === Object`: an own `constructor` key fails it.
  if ns.contains_key("constructor") {
    bail(crate::diagnostics::NON_OBJECT_NAMESPACE)?;
  }
  for (key, val) in ns {
    match val {
      v if is_simple(v) => {},
      Val::Arr(items) => {
        if !items.iter().all(is_simple) {
          bail(crate::diagnostics::ILLEGAL_PROP_ARRAY_VALUE)?;
        }
      },
      Val::Obj(inner) if inner.contains_key("constructor") => bail(ILLEGAL_PROP_VALUE)?,
      Val::Obj(inner) => {
        if key.starts_with('@') || key.starts_with(':') || key.starts_with('[') {
          if conditions.iter().any(|c| c == key) {
            bail(DUPLICATE_CONDITIONAL)?;
          }
          conditions.push(key.clone());
          let r = validate_namespace(inner, conditions);
          conditions.pop();
          r?;
        } else {
          validate_conditional_styles(inner, &mut Vec::new())?;
        }
      },
      _ => bail(ILLEGAL_PROP_VALUE)?,
    }
  }
  Ok(())
}

fn validate_conditional_styles(val: &Obj, conditions: &mut Vec<String>) -> Res<()> {
  for (key, v) in val {
    if !(key.starts_with('@')
      || key.starts_with(':')
      || key.starts_with('[')
      || key.starts_with("var(--")
      || key == "default")
    {
      bail("Invalid pseudo or at-rule.")?;
    }
    if conditions.iter().any(|c| c == key) {
      bail(DUPLICATE_CONDITIONAL)?;
    }
    match v {
      v if is_simple(v) => {},
      Val::Arr(items) => {
        if !items.iter().all(is_simple) {
          bail(ILLEGAL_PROP_VALUE)?;
        }
      },
      Val::Obj(inner) => {
        conditions.push(key.clone());
        let r = validate_conditional_styles(inner, conditions);
        conditions.pop();
        r?;
      },
      _ => bail(ILLEGAL_PROP_VALUE)?,
    }
  }
  Ok(())
}

pub fn flatten_raw_style_object(style: &Obj, opts: &Opts) -> Res<Vec<(String, PreRule)>> {
  let processed;
  // Skip last_media_query_wins's whole-object copy when no nested object has `@media ` keys.
  let style = if opts.css.enable_media_query_order && has_nested_media(style, 0) {
    processed = last_media_query_wins(style, 0)?;
    &processed
  } else {
    style
  };
  flatten(style, &[], opts)
}

pub(crate) fn is_var_key(k: &str) -> bool {
  // /var\(--[a-z0-9]+\)/
  if let Some(i) = k.find("var(--") {
    let rest = &k[i + 6..];
    let n = rest
      .chars()
      .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
      .count();
    n > 0 && rest[n..].starts_with(')')
  } else {
    false
  }
}

pub(crate) fn path_with(key_path: &[String], key: &str, property: &str) -> Vec<String> {
  if key_path.iter().any(|k| k == key) {
    key_path
      .iter()
      .map(|k| {
        if k == key {
          property.to_string()
        } else {
          k.clone()
        }
      })
      .collect()
  } else {
    let mut p = key_path.to_vec();
    p.push(property.to_string());
    p
  }
}

pub(crate) fn flatten(
  style: &Obj,
  key_path: &[String],
  opts: &Opts,
) -> Res<Vec<(String, PreRule)>> {
  let mut flattened = Vec::with_capacity(style.len());
  for (raw_key, value) in style {
    flatten_entry(raw_key, value, key_path, opts, &mut flattened)?;
  }
  Ok(flattened)
}

/// One `key: value` entry of `flattenRawStyleObject`.
fn flatten_entry(
  raw_key: &str,
  value: &Val,
  key_path: &[String],
  opts: &Opts,
  flattened: &mut Vec<(String, PreRule)>,
) -> Res<()> {
  {
    // Babel's `key.slice(4, -1)` in UTF-16 units. The key may end in a multi-byte character.
    let sliced;
    let key: &str = if is_var_key(raw_key) {
      if raw_key.is_ascii() {
        &raw_key[4..raw_key.len() - 1]
      } else {
        // is_var_key guarantees at least `var(--x)`, so there are more than five units.
        let units: Vec<u16> = raw_key.encode_utf16().collect();
        sliced = String::from_utf16_lossy(&units[4..units.len() - 1]);
        &sliced
      }
    } else {
      raw_key
    };
    match value {
      // Fast path for properties that are not shorthands.
      Val::Str(_) | Val::Num(_) if expansion(key, opts).is_none() => {
        let property = expand_key(key);
        let kp = path_with(key_path, key, property);
        flattened.push((
          property.to_string(),
          PreRule::Rule {
            property: property.to_string(),
            value: value.clone(),
            key_path: kp,
          },
        ));
      },
      Val::Null | Val::Str(_) | Val::Num(_) => {
        for (property, v) in expand(key, value, opts)? {
          if v == Val::Null {
            flattened.push((property, PreRule::Null));
          } else {
            let kp = path_with(key_path, key, &property);
            flattened.push((
              property.clone(),
              PreRule::Rule {
                property,
                value: v,
                key_path: kp,
              },
            ));
          }
        }
      },
      Val::Arr(items) => {
        let mut equivalent: IndexMap<String, Vec<Val>> = IndexMap::default();
        for each in items.iter() {
          for (property, v) in expand(key, each, opts)? {
            let e = equivalent.entry(property).or_default();
            match v {
              Val::Arr(vs) => e.extend(std::rc::Rc::unwrap_or_clone(vs)),
              v => e.push(v),
            }
          }
        }
        for (property, values) in equivalent {
          let mut uniq: Vec<Val> = vec![];
          for v in values.into_iter().filter(Val::truthy) {
            if !uniq.contains(&v) {
              uniq.push(v);
            }
          }
          let v = match uniq.len() {
            0 => Val::Null,
            1 => uniq.pop().unwrap(),
            _ => Val::Arr(uniq.into()),
          };
          if v == Val::Null {
            flattened.push((property, PreRule::Null));
          } else {
            let kp = path_with(key_path, raw_key, &property);
            flattened.push((
              property.clone(),
              PreRule::Rule {
                property,
                value: v,
                key_path: kp,
              },
            ));
          }
        }
      },
      Val::Obj(inner) => {
        if !key.starts_with(':') && !key.starts_with('@') && !key.starts_with('[') {
          let mut equivalent: IndexMap<String, IndexMap<String, PreRule>> = IndexMap::default();
          for (condition, inner_value) in inner.iter() {
            let kp: Vec<String> = if key_path.is_empty() {
              vec![key.to_string(), condition.clone()]
            } else {
              let mut p = key_path.to_vec();
              p.push(condition.clone());
              p
            };
            let mut one = vec![];
            flatten_entry(key, inner_value, &kp, opts, &mut one)?;
            for (property, pre) in one {
              equivalent
                .entry(property)
                .or_default()
                .insert(condition.clone(), pre);
            }
          }
          for (property, obj) in equivalent {
            flattened.push((property, PreRule::set(obj.into_values().collect())));
          }
        } else {
          let mut kp = key_path.to_vec();
          kp.push(raw_key.to_string());
          for (property, pre) in flatten(inner, &kp, opts)? {
            flattened.push((format!("{key}_{property}"), pre));
          }
        }
      },
      _ => bail(ILLEGAL_PROP_VALUE)?,
    }
  }
  Ok(())
}

pub(crate) fn transform_value(key: &str, raw: &Val, opts: &Opts) -> Res<String> {
  let num;
  let value: &str = match raw {
    Val::Num(n) => {
      let mut v = to_js_string(round_f64(*n, 4));
      v.push_str(get_number_suffix(key));
      num = v;
      &num
    },
    Val::Str(s) => s,
    _ => bail(ILLEGAL_PROP_VALUE)?,
  };
  if key == "content" || key == "hyphenateCharacter" || key == "hyphenate-character" {
    return Ok(transform_content_value(value.trim()));
  }
  if is_blank_css_text(value) {
    return Ok(value.to_string());
  }
  Ok(normalize_css_property_value(key, value, &opts.css))
}

pub(crate) fn is_css_var(v: &str) -> bool {
  v.starts_with("var(") && v.ends_with(')')
}

pub(crate) fn compose_vars(first: &str, rest: &[String]) -> String {
  if let Some((next, tail)) = rest.split_first() {
    format!("var({first},{})", compose_vars(next, tail))
  } else if first.starts_with("--") {
    format!("var({first})")
  } else {
    first.to_string()
  }
}

pub(crate) fn variable_fallbacks(values: &[String], first_var: usize) -> Res<Vec<String>> {
  let last_var = first_var
    + values[first_var..]
      .iter()
      .rposition(|v| is_css_var(v))
      .unwrap_or(0);
  let before = &values[..first_var];
  let vars: Vec<String> = values[first_var..=last_var].iter().rev().cloned().collect();
  let after = &values[last_var + 1..];
  if !vars.iter().all(|v| is_css_var(v)) {
    bail("All variables passed to firstThatWorks() must be contiguous.")?;
  }
  let vars: Vec<String> = vars.iter().map(|v| v[4..v.len() - 1].to_string()).collect();
  let mut result = vec![];
  if before.is_empty() {
    result.push(compose_vars(&vars[0], &vars[1..]));
  } else {
    for val in before {
      let mut chain = vars.clone();
      chain.push(val.clone());
      result.push(compose_vars(&chain[0], &chain[1..]));
    }
  }
  result.extend(after.iter().cloned());
  Ok(result)
}

/// A rule before the class name prefix, shared across option sets that differ only in prefix.
#[derive(Debug)]
pub struct Prepared {
  hash: String,
  decls: CssDecls,
}

impl Prepared {
  /// The class name (`prefix` + hash) and its rule.
  pub fn finish(
    &self,
    prefix: &str,
    pseudos: &mut [String],
    at_rules: &mut [String],
    const_rules: &mut [String],
  ) -> (String, Injectable) {
    let mut class_name = String::with_capacity(prefix.len() + self.hash.len());
    class_name.push_str(prefix);
    class_name.push_str(&self.hash);
    let rule = self
      .decls
      .to_rule(&class_name, pseudos, at_rules, const_rules);
    (
      class_name,
      Injectable {
        ltr: rule.ltr,
        rtl: rule.rtl,
        priority: rule.priority.unwrap_or(0.0),
        ..Default::default()
      },
    )
  }
}

fn prepare_rule(
  key: &str,
  raw: &Val,
  pseudos: &[String],
  at_rules: &[String],
  const_rules: &[String],
  opts: &Opts,
) -> Res<Option<Prepared>> {
  let dashed: Cow<str> = if key.starts_with("--") {
    Cow::Borrowed(key)
  } else {
    dashify(key)
  };
  let modifier: Cow<str> = if pseudos.is_empty() && at_rules.is_empty() && const_rules.is_empty() {
    Cow::Borrowed("null")
  } else {
    let mut combined: Vec<String> = at_rules.to_vec();
    combined.extend(const_rules.iter().cloned());
    let s = sort_pseudos(pseudos).join("") + &sort_at_rules(&combined).join("");
    if s.is_empty() {
      Cow::Borrowed("null")
    } else {
      Cow::Owned(s)
    }
  };
  // Babel hashes an `undefined` longhand as the text `undefined` and prints no value.
  if matches!(raw, Val::Undefined) {
    return Ok(Some(Prepared {
      hash: create_hash(&format!("<>{dashed}undefined{modifier}")),
      decls: generate_css_decls(
        &dashed,
        &[String::new()],
        pseudos,
        at_rules,
        const_rules,
        &opts.css,
      ),
    }));
  }
  let value: Vec<String> = match raw {
    Val::Arr(vs) => {
      let mut values = vec![];
      for v in vs.iter() {
        let t = transform_value(key, v, opts)?;
        if !is_blank_css_text(&t) {
          values.push(t);
        }
      }
      match values.iter().position(|v| is_css_var(v)) {
        Some(i) => variable_fallbacks(&values, i)?,
        None => values,
      }
    },
    v => vec![transform_value(key, v, opts)?],
  };
  if value.iter().all(|t| is_blank_css_text(t)) {
    return Ok(None);
  }
  let mut to_hash = String::with_capacity(
    2 + dashed.len() + value.iter().map(|v| v.len() + 2).sum::<usize>() + modifier.len(),
  );
  to_hash.push_str("<>");
  to_hash.push_str(&dashed);
  for (i, v) in value.iter().enumerate() {
    if i > 0 {
      to_hash.push_str(", ");
    }
    to_hash.push_str(v);
  }
  to_hash.push_str(&modifier);
  Ok(Some(Prepared {
    hash: create_hash(&to_hash),
    decls: generate_css_decls(&dashed, &value, pseudos, at_rules, const_rules, &opts.css),
  }))
}

/// One namespace's compiled object: property key -> class names (or null).
pub type Compiled = IndexMap<String, Option<String>>;

pub type ClassPaths = IndexMap<String, IndexMap<String, Vec<String>>>;

pub fn first_that_works(args: Vec<Val>) -> Val {
  // Babel: /^var\(--[a-zA-Z0-9-_]+\)$/. A var with its own fallback is not a var here.
  let is_var = |v: &Val| {
    matches!(v, Val::Str(s) if s.len() > 7 && s.starts_with("var(--") && s.ends_with(')')
      && s[6..s.len() - 1].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
  };
  let Some(first_var) = args.iter().position(is_var) else {
    let mut a = args;
    a.reverse();
    return Val::Arr(a.into());
  };
  let mut priorities: Vec<Val> = args[..first_var].to_vec();
  priorities.reverse();
  let rest = &args[first_var..];
  let first_non_var = rest.iter().position(|a| !is_var(a));
  let mut var_parts: Vec<Val> = rest[..first_non_var.map(|i| i + 1).unwrap_or(rest.len())].to_vec();
  var_parts.reverse();
  let vars: Vec<String> = var_parts
    .iter()
    .map(|a| match a {
      Val::Str(s) if is_var(a) => s[4..s.len() - 1].to_string(),
      a => a.to_js_string().unwrap_or_default(),
    })
    .collect();
  let mut so_far = String::new();
  for v in vars {
    so_far = if !so_far.is_empty() {
      format!("var({v}, {so_far})")
    } else if v.starts_with("--") {
      format!("var({v})")
    } else {
      v
    };
  }
  let mut ret = vec![Val::Str(so_far)];
  ret.extend(priorities);
  if ret.len() == 1 {
    ret.pop().unwrap()
  } else {
    Val::Arr(ret.into())
  }
}

// Upstream `lastMediaQueryWinsTransform` (style-value-parser src/at-queries/media-query-transform.js).

/// True when an object at depth 1 or deeper has an `@media ` key.
fn has_nested_media(obj: &Obj, depth: u32) -> bool {
  obj.iter().any(|(k, v)| {
    (depth >= 1 && k.starts_with("@media "))
      || matches!(v, Val::Obj(inner) if has_nested_media(inner, depth + 1))
  })
}

pub(crate) fn last_media_query_wins(obj: &Obj, depth: u32) -> Res<Obj> {
  let mut result = Obj::default();
  for (k, v) in obj {
    match v {
      Val::Obj(inner) => {
        result.insert(
          k.clone(),
          Val::Obj(last_media_query_wins(inner, depth + 1)?.into()),
        );
      },
      v => {
        result.insert(k.clone(), v.clone());
      },
    }
  }
  if depth < 1 || !result.keys().any(|k| k.starts_with("@media ")) {
    return Ok(result);
  }
  let media_keys: Vec<String> = result
    .keys()
    .filter(|k| k.starts_with("@media "))
    .cloned()
    .collect();
  let mut queries = vec![];
  for k in &media_keys {
    match validate_media_query(k) {
      Ok(q) => queries.push(q),
      Err(_) => bail("Invalid media query syntax.")?,
    }
  }
  for (i, k) in media_keys.iter().enumerate() {
    let Some(value) = result.shift_remove(k) else {
      continue;
    };
    let combined = combine(queries[i].clone(), queries[i + 1..].to_vec());
    let nk = combined.to_string();
    if let Some(slot) = result.get_mut(&nk) {
      *slot = value;
    } else {
      result.insert(nk, value);
    }
  }
  Ok(result)
}

#[cfg(test)]
#[path = "tests/last_media_query_wins_test.rs"]
mod last_media_query_wins_tests;

pub(crate) fn combine(current: MediaQuery, negations: Vec<MediaQuery>) -> MediaQuery {
  if negations.is_empty() {
    return current;
  }
  let nots: Vec<MediaQueryRule> = negations
    .into_iter()
    .map(|mq| MediaQueryRule::Not(MediaNotRule::new(mq.queries)))
    .collect();
  let ast = match current.queries {
    MediaQueryRule::Or(or) => MediaQueryRule::Or(MediaOrRules::new(
      or.rules
        .into_iter()
        .map(|r| {
          let mut and = vec![r];
          and.extend(nots.clone());
          MediaQueryRule::And(MediaAndRules::new(and))
        })
        .collect(),
    )),
    other => {
      let mut rules = vec![other];
      rules.extend(nots);
      MediaQueryRule::And(MediaAndRules::new(rules))
    },
  };
  MediaQuery::new(ast)
}

/// Expands shorthands, keeps string and number values, then dashes keys and transforms values.
pub(crate) fn preprocess_flat(
  style: &Obj,
  opts: &Opts,
  dash_first: bool,
) -> Res<IndexMap<String, String>> {
  let mut pairs: IndexMap<String, Val> = IndexMap::default();
  for (k, v) in style {
    // As in keyframes, Babel drops null or boolean shorthands after validating the expansion.
    if matches!(v, Val::Null | Val::Undefined | Val::Bool(_)) {
      expand(k, v, opts)?;
      continue;
    }
    for (prop, val) in expand(k, v, opts)? {
      if matches!(val, Val::Str(_) | Val::Num(_)) {
        pairs.insert(prop, val);
      }
    }
  }
  let mut out = IndexMap::default();
  for (k, v) in pairs {
    let dashed = dashify(&k).into_owned();
    // positionTry dashes before transforming. viewTransitionClass transforms first.
    let t = if dash_first {
      transform_value(&dashed, &v, opts)?
    } else {
      transform_value(&k, &v, opts)?
    };
    out.insert(dashed, t);
  }
  Ok(out)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn rule(property: &str, value: Val, key_path: &[&str]) -> PreRule {
    PreRule::Rule {
      property: property.into(),
      value,
      key_path: key_path.iter().map(|s| s.to_string()).collect(),
    }
  }

  fn class_of(r: &PreRule, opts: &Opts) -> String {
    r.compiled(opts).unwrap()[0].as_ref().unwrap().0.clone()
  }

  /// The rule cache key must not let separator characters in a value impersonate conditions.
  #[test]
  fn rule_cache_keys_do_not_collide_through_separators() {
    let opts = Opts::from_json(&serde_json::json!({}));
    let plain = rule("color", Val::Str("x\u{1}:hover\u{2}".into()), &["color"]);
    let hover = rule("color", Val::Str("x".into()), &["color", ":hover"]);
    // Either order: the second lookup must not reuse the first rule.
    let a = class_of(&plain, &opts);
    let b = class_of(&hover, &opts);
    assert_ne!(a, b);
    let arr1 = rule(
      "color",
      Val::Arr(vec![Val::Str("a\u{3}sb".into())].into()),
      &["color"],
    );
    let arr2 = rule(
      "color",
      Val::Arr(vec![Val::Str("a".into()), Val::Str("b".into())].into()),
      &["color"],
    );
    let c = class_of(&arr1, &opts);
    let d = class_of(&arr2, &opts);
    assert_ne!(c, d);
    // Fresh compiles (no cache) agree with the cached ones.
    RULES.with(|r| r.borrow_mut().clear());
    assert_eq!(class_of(&hover, &opts), b);
    RULES.with(|r| r.borrow_mut().clear());
    assert_eq!(class_of(&arr2, &opts), d);
  }
}
