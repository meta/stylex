/*!
"Last media query wins" transformation: at depth >= 1 of the style object, earlier media
queries are rewritten with negations of later ones so the last matching query wins.
*/

use super::media_query::{
  MediaAndRules, MediaNotRule, MediaOrRules, MediaQuery, MediaQueryRule, validate_media_query,
};
use stylex_macros::stylex_panic;
use stylex_utils::collections::{FxBuildHasher, FxIndexMap, IndexMapEntry};
use stylex_values::{Key, KeyValue, Node, Object, Prop, Value};

/// The property's key as text; `None` for numeric, bigint or computed keys, and for a string
/// key with a lone surrogate.
fn key_value_str(key_value: &KeyValue) -> Option<&str> {
  match &key_value.key {
    Key::Str(name) | Key::Ident(name) => Some(name),
    _ => None,
  }
}

/// Entry point for the last-media-query-wins transform.
pub fn last_media_query_wins_transform(styles: Vec<KeyValue>) -> Vec<KeyValue> {
  dfs_process_queries(styles, 0)
}

/// Whether every property of `object` is written `key: value` (no spread, shorthand or method).
fn only_key_values(object: &Object) -> bool {
  object
    .props
    .iter()
    .all(|prop| matches!(prop, Prop::KeyValue(key_value) if !key_value.shorthand))
}

/// DFS traversal with depth tracking (upstream `dfsProcessQueries`).
fn dfs_process_queries(obj: Vec<KeyValue>, depth: u32) -> Vec<KeyValue> {
  let mut result = Vec::with_capacity(obj.len());

  for mut prop in obj {
    match &mut prop.value.value {
      // An object with spreads/shorthands/methods is preserved unchanged so StyleX validation
      // can still report the non-static value.
      Value::Object(object) if only_key_values(object) => {
        let key_values = std::mem::take(&mut object.props)
          .into_iter()
          .filter_map(|prop| match prop {
            Prop::KeyValue(key_value) => Some(key_value),
            _ => None,
          })
          .collect();

        let processed_values = dfs_process_queries(key_values, depth + 1);

        // The rewritten object is the compiler's own, as upstream builds a new one.
        result.push(KeyValue::new(
          prop.key,
          Node::made(Value::Object(Object::new(
            processed_values.into_iter().map(Prop::KeyValue).collect(),
          ))),
        ));
      },
      _ => {
        // Non-object values pass through, including `firstThatWorks` arrays.
        result.push(prop);
      },
    }
  }

  if depth >= 1 {
    transform_media_queries_in_result(result)
  } else {
    result
  }
}

/// What identifies a property inside one object level: its name, or its position when the
/// name is unreadable. Unlike a JS object, integer-like keys keep source order.
#[derive(PartialEq, Eq, Hash)]
enum PropertyKey {
  /// A name this pass can read, which is what an author wrote.
  Named(String),
  /// A property whose name this pass cannot read, identified by its position.
  Positional(usize),
}

impl PropertyKey {
  /// The property's name, when it has one this pass can read.
  fn name(&self) -> Option<&str> {
    match self {
      PropertyKey::Named(name) => Some(name),
      PropertyKey::Positional(_) => None,
    }
  }
}

fn property_key(key_value: &KeyValue, index: usize) -> PropertyKey {
  match key_value_str(key_value) {
    Some(name) if !name.is_empty() => PropertyKey::Named(name.to_owned()),
    _ => PropertyKey::Positional(index),
  }
}

/// One `@media` key at this level, with everything its rewrite needs.
struct MediaEntry {
  /// The authored key, exactly as it appears in the map.
  key: String,
  /// That key, parsed.
  query: MediaQuery,
}

/// Rewrite the `@media` keys of one object level so that a later query wins.
///
/// Matches upstream `dfsProcessQueries` (`delete result[old]; result[new] = value` on a JS
/// object): rewritten keys move to the end in declaration order; a key canonicalizing to an
/// existing one keeps the earlier position with the later value (a ported upstream defect); the
/// value is read at rewrite time; duplicate authored keys collapse first-position, last-value.
///
/// TODO(upstream-report): record the facebook/stylex issue number here and in
/// the ADR once the report drafted for it is filed.
fn transform_media_queries_in_result(result: Vec<KeyValue>) -> Vec<KeyValue> {
  let is_media_key = |key: &str| key.starts_with("@media ");

  // Bail out before building the map so a level with no media key is returned as is.
  if !result
    .iter()
    .any(|kv| key_value_str(kv).is_some_and(is_media_key))
  {
    return result;
  }

  let mut entries: FxIndexMap<PropertyKey, KeyValue> =
    FxIndexMap::with_capacity_and_hasher(result.len(), FxBuildHasher);
  for (index, kv) in result.into_iter().enumerate() {
    entries.insert(property_key(&kv, index), kv);
  }

  let media_keys = entries
    .keys()
    .filter_map(PropertyKey::name)
    .filter(|name| is_media_key(name))
    .map(str::to_owned)
    .collect::<Vec<_>>();

  let mut media_entries: Vec<MediaEntry> = Vec::with_capacity(media_keys.len());
  for key in media_keys {
    // Validated, not just parsed: the tokenizer synthesizes a closing paren at end of input.
    match validate_media_query(&key) {
      Ok(query) => media_entries.push(MediaEntry { key, query }),
      Err(_) => {
        // Hard error: no later phase rejects it. The caller reports invalid media query syntax.
        stylex_panic!("Invalid media query: {}", key);
      },
    }
  }

  // Each key negates the queries declared after it: suffixes of one list, sliced when consumed.
  let declared_queries: Vec<MediaQuery> = media_entries
    .iter()
    .map(|entry| entry.query.clone())
    .collect();

  // `shift_remove` keeps order at a quadratic cost; fine at style-object sizes.
  for (index, entry) in media_entries.into_iter().enumerate() {
    // The lookup cannot miss. The value is read now, so an earlier rewrite that landed on a
    // later key is what that key carries.
    let rewritten = entries
      .shift_remove(&PropertyKey::Named(entry.key))
      .map(|current| {
        let later_queries = declared_queries[index + 1..].to_vec();
        let combined_query = combine_media_query_with_negations(entry.query, later_queries);
        (combined_query.to_string(), current.value)
      });

    // Iterated rather than branched on, so the impossible `None` needs no arm.
    for (new_media_key, value) in rewritten.into_iter() {
      match entries.entry(PropertyKey::Named(new_media_key.clone())) {
        // Already present: keeps its position and takes this value.
        IndexMapEntry::Occupied(mut occupied) => occupied.get_mut().value = value,
        IndexMapEntry::Vacant(vacant) => {
          vacant.insert(KeyValue::new(Key::Str(new_media_key), value));
        },
      }
    }
  }

  entries.into_values().collect()
}

/// Combine a media query with the negations of every query that follows it.
fn combine_media_query_with_negations(
  current: MediaQuery,
  negations: Vec<MediaQuery>,
) -> MediaQuery {
  if negations.is_empty() {
    return current;
  }

  let not_rules: Vec<MediaQueryRule> = negations
    .into_iter()
    .map(|mq| MediaQueryRule::Not(MediaNotRule::new(mq.queries)))
    .collect();

  let combined_ast = match current.queries {
    MediaQueryRule::Or(or_rules) => {
      let new_rules = or_rules
        .rules
        .into_iter()
        .map(|rule| {
          let mut and_rules = vec![rule];
          and_rules.extend(not_rules.clone());
          MediaQueryRule::And(MediaAndRules::new(and_rules))
        })
        .collect();
      MediaQueryRule::Or(MediaOrRules::new(new_rules))
    },
    other => {
      let mut rules = vec![other];
      rules.extend(not_rules);
      MediaQueryRule::And(MediaAndRules::new(rules))
    },
  };

  MediaQuery::new(combined_ast)
}

#[cfg(test)]
#[path = "../tests/at_queries/media_query_transform_test.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/at_queries/media_query_transform_coverage_test.rs"]
mod media_query_transform_coverage_test;
