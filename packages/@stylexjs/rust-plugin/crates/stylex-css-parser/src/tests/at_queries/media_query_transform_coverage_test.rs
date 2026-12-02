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
