use super::*;
use stylex_values as sv;

fn str_kv(key: &str, value: &str) -> sv::KeyValue {
  sv::KeyValue::new(sv::Key::Str(key.to_owned()), sv::Node::string(value))
}

fn num_kv(key: f64, value: &str) -> sv::KeyValue {
  sv::KeyValue::new(sv::Key::Num(key), sv::Node::string(value))
}

#[cfg(test)]
mod key_value_str_coverage {}

#[cfg(test)]
mod dfs_coverage {}

#[cfg(test)]
mod transform_media_coverage {}

#[cfg(test)]
mod ident_key_integration {
  use super::*;

  /// Two numeric keys stay two properties, as in a JavaScript object, rather than merging.
  #[test]
  fn two_unrenderable_keys_stay_two_properties() {
    let inner_obj = sv::Object::new(vec![
      sv::Prop::KeyValue(str_kv("default", "1 / 2")),
      sv::Prop::KeyValue(num_kv(0.0, "zero")),
      sv::Prop::KeyValue(num_kv(1.0, "one")),
      // A media key, so the rewrite runs at all rather than returning early.
      sv::Prop::KeyValue(str_kv("@media (min-width: 100px)", "1 / 3")),
    ]);

    let outer_prop = sv::KeyValue::new(
      sv::Key::Str("gridColumn".to_owned()),
      sv::Node::made(sv::Value::Object(inner_obj)),
    );

    let result = last_media_query_wins_transform(vec![outer_prop]);

    match &result[0].value.value {
      sv::Value::Object(inner) => assert_eq!(inner.props.len(), 4),
      other => panic!("Expected Object value, got {other:?}"),
    }
  }
}

/// An object that is not plain `key: value` pairs is passed through unchanged, so validation
/// can still refuse it with its own message.
#[cfg(test)]
mod passthrough {
  use super::*;

  fn media_object(extra: sv::Prop) -> sv::Node {
    sv::Node::new(
      sv::Value::Object(sv::Object::new(vec![
        sv::Prop::KeyValue(str_kv("default", "red")),
        sv::Prop::KeyValue(str_kv("@media (min-width: 100px)", "blue")),
        sv::Prop::KeyValue(str_kv("@media (min-width: 200px)", "green")),
        extra,
      ])),
      sv::Origin::new(std::num::NonZeroU64::MIN, 7),
    )
  }

  #[test]
  fn keeps_an_object_with_a_spread_shorthand_or_method_as_written() {
    let shorthand = sv::Prop::KeyValue(sv::KeyValue {
      key: sv::Key::Ident("color".into()),
      value: sv::Node::made(sv::Value::Opaque(sv::Opaque::new(sv::OpaqueKind::Ident(
        "color".into(),
      )))),
      shorthand: true,
    });

    for extra in [sv::Prop::Spread, sv::Prop::Other, shorthand] {
      let input = sv::KeyValue::new(sv::Key::Str("color".into()), media_object(extra));
      let result = last_media_query_wins_transform(vec![input.clone()]);
      assert_eq!(result, vec![input]);
    }
  }

  #[test]
  fn a_rewritten_object_is_the_compilers_own() {
    let input = sv::KeyValue::new(
      sv::Key::Str("color".into()),
      media_object(sv::Prop::KeyValue(str_kv("x", "y"))),
    );
    let result = last_media_query_wins_transform(vec![input]);
    assert!(result[0].value.origin.is_none());
    let keys: Vec<_> = result[0]
      .value
      .value
      .as_object()
      .unwrap()
      .key_values()
      .map(|kv| kv.key.clone())
      .collect();
    assert_eq!(
      keys,
      [
        sv::Key::Str("default".into()),
        sv::Key::Str("x".into()),
        sv::Key::Str("@media (min-width: 100px) and (max-width: 199.98px)".into()),
        sv::Key::Str("@media (min-width: 200px)".into()),
      ]
    );
  }
}
