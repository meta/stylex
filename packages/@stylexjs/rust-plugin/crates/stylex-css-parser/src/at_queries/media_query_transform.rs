/*!
"Last media query wins" transformation: at depth >= 1 of the style object, earlier media
queries are rewritten with negations of later ones so the last matching query wins.
*/

use super::media_query::{
  MediaAndRules, MediaNotRule, MediaOrRules, MediaQuery, MediaQueryRule, validate_media_query,
};
use stylex_macros::stylex_panic;
use stylex_oxc_ast::{
  AstBuilder, DUMMY_SP,
  allocator::{Box as ArenaBox, GetAllocator, Vec as ArenaVec},
  ast::{
    Expression as Expr, ObjectExpression as ObjectLit, ObjectProperty as KeyValueProp,
    ObjectPropertyKind as PropOrSpread, PropertyKey as PropName, PropertyKind, StringLiteral,
  },
  clone_keep,
};
use stylex_utils::collections::{FxBuildHasher, FxIndexMap, IndexMapEntry};

/// The property's key as text; `None` for numeric, bigint or computed keys.
fn key_value_str<'b>(key_value: &'b KeyValueProp<'_>) -> Option<&'b str> {
  if key_value.computed {
    return None;
  }
  match &key_value.key {
    PropName::StringLiteral(s) => s.value.as_str(),
    PropName::StaticIdentifier(id) => Some(id.name.as_str()),
    _ => None,
  }
}

/// SWC's `Prop::KeyValue`: a plain `key: value` property (not shorthand, method or accessor).
fn is_key_value(prop: &KeyValueProp<'_>) -> bool {
  prop.kind == PropertyKind::Init && !prop.method && !prop.shorthand
}

/// A key-value property with `key` and `value`, in the arena.
fn key_value<'a>(
  b: &AstBuilder<'a>,
  key: PropName<'a>,
  computed: bool,
  value: Expr<'a>,
) -> &'a KeyValueProp<'a> {
  b.allocator().alloc(KeyValueProp::new(
    DUMMY_SP,
    PropertyKind::Init,
    key,
    value,
    false,
    false,
    computed,
    b,
  ))
}

/// Entry point for the last-media-query-wins transform.
pub fn last_media_query_wins_transform<'a>(
  b: &AstBuilder<'a>,
  styles: &[&'a KeyValueProp<'a>],
) -> Vec<&'a KeyValueProp<'a>> {
  dfs_process_queries(b, styles, 0)
}

/// Create an `ObjectLit` from key-value pairs.
fn create_object_from_key_values<'a>(
  b: &AstBuilder<'a>,
  key_values: Vec<&'a KeyValueProp<'a>>,
) -> ObjectLit<'a> {
  let props = ArenaVec::from_iter_in(
    key_values
      .into_iter()
      .map(|kv| PropOrSpread::ObjectProperty(ArenaBox::new_in(clone_keep(kv, b.allocator()), b))),
    b,
  );

  ObjectLit::new(DUMMY_SP, props, b)
}

/// DFS traversal with depth tracking (upstream `dfsProcessQueries`).
fn dfs_process_queries<'a>(
  b: &AstBuilder<'a>,
  obj: &[&'a KeyValueProp<'a>],
  depth: u32,
) -> Vec<&'a KeyValueProp<'a>> {
  let mut result = Vec::with_capacity(obj.len());

  for prop in obj {
    match &prop.value {
      Expr::ObjectExpression(obj_lit) => {
        // An object with spreads/shorthands/methods is preserved unchanged so StyleX validation
        // can still report the non-static value.
        let mut key_values = Vec::with_capacity(obj_lit.properties.len());
        let mut only_key_values = true;
        for obj_prop in &obj_lit.properties {
          if let PropOrSpread::ObjectProperty(p) = obj_prop
            && is_key_value(p)
          {
            key_values.push(&**p);
          } else {
            only_key_values = false;
            break;
          }
        }

        if !only_key_values {
          result.push(*prop);
          continue;
        }

        let processed_values = dfs_process_queries(b, &key_values, depth + 1);
        let transformed_obj = create_object_from_key_values(b, processed_values);

        result.push(key_value(
          b,
          clone_keep(&prop.key, b.allocator()),
          prop.computed,
          Expr::ObjectExpression(ArenaBox::new_in(transformed_obj, b)),
        ));
      },
      _ => {
        // Non-object values pass through, including `firstThatWorks` arrays.
        result.push(*prop);
      },
    }
  }

  if depth >= 1 {
    transform_media_queries_in_result(b, result)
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

fn property_key(key_value: &KeyValueProp<'_>, index: usize) -> PropertyKey {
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
fn transform_media_queries_in_result<'a>(
  b: &AstBuilder<'a>,
  result: Vec<&'a KeyValueProp<'a>>,
) -> Vec<&'a KeyValueProp<'a>> {
  let is_media_key = |key: &str| key.starts_with("@media ");

  // Bail out before building the map so a level with no media key is returned as is.
  if !result
    .iter()
    .any(|kv| key_value_str(kv).is_some_and(is_media_key))
  {
    return result;
  }

  let mut entries: FxIndexMap<PropertyKey, &'a KeyValueProp<'a>> =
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
        (combined_query.to_string(), &current.value)
      });

    // Iterated rather than branched on, so the impossible `None` needs no arm.
    for (new_media_key, value) in rewritten.into_iter() {
      let value = clone_keep(value, b.allocator());
      let key = PropName::StringLiteral(ArenaBox::new_in(
        StringLiteral::new(
          DUMMY_SP,
          stylex_oxc_ast::str::JSStr::from_str_in(new_media_key.as_str(), b),
          None,
          b,
        ),
        b,
      ));

      match entries.entry(PropertyKey::Named(new_media_key)) {
        // Already present: keeps its position and takes this value.
        IndexMapEntry::Occupied(mut occupied) => {
          let present = *occupied.get();
          *occupied.get_mut() = key_value(
            b,
            clone_keep(&present.key, b.allocator()),
            present.computed,
            value,
          );
        },
        IndexMapEntry::Vacant(vacant) => {
          vacant.insert(key_value(b, key, false, value));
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
