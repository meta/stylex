use stylex_values::{Element, Key, Node, OpaqueKind, Prop, TemplateText, Value};

use super::*;
use crate::ast::tests::{builder, expr};

/// An evaluated value with every shape the converter numbers.
fn sample() -> &'static Expr<'static> {
  expr(
    r#"{
      "color": "red",
      "margin": [1, , (("x")), ...rest],
      ...9,
      width,
      ":hover": { "default": 1 + 2, "tpl": `t`, "call": f() },
    }"#,
  )
}

fn nodes_of<'n>(node: &'n Node, into: &mut Vec<&'n Node>) {
  into.push(node);
  match &node.value {
    Value::Array(items) => {
      for element in items.iter().flatten() {
        nodes_of(&element.node, into);
      }
    },
    Value::Object(object) => {
      for key_value in object.key_values() {
        nodes_of(&key_value.value, into);
      }
    },
    Value::Opaque(opaque) => {
      if let OpaqueKind::Paren(inner) = &opaque.kind {
        nodes_of(inner, into);
      }
    },
    _ => {},
  }
}

#[test]
fn every_origin_finds_the_expression_its_node_was_made_from() {
  let root = sample();
  let node = Numbering::starting_at(std::num::NonZeroU64::MIN, 5).node(root);

  let mut nodes = Vec::new();
  nodes_of(&node, &mut nodes);
  assert_eq!(nodes.len(), 13);

  for node in nodes {
    let index = node.origin.index().expect("a converted node has an origin");
    let found = Finder::new(5, index)
      .expr(root)
      .unwrap_or_else(|| panic!("origin {index} not found"));
    // A subtree is numbered contiguously, so converting the found expression
    // from the same index rebuilds the node exactly, origins included.
    assert_eq!(
      &Numbering::starting_at(std::num::NonZeroU64::MIN, index).node(found),
      node
    );
  }

  assert!(Finder::new(5, 100).expr(root).is_none());
  assert!(Finder::new(5, 4).expr(root).is_none());
}

#[test]
fn shapes_convert_to_their_values() {
  let node = Numbering::default().node(sample());
  let object = node.value.as_object().expect("object");
  assert_eq!(object.props.len(), 5);
  assert!(matches!(object.props[2], Prop::Spread));

  let shorthand = object.props[3].as_key_value().expect("shorthand");
  assert!(shorthand.shorthand);
  assert_eq!(shorthand.key, Key::Ident("width".into()));
  assert_eq!(shorthand.value.value.as_ident(), Some("width"));

  let margin = object.props[1]
    .as_key_value()
    .expect("margin")
    .value
    .value
    .as_array()
    .expect("array");
  assert_eq!(margin.len(), 4);
  assert!(margin[1].is_none());
  assert_eq!(
    margin[2]
      .as_ref()
      .map(|element| &element.node.unparenthesized().value),
    Some(&Value::String("x".into()))
  );
  assert!(matches!(margin[3], Some(Element { spread: true, .. })));

  let hover = object.props[4]
    .as_key_value()
    .expect("hover")
    .value
    .value
    .as_object()
    .expect("object");
  let kinds: Vec<_> = hover
    .key_values()
    .map(|kv| kv.value.value.node_kind())
    .collect();
  assert_eq!(
    kinds,
    ["BinaryExpression", "TemplateLiteral", "CallExpression"]
  );
  match &hover.props[1].as_key_value().unwrap().value.value {
    Value::Opaque(opaque) => match &opaque.kind {
      OpaqueKind::Template(template) => {
        assert_eq!(template.simple, Some(TemplateText::Text("t".into())))
      },
      other => panic!("expected a template, got {other:?}"),
    },
    other => panic!("expected an opaque value, got {other:?}"),
  }
}

#[test]
fn literals_keep_their_kind() {
  assert_eq!(literal(expr("1.5")), Some(Value::Number(1.5)));
  assert_eq!(literal(expr("'a'")), Some(Value::String("a".into())));
  assert_eq!(literal(expr("true")), Some(Value::Bool(true)));
  assert_eq!(
    literal(expr("'\\uD800'")),
    Some(Value::IllFormedString(vec![0xd800].into()))
  );
}

#[test]
fn compiler_made_values_rebuild_as_the_expressions_they_stand_for() {
  let node = Numbering::default().node(expr(r#"{ "a": "x", "b": [1, ,] }"#));

  let rebuilt = Numbering::default().node(&node_to_expr(builder(), &node));
  assert_eq!(rebuilt, node);
}

#[test]
fn numbering_refuses_to_wrap_its_index() {
  let root = expr("1");
  let mut numbering = Numbering::starting_at(std::num::NonZeroU64::MIN, u32::MAX);
  for _ in 0..2 {
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| numbering.node(root)));
    assert!(refused.is_err());
  }
}
