use std::borrow::Cow;

use log::warn;
use rustc_hash::FxHashSet;
use stylex_css_parser::at_queries::media_query_transform::last_media_query_wins_transform;
use stylex_macros::stylex_panic;
use stylex_structures::pre_rule_value::PreRuleValue;
use stylex_structures::value_read::{key_name, key_values, raw_value};
use stylex_utils::collections::{FxIndexMap as IndexMap, FxIndexSet as IndexSet};
use stylex_values::{KeyValue, Node, OpaqueKind, Prop, Value};

use crate::shared::{
  structures::{
    null_pre_rule::NullPreRule,
    pre_rule::{PreRules, StylesPreRule},
    pre_rule_set::PreRuleSet,
  },
  style_host::StyleHost,
};
use stylex_constants::constants::messages::{
  ILLEGAL_PROP_ARRAY_VALUE, ILLEGAL_PROP_VALUE, INVALID_MEDIA_QUERY_SYNTAX, non_static_value,
};
use stylex_css::utils::condition::is_conditional_key;
use stylex_regex::regex::CSS_VAR_REFERENCE;
use stylex_structures::{order_pair::OrderPair, raw_value::TRawValue};

use super::flat_map_expanded_shorthands::flat_map_expanded_shorthands;

/// The key path, with the property appended when the path doesn't already name the key.
fn normalize_key_path(key_path: &[String], key: &str, property: &str) -> Vec<String> {
  if key_path.iter().any(|step| step == key) {
    key_path
      .iter()
      .map(|step| {
        if step == key {
          property.to_string()
        } else {
          step.clone()
        }
      })
      .collect()
  } else {
    let mut new_key_path = Vec::with_capacity(key_path.len() + 1);

    new_key_path.extend_from_slice(key_path);
    new_key_path.push(property.to_string());

    new_key_path
  }
}

pub(crate) fn flatten_raw_style_object(
  style: Vec<KeyValue>,
  host: &mut dyn StyleHost,
) -> IndexMap<String, PreRules> {
  let processed_style = if host.state().options().enable_media_query_order {
    let transform_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      last_media_query_wins_transform(style)
    }));

    match transform_result {
      Ok(transformed) => transformed,
      Err(_) => {
        stylex_panic!("{}", INVALID_MEDIA_QUERY_SYNTAX);
      },
    }
  } else {
    style
  };

  flatten_raw_style_object_logic(&processed_style, &mut vec![], host)
}

/// Warns about a key the variable-reference regex gave up on and treats it as no match
/// (unreachable; excluded from coverage).
#[cfg_attr(coverage_nightly, coverage(off))]
fn report_unmatched_key(error: impl std::fmt::Display) -> bool {
  warn!("Error matching CSS_VAR_REFERENCE: {error}. Skipping pattern match.");

  false
}

/// The key minus its first four and last UTF-16 units (`var(` and `)`), as JavaScript slices it.
/// A character split by the cut is kept whole.
fn var_reference_name(key: &str) -> String {
  let units = |text: &str| text.chars().map(char::len_utf16).sum::<usize>();
  let last = units(key).saturating_sub(1);

  let mut name = String::with_capacity(key.len());
  let mut unit = 0;

  for character in key.chars() {
    let next = unit + character.len_utf16();

    if next > 4 && unit < last {
      name.push(character);
    }

    unit = next;
  }

  name
}

pub(crate) fn flatten_raw_style_object_logic(
  style: &[KeyValue],
  key_path: &mut Vec<String>,
  host: &mut dyn StyleHost,
) -> IndexMap<String, PreRules> {
  flatten_entries(
    &mut style
      .iter()
      .map(|property| (key_name(&property.key), &property.value)),
    key_path,
    host,
    None,
  )
}

/// One property, written under `key`.
fn flatten_entry(
  key: Cow<'_, str>,
  value: &Node,
  key_path: &mut Vec<String>,
  host: &mut dyn StyleHost,
  first_order: Option<&mut IndexSet<String>>,
) -> IndexMap<String, PreRules> {
  flatten_entries(
    &mut std::iter::once((key, value)),
    key_path,
    host,
    first_order,
  )
}

// Babel's inner flatten keeps duplicates; most callers need only the keep-last map. Also
// records first appearance for conditional-property aggregation.
fn flatten_entries<'n>(
  style: &mut dyn Iterator<Item = (Cow<'n, str>, &'n Node)>,
  key_path: &mut Vec<String>,
  host: &mut dyn StyleHost,
  mut first_order: Option<&mut IndexSet<String>>,
) -> IndexMap<String, PreRules> {
  let mut flattened: IndexMap<String, PreRules> =
    IndexMap::with_capacity_and_hasher(style.size_hint().0, Default::default());

  for (key, value) in style {
    let key: &str = key.as_ref();

    // A `var(--name)` key is named by what the brackets wrap; others keep the authored name.
    // `flat_map_expanded_shorthands.rs` asks a second, wider question of the same key.
    let css_property_key: Cow<'_, str> = if CSS_VAR_REFERENCE
      .is_match(key)
      .unwrap_or_else(report_unmatched_key)
    {
      Cow::Owned(var_reference_name(key))
    } else {
      Cow::Borrowed(key)
    };

    match &value.value {
      Value::Array(property_array) => {
        // Expand each array value and collect values per property.

        let mut equivalent_pairs: IndexMap<String, Vec<TRawValue>> = IndexMap::default();

        property_array.iter().for_each(|each_val| {
          if let Some(element) = each_val {
            match &element.node.value {
              // `null` adds no value but still registers its properties, so an all-`null`
              // array yields a `NullPreRule` per property. Validators refuse other literals.
              property_lit @ (Value::String(_)
              | Value::IllFormedString(_)
              | Value::Number(_)
              | Value::Null) => {
                let pairs = flat_map_expanded_shorthands(
                  (
                    Cow::Borrowed(css_property_key.as_ref()),
                    match raw_value(property_lit) {
                      Some(val) => PreRuleValue::Raw(val),
                      None => PreRuleValue::Null,
                    },
                  ),
                  host.state().options(),
                );

                for OrderPair(property, val) in pairs.iter() {
                  let values = match equivalent_pairs.get_mut(property.as_ref()) {
                    Some(values) => values,
                    None => equivalent_pairs.entry(property.to_string()).or_default(),
                  };

                  if let Some(val) = val {
                    values.push(val.clone());
                  }
                }
              },
              _ => stylex_panic!("{}", ILLEGAL_PROP_ARRAY_VALUE),
            }
          }
        });

        for (property, values) in equivalent_pairs {
          // Drop falsy values, then deduplicate by JS identity: every repeat is
          // removed, not just adjacent ones, and `0` and `"0"` stay distinct.
          let mut seen = FxHashSet::default();
          let mut values = values
            .into_iter()
            .filter(|value| !value.is_falsy())
            .filter(|value| seen.insert(value.identity_key()))
            .collect::<Vec<TRawValue>>();

          if values.is_empty() {
            let pre_rule = PreRules::NullPreRule(NullPreRule::new());

            insert_or_update_rule_with_shifting_index(
              &mut flattened,
              &mut first_order,
              &property,
              pre_rule,
            );
          } else {
            // Non-empty: the empty case is the branch above.
            let pre_rule_value = match values.len() {
              1 => PreRuleValue::Raw(values.swap_remove(0)),
              _ => PreRuleValue::Vec(values),
            };

            // Fallback lists are named after the authored key, as in the reference.
            let normalized_key_path = normalize_key_path(key_path, key, property.as_str());

            let pre_rule = PreRules::StylesPreRule(StylesPreRule::new(
              property.as_str(),
              pre_rule_value,
              Some(normalized_key_path),
            ));
            insert_or_update_rule_with_shifting_index(
              &mut flattened,
              &mut first_order,
              &property,
              pre_rule,
            );
          }
        }
      },
      property_lit if property_lit.is_literal() => {
        if !is_conditional_key(&css_property_key) {
          let value = raw_value(property_lit);

          let pairs = flat_map_expanded_shorthands(
            (
              Cow::Borrowed(css_property_key.as_ref()),
              match value {
                Some(val) => PreRuleValue::Raw(val),
                None => PreRuleValue::Null,
              },
            ),
            host.state().options(),
          );

          for OrderPair(property, pre_rule) in pairs.into_iter() {
            let property: &str = property.as_ref();

            if let Some(pair_value) = pre_rule {
              let normalized_key_path =
                normalize_key_path(key_path, css_property_key.as_ref(), property);

              let pre_rule = PreRules::StylesPreRule(StylesPreRule::new(
                property,
                PreRuleValue::Raw(pair_value),
                Some(normalized_key_path),
              ));

              insert_or_update_rule_with_shifting_index(
                &mut flattened,
                &mut first_order,
                property,
                pre_rule,
              );
            } else {
              let pre_rule = PreRules::NullPreRule(NullPreRule::new());
              insert_or_update_rule_with_shifting_index(
                &mut flattened,
                &mut first_order,
                property,
                pre_rule,
              );
            }
          }
        }
      },
      Value::Opaque(opaque) => match &opaque.kind {
        OpaqueKind::Template(_) => {
          let result = host.template_text(value);

          let normalized_key_path = normalize_key_path(
            key_path,
            css_property_key.as_ref(),
            css_property_key.as_ref(),
          );

          let pre_rule = PreRules::StylesPreRule(StylesPreRule::new(
            css_property_key.as_ref(),
            PreRuleValue::string(result),
            Some(normalized_key_path),
          ));

          if let Some(order) = &mut first_order {
            order.insert(css_property_key.to_string());
          }
          flattened.insert(css_property_key.into_owned(), pre_rule);
        },
        OpaqueKind::Ident(name) => match host.resolve_ident(value) {
          Some(initializer) => {
            let inner_flattened = flatten_entry(
              Cow::Borrowed(key),
              &initializer,
              key_path,
              host,
              first_order.as_deref_mut(),
            );

            flattened.extend(inner_flattened);
          },
          // `undefined` is a confident value: refuse it as a non-style value, as the reference
          // does.
          None if name == "undefined" => refuse_undefined(),
          None => {
            stylex_panic!("{}", non_static_value("stylex"));
          },
        },
        OpaqueKind::Binary { .. } => {
          let result = host.binary_number(value);

          let inner_flattened = flatten_entry(
            Cow::Borrowed(key),
            &Node::number(result),
            key_path,
            host,
            first_order.as_deref_mut(),
          );

          flattened.extend(inner_flattened)
        },
        OpaqueKind::Call => stylex_panic!("{}", non_static_value("stylex")),
        _ => {
          stylex_panic!("{}", ILLEGAL_PROP_VALUE)
        },
      },
      // A plain `undefined`, as an evaluator without bindings folds it.
      Value::Undefined => refuse_undefined(),
      Value::Object(obj) => {
        if !is_conditional_key(&css_property_key) {
          if obj.props.is_empty() {
            return flattened;
          }
          let mut equivalent_pairs: IndexMap<String, IndexMap<String, PreRules>> =
            IndexMap::default();

          for prop in &obj.props {
            if let Prop::KeyValue(inner_key_value) = prop {
              let condition = key_name(&inner_key_value.key).into_owned();

              let mut key_path = if !key_path.is_empty() {
                let mut new_key_path = key_path.clone();
                new_key_path.push(condition.clone());
                new_key_path
              } else {
                vec![css_property_key.to_string(), condition.clone()]
              };

              let mut first_properties = IndexSet::default();
              // The value is read under the property's own name.
              let mut pairs = flatten_entry(
                Cow::Borrowed(css_property_key.as_ref()),
                &inner_key_value.value,
                &mut key_path,
                host,
                Some(&mut first_properties),
              );

              // Aggregate by each property's first appearance in Babel's appended list.
              for property in first_properties {
                let pre_rule = pairs
                  .swap_remove(&property)
                  .expect("recorded flattened property has its final rule");
                equivalent_pairs
                  .entry(property)
                  .or_default()
                  .insert(condition.clone(), pre_rule);
              }
            } else {
              stylex_panic!("{}", non_static_value("stylex"));
            }
          }

          for (property, obj) in equivalent_pairs.iter() {
            let sorted_keys: Vec<&String> = obj.keys().collect();

            let rules: Vec<PreRules> = sorted_keys
              .iter()
              .map(|condition| obj[*condition].clone())
              .collect();

            // Babel appends this pair, then removes earlier duplicates while
            // retaining the last slot (2d42d72 flatten-raw-style-obj.js:158-166;
            // stylex-create.js:59-74).
            insert_or_update_rule_with_shifting_index(
              &mut flattened,
              &mut first_order,
              property,
              PreRuleSet::create(rules),
            );
          }
        } else {
          let inner_key_values = key_values(obj);

          let mut key_path = key_path.clone();
          key_path.push(key.to_owned());

          let mut first_properties = IndexSet::default();
          let mut pairs = flatten_entries(
            &mut inner_key_values
              .into_iter()
              .map(|key_value| (key_name(&key_value.key), &key_value.value)),
            &mut key_path,
            host,
            first_order.as_ref().map(|_| &mut first_properties),
          );

          if first_order.is_some() {
            let pairs = first_properties.into_iter().map(|property| {
              let rule = pairs
                .swap_remove(&property)
                .expect("recorded prefixed property has its final rule");
              (property, rule)
            });
            insert_prefixed_rules(&mut flattened, &mut first_order, &css_property_key, pairs);
          } else {
            insert_prefixed_rules(&mut flattened, &mut first_order, &css_property_key, pairs);
          }
        }
      },
      _ => {
        stylex_panic!("{}", ILLEGAL_PROP_VALUE)
      },
    };
  }

  flattened
}

/// The refusal for an `undefined` style value: a plain error, as the reference throws.
fn refuse_undefined() -> ! {
  stylex_macros::stylex_error::mark_panic_plain();
  stylex_panic!("{}", ILLEGAL_PROP_VALUE)
}

fn insert_prefixed_rules(
  flattened: &mut IndexMap<String, PreRules>,
  first_order: &mut Option<&mut IndexSet<String>>,
  prefix: &str,
  pairs: impl IntoIterator<Item = (String, PreRules)>,
) {
  for (property, rule) in pairs {
    insert_or_update_rule_with_shifting_index(
      flattened,
      first_order,
      &format!("{prefix}_{property}"),
      rule,
    );
  }
}

fn insert_or_update_rule_with_shifting_index(
  flattened: &mut IndexMap<String, PreRules>,
  first_order: &mut Option<&mut IndexSet<String>>,
  property: &str,
  pre_rule: PreRules,
) {
  if let Some(order) = first_order {
    order.insert(property.to_owned());
  }
  if let Some(index) = flattened.get_index_of(property) {
    flattened.shift_remove_index(index);
  }

  flattened.insert(property.to_owned(), pre_rule);
}

#[cfg(test)]
#[path = "tests/flatten_raw_style_object_tests.rs"]
mod tests;
