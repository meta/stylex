use stylex_values::{Element, Key, Node, OpaqueKind, Prop, TemplateText, Value};
use swc_core::{
  common::DUMMY_SP,
  ecma::ast::{
    ArrayLit, BinExpr, BinaryOp, CallExpr, Callee, Expr, ExprOrSpread, Ident, KeyValueProp, Lit,
    ObjectLit, ParenExpr, Prop as SwcProp, PropName, PropOrSpread, SpreadElement, Str, Tpl,
    TplElement,
  },
};

use super::*;
use crate::ast::convertors::{create_number_expr, create_string_expr};

fn key_value(key: &str, value: Expr) -> PropOrSpread {
  PropOrSpread::Prop(Box::new(SwcProp::KeyValue(KeyValueProp {
    key: PropName::Str(Str::from(key)),
    value: Box::new(value),
  })))
}

fn element(expr: Expr) -> Option<ExprOrSpread> {
  Some(ExprOrSpread {
    spread: None,
    expr: Box::new(expr),
  })
}

fn paren(expr: Expr) -> Expr {
  Expr::Paren(ParenExpr {
    span: DUMMY_SP,
    expr: Box::new(expr),
  })
}

/// An evaluated value with every shape the converter numbers.
fn sample() -> Expr {
  Expr::Object(ObjectLit {
    span: DUMMY_SP,
    props: vec![
      key_value("color", create_string_expr("red")),
      key_value(
        "margin",
        Expr::Array(ArrayLit {
          span: DUMMY_SP,
          elems: vec![
            element(create_number_expr(1.0)),
            None,
            element(paren(paren(create_string_expr("x")))),
            Some(ExprOrSpread {
              spread: Some(DUMMY_SP),
              expr: Box::new(Expr::Ident(Ident::from("rest"))),
            }),
          ],
        }),
      ),
      PropOrSpread::Spread(SpreadElement {
        dot3_token: DUMMY_SP,
        expr: Box::new(create_number_expr(9.0)),
      }),
      PropOrSpread::Prop(Box::new(SwcProp::Shorthand(Ident::from("width")))),
      key_value(
        ":hover",
        Expr::Object(ObjectLit {
          span: DUMMY_SP,
          props: vec![
            key_value(
              "default",
              Expr::Bin(BinExpr {
                span: DUMMY_SP,
                op: BinaryOp::Add,
                left: Box::new(create_number_expr(1.0)),
                right: Box::new(create_number_expr(2.0)),
              }),
            ),
            key_value(
              "tpl",
              Expr::Tpl(Tpl {
                span: DUMMY_SP,
                exprs: vec![],
                quasis: vec![TplElement {
                  span: DUMMY_SP,
                  tail: true,
                  cooked: Some("t".into()),
                  raw: "t".into(),
                }],
              }),
            ),
            key_value(
              "call",
              Expr::Call(CallExpr {
                callee: Callee::Expr(Box::new(Expr::Ident(Ident::from("f")))),
                ..Default::default()
              }),
            ),
          ],
        }),
      ),
    ],
  })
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
  let node = Numbering::starting_at(std::num::NonZeroU64::MIN, 5).node(&root);

  let mut nodes = Vec::new();
  nodes_of(&node, &mut nodes);
  assert_eq!(nodes.len(), 13);

  for node in nodes {
    let index = node.origin.index().expect("a converted node has an origin");
    let found = Finder::new(5, index)
      .expr(&root)
      .unwrap_or_else(|| panic!("origin {index} not found"));
    // A subtree is numbered contiguously, so converting the found expression
    // from the same index rebuilds the node exactly, origins included.
    assert_eq!(
      &Numbering::starting_at(std::num::NonZeroU64::MIN, index).node(&found),
      node
    );
  }

  assert!(Finder::new(5, 100).expr(&root).is_none());
  assert!(Finder::new(5, 4).expr(&root).is_none());
}

#[test]
fn shapes_convert_to_their_values() {
  let node = Numbering::default().node(&sample());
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
  assert_eq!(literal(&Lit::Num(1.5.into())), Value::Number(1.5));
  assert_eq!(literal(&Lit::Str("a".into())), Value::String("a".into()));
  assert_eq!(literal(&Lit::Bool(true.into())), Value::Bool(true));
  let lone = Str {
    span: DUMMY_SP,
    value: unsafe { swc_core::atoms::Wtf8Atom::from_bytes_unchecked(&[0xed, 0xa0, 0x80]) },
    raw: None,
  };
  assert_eq!(
    literal(&Lit::Str(lone)),
    Value::IllFormedString(vec![0xd800].into())
  );
}

#[test]
fn compiler_made_values_rebuild_as_the_expressions_they_stand_for() {
  let node = Numbering::default().node(&Expr::Object(ObjectLit {
    span: DUMMY_SP,
    props: vec![
      key_value("a", create_string_expr("x")),
      key_value(
        "b",
        Expr::Array(ArrayLit {
          span: DUMMY_SP,
          elems: vec![element(create_number_expr(1.0)), None],
        }),
      ),
    ],
  }));

  let rebuilt = Numbering::default().node(&node_to_expr(&node));
  assert_eq!(rebuilt, node);
}

#[test]
fn numbering_refuses_to_wrap_its_index() {
  let root = create_number_expr(1.0);
  let mut numbering = Numbering::starting_at(std::num::NonZeroU64::MIN, u32::MAX);
  for _ in 0..2 {
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| numbering.node(&root)));
    assert!(refused.is_err());
  }
}
