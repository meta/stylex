use super::*;

#[test]
fn origin_round_trips_and_none_has_no_index() {
  assert_eq!(Origin::from_index(0).index(), Some(0));
  assert_eq!(Origin::from_index(41).index(), Some(41));
  assert_eq!(Origin::NONE.index(), None);
  assert!(Origin::NONE.is_none());
  assert!(!Origin::from_index(0).is_none());
  // The last index has no handle and reads as made by the compiler.
  assert!(Origin::from_index(u32::MAX).is_none());
}

#[test]
fn unparenthesized_reads_through_nested_parentheses() {
  let inner = Node::new(Value::Number(1.0), Origin::from_index(2));
  let paren = |node: Node, index| {
    Node::new(
      Value::Opaque(Opaque::new(OpaqueKind::Paren(Box::new(node)))),
      Origin::from_index(index),
    )
  };
  let wrapped = paren(paren(inner.clone(), 1), 0);
  assert_eq!(wrapped.unparenthesized(), &inner);
  assert_eq!(inner.unparenthesized(), &inner);
}

#[test]
fn node_kinds_follow_estree_names() {
  assert_eq!(Value::String("a".into()).node_kind(), "StringLiteral");
  assert_eq!(Value::Number(1.0).node_kind(), "NumericLiteral");
  assert_eq!(
    Value::Object(Object::default()).node_kind(),
    "ObjectExpression"
  );
  assert_eq!(Value::Array(vec![]).node_kind(), "ArrayExpression");
  assert_eq!(
    Value::Opaque(Opaque::new(OpaqueKind::Binary { logical: true })).node_kind(),
    "LogicalExpression"
  );
  assert_eq!(
    Value::Opaque(Opaque::new(OpaqueKind::Other("CallExpression"))).node_kind(),
    "CallExpression"
  );
}

#[test]
fn key_values_skip_spreads_and_methods_in_order() {
  let object = Object::new(vec![
    Prop::KeyValue(KeyValue::new(Key::Ident("a".into()), Node::number(1.0))),
    Prop::Spread,
    Prop::Other,
    Prop::KeyValue(KeyValue::new(Key::Str("a".into()), Node::number(2.0))),
  ]);
  let values: Vec<_> = object
    .key_values()
    .map(|key_value| &key_value.value.value)
    .collect();
  // Repeats stay: readers decide what a repeated key means.
  assert_eq!(values, [&Value::Number(1.0), &Value::Number(2.0)]);
}

#[test]
fn from_pairs_writes_string_keys_in_order() {
  let object = Object::from_pairs([
    ("b".to_owned(), Node::string("x")),
    ("a".to_owned(), Node::string("y")),
  ]);
  let keys: Vec<_> = object
    .key_values()
    .map(|key_value| &key_value.key)
    .collect();
  assert_eq!(keys, [&Key::Str("b".into()), &Key::Str("a".into())]);
}
