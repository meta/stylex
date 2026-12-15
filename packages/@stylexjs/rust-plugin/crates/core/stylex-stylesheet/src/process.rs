//! Final stylesheet processing: constant resolution, total ordering, and layers.
use super::{ProcessStylexRulesConfig, RuleEntry, RuleFields, UseLayers};
use regex::Regex;
use serde_json::Value;
use std::{borrow::Cow, cmp::Ordering, sync::OnceLock};
use stylex_css::utils::collections::{FxHashMap, FxHashSet, FxIndexMap as IndexMap};
use stylex_css::utils::compare_strings::compare_strings;

pub fn process_stylex_rules_checked(
  rules: &[RuleEntry],
  config: Option<&ProcessStylexRulesConfig>,
) -> Result<String, String> {
  if rules.is_empty() {
    return Ok(String::new());
  }
  let config = config.cloned().unwrap_or_default();
  let mut constants = IndexMap::default();
  for rule in rules {
    if rule.1.const_key.is_some()
      && let Some(value) = &rule.1.const_val
      && !value.is_null()
    {
      constants.insert(format!("var(--{})", rule.0), value.clone());
    }
  }
  if !resolve_aliases(&mut constants)? {
    for i in 0..constants.len() {
      let value = resolve(&constants[i], &constants, &mut FxHashSet::default())?;
      constants[i] = value;
    }
  }
  let mut processed = Vec::with_capacity(rules.len());
  for rule in rules {
    if rule.1.const_key.is_some()
      && rule
        .1
        .const_val
        .as_ref()
        .is_some_and(|value| !value.is_null())
    {
      continue;
    }
    let RuleEntry(name, fields, priority) = rule;
    processed.push(RuleEntry(
      name.clone(),
      RuleFields {
        ltr: replace_constants(&fields.ltr, &constants),
        rtl: fields
          .rtl
          .as_ref()
          .map(|value| replace_constants(value, &constants)),
        const_key: fields.const_key.clone(),
        const_val: fields.const_val.clone(),
      },
      adjust_priority(&fields.ltr, *priority, &constants),
    ));
  }
  // Sort keys, read once per rule rather than in every comparison.
  let mut chains = FxHashMap::default();
  let keys: Vec<_> = processed
    .iter()
    .map(|rule| {
      let ltr = rule.1.ltr.as_str();
      let width = if ltr.starts_with('@') {
        chains
          .entry(super::media::width_chain_key(ltr))
          .or_insert_with(|| super::media::width_key(ltr))
          .clone()
      } else {
        None
      };
      (declared_property(ltr), width, declaration(ltr))
    })
    .collect();
  let mut order: Vec<usize> = (0..processed.len()).collect();
  order.sort_by(|&i, &j| {
    let (a, b) = (&processed[i], &processed[j]);
    // As in JavaScript, a NaN priority difference compares equal, skipping the tie-breaks.
    let Some(priority) = a.2.partial_cmp(&b.2) else {
      return Ordering::Equal;
    };
    if priority != Ordering::Equal {
      return priority;
    }
    if config.use_legacy_classnames_sort {
      return compare_strings(&a.0, &b.0);
    }
    let ((a_property, a_width, a_declaration), (b_property, b_width, b_declaration)) =
      (&keys[i], &keys[j]);
    compare_strings(a_property, b_property)
      .then_with(|| compare_width(a_width.as_ref(), b_width.as_ref()))
      .then_with(|| compare_strings(a_declaration, b_declaration))
      .then_with(|| compare_strings(&a.1.ltr, &b.1.ltr))
  });
  drop(keys);
  let mut slots: Vec<_> = processed.into_iter().map(Some).collect();
  let processed: Vec<RuleEntry> = order.iter().map(|&i| slots[i].take().unwrap()).collect();
  let float_vars = super::get_logical_float_vars(&processed);
  let grouped = super::group_rules_by_priority(&processed);
  let (use_layers, before, after, prefix) = match &config.use_layers {
    UseLayers::Bool(value) => (*value, Vec::new(), Vec::new(), String::new()),
    UseLayers::Config(value) => (
      true,
      value.before.clone(),
      value.after.clone(),
      value.prefix.clone(),
    ),
  };
  let header = if use_layers {
    format!(
      "\n@layer {};\n",
      before
        .into_iter()
        .chain((0..grouped.len()).map(|i| super::layer_name(i, &prefix)))
        .chain(after)
        .collect::<Vec<_>>()
        .join(", ")
    )
  } else {
    String::new()
  };
  let mut css = Vec::new();
  for (i, group) in grouped.iter().enumerate() {
    if !use_layers {
      css.push(collect(*group, i, false, &config));
      continue;
    }
    let unlayered: Vec<_> = group.iter().filter(|r| r.2 == 0.0).collect();
    let layerable: Vec<_> = group.iter().filter(|r| r.2 > 0.0).collect();
    let mut parts = Vec::new();
    if !unlayered.is_empty() {
      parts.push(collect(unlayered, i, true, &config));
    }
    if !layerable.is_empty() {
      parts.push(format!(
        "@layer {}{{\n{}\n}}",
        super::layer_name(i, &prefix),
        collect(layerable, i, true, &config)
      ));
    }
    css.push(parts.join("\n"));
  }
  Ok(format!("{float_vars}{header}{}", css.join("\n")))
}
fn var_pattern() -> &'static Regex {
  static RE: OnceLock<Regex> = OnceLock::new();
  RE.get_or_init(|| Regex::new(r"var\((--[A-Za-z0-9_-]+)\)").unwrap())
}

/// Resolves exact token aliases by path compression. Compound expressions keep ordered expansion.
fn resolve_aliases(constants: &mut IndexMap<String, Value>) -> Result<bool, String> {
  let n = constants.len();
  if n < 2 {
    return Ok(false);
  }
  let mut next = Vec::with_capacity(n);
  for value in constants.values() {
    let edge = match value {
      Value::Array(_) | Value::Object(_) => return Ok(false),
      Value::String(s) if s.contains("var(") => {
        let Some(m) = var_pattern().find(s) else {
          next.push(None);
          continue;
        };
        if m.len() != s.len() {
          return Ok(false);
        }
        constants.get_index_of(s)
      },
      _ => None,
    };
    next.push(edge);
  }
  let mut seen = vec![usize::MAX; n];
  let mut path = Vec::new();
  for start in 0..n {
    if next[start].is_none() {
      continue;
    }
    let mut end = start;
    while let Some(node) = next[end] {
      if seen[node] == start {
        let (key, _) = constants.get_index(node).unwrap();
        let name = &key[4..key.len() - 1];
        return Err(format!("circular reference detected for constant {name}"));
      }
      seen[node] = start;
      path.push(end);
      end = node;
    }
    let value = value_text(&constants[end]);
    for i in path.drain(..) {
      next[i] = None;
      constants[i] = Value::String(value.clone());
    }
  }
  Ok(true)
}

fn resolve(
  value: &Value,
  constants: &IndexMap<String, Value>,
  visited: &mut FxHashSet<String>,
) -> Result<Value, String> {
  let Some(value) = value.as_str() else {
    return Ok(value.clone());
  };
  let mut output = String::new();
  let mut at = 0;
  for captures in var_pattern().captures_iter(value) {
    let m = captures.get(0).unwrap();
    let name = &captures[1];
    let key = format!("var({name})");
    output.push_str(&value[at..m.start()]);
    if visited.contains(name) {
      return Err(format!("circular reference detected for constant {name}"));
    }
    if let Some(value) = constants.get(&key) {
      visited.insert(name.to_owned());
      output.push_str(&value_text(&resolve(value, constants, visited)?));
      visited.remove(name);
    } else {
      output.push_str(m.as_str());
    }
    at = m.end();
  }
  output.push_str(&value[at..]);
  Ok(Value::String(output))
}
fn value_text(value: &Value) -> String {
  match value {
    Value::String(v) => v.clone(),
    Value::Number(v) => stylex_css::utils::number::to_js_string(v.as_f64().unwrap()),
    value => value.to_string(),
  }
}
/// A `--<key>` custom property name. The whitespace class is JS `\\s`, as in Babel.
const CUSTOM_PROPERTY_KEY: &str = r#"--[^\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF},:;)(}{'"]+"#;
fn var_usage_pattern() -> &'static Regex {
  static RE: OnceLock<Regex> = OnceLock::new();
  // `var(--key, fallback)` is not matched, so those stay overridable.
  RE.get_or_init(|| Regex::new(&format!(r"var\({CUSTOM_PROPERTY_KEY}\)")).unwrap())
}
fn override_key_pattern() -> &'static Regex {
  static RE: OnceLock<Regex> = OnceLock::new();
  RE.get_or_init(|| Regex::new(&format!("({CUSTOM_PROPERTY_KEY}):")).unwrap())
}
/// Substitutes the constants a rule references in one pass. A `--key:` override (#1219) is
/// rewritten to the variable its constant aliases, one step only, so rewrites cannot cascade.
fn replace_constants(input: &str, constants: &IndexMap<String, Value>) -> String {
  if constants.is_empty() || !input.contains("--") {
    return input.to_owned();
  }
  let values = replace_found(var_usage_pattern(), input, |m| {
    constants.get(m).map(value_text)
  });
  // The match is the key and its `:`.
  replace_found(override_key_pattern(), &values, |m| {
    let value = constants.get(&format!("var({})", &m[..m.len() - 1]))?;
    let replacement = value_text(value);
    if !(replacement.starts_with("var(") && replacement.ends_with(')')) {
      return None;
    }
    let inside = replacement[4..replacement.len() - 1].trim();
    let target = inside.split(',').next().unwrap_or(inside).trim();
    Some(format!("{target}:"))
  })
  .into_owned()
}
/// `replace_all` where `f` returning `None` keeps the match. Borrows `text` if nothing changes.
fn replace_found<'t>(
  re: &Regex,
  text: &'t str,
  mut f: impl FnMut(&str) -> Option<String>,
) -> Cow<'t, str> {
  let mut out = String::new();
  let mut at = 0;
  for m in re.find_iter(text) {
    if let Some(replacement) = f(m.as_str()) {
      out.push_str(&text[at..m.start()]);
      out.push_str(&replacement);
      at = m.end();
    }
  }
  if at == 0 {
    return Cow::Borrowed(text);
  }
  out.push_str(&text[at..]);
  Cow::Owned(out)
}
fn adjust_priority(input: &str, priority: f64, constants: &IndexMap<String, Value>) -> f64 {
  let mut adjusted = priority;
  for m in var_pattern().find_iter(input) {
    if !input[m.end()..].starts_with('{') {
      continue;
    }
    let placeholder = m.as_str();
    let share = stylex_css::css::common::get_priority(placeholder);
    if let Some(Value::String(value)) = constants.get(placeholder)
      && value.starts_with('@')
      && adjusted >= share
    {
      adjusted += stylex_css::css::common::get_priority(value) - share;
    }
  }
  adjusted
}
fn declaration(rule: &str) -> &str {
  rule.rfind('{').map(|i| &rule[i..]).unwrap_or(rule)
}
fn declared_property(rule: &str) -> &str {
  let decl = rule.rfind('{').map(|i| &rule[i + 1..]).unwrap_or(rule);
  decl.find(':').map(|i| &decl[..i]).unwrap_or(decl)
}
fn compare_width(
  a: Option<&super::media::WidthKey>,
  b: Option<&super::media::WidthKey>,
) -> Ordering {
  match (a, b) {
    (None, None) => Ordering::Equal,
    (None, Some(_)) => Ordering::Greater,
    (Some(_), None) => Ordering::Less,
    (Some(a), Some(b)) => compare_strings(&a.context, &b.context)
      .then_with(|| b.min.cmp(&a.min))
      .then_with(|| {
        if a.min {
          a.value.total_cmp(&b.value)
        } else {
          b.value.total_cmp(&a.value)
        }
      }),
  }
}
fn collect<'r>(
  group: impl IntoIterator<Item = &'r RuleEntry>,
  index: usize,
  layers: bool,
  config: &ProcessStylexRulesConfig,
) -> String {
  let mut unique = IndexMap::<&str, &RuleFields>::default();
  for rule in group {
    unique.insert(&rule.0, &rule.1);
  }
  static THEMES: OnceLock<Regex> = OnceLock::new();
  let themes =
    THEMES.get_or_init(|| Regex::new(r"\.([a-zA-Z0-9]+), \.([a-zA-Z0-9]+):root").unwrap());
  let prepare = |rule: &str| {
    let rule = if !layers && !config.legacy_disable_layers {
      super::add_specificity_level(rule, index)
    } else {
      rule.to_owned()
    };
    match themes.replace_all(&rule, ".$1.$1, .$1.$1:root") {
      Cow::Borrowed(_) => rule,
      Cow::Owned(replaced) => replaced,
    }
  };
  let mut out = String::new();
  let mut first = true;
  let mut push = |line: &str| {
    if !first {
      out.push('\n');
    }
    first = false;
    out.push_str(line);
  };
  for rule in unique.into_values() {
    let ltr = prepare(&rule.ltr);
    match rule.rtl.as_ref().filter(|v| !v.is_empty()) {
      None => push(&ltr),
      Some(rtl) => {
        let rtl = prepare(rtl);
        if config.enable_ltr_rtl_comments {
          push(&format!("/* @ltr begin */{ltr}/* @ltr end */"));
          push(&format!("/* @rtl begin */{rtl}/* @rtl end */"));
        } else {
          push(&super::add_ancestor_selector(&ltr, "html:not([dir='rtl'])"));
          push(&super::add_ancestor_selector(&rtl, "html[dir='rtl']"));
        }
      },
    }
  }
  out
}
