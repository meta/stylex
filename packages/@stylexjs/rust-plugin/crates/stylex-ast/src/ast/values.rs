//! The SWC side of the value boundary: evaluated SWC expressions become
//! [`stylex_values`] nodes once, and an [`Origin`] is mapped back to the
//! expression it was made from when the front end must answer for it.
//!
//! Origins number the nodes of one conversion in preorder: a node, then its
//! array elements or property values in order, then the inner value of a
//! parenthesized expression. [`find`] walks an expression in that same order.

use std::{borrow::Cow, num::NonZeroU64};

use stylex_macros::stylex_panic;

use stylex_utils::swc::get_expr_node_kind;
use stylex_values::{
  ComputedKey, Element, Key, KeyValue, Node, Object, Opaque, OpaqueKind, Origin, Prop, Template,
  TemplateText, Value,
};
use swc_core::{
  common::DUMMY_SP,
  ecma::ast::{
    ArrayLit, BigInt, BinaryOp, Bool, ComputedPropName, Expr, ExprOrSpread, Ident, IdentName,
    JSXText, KeyValueProp, Lit, Null, ObjectLit, ParenExpr, Prop as SwcProp, PropName,
    PropOrSpread, Regex, SpreadElement, Str, Tpl, TplElement,
  },
};

use crate::ast::convertors::{create_number_expr, create_string_expr};

/// Numbers the nodes of one or more conversions from one source.
pub struct Numbering {
  source: NonZeroU64,
  next: u32,
}

impl Default for Numbering {
  /// Numbering from source 1, for values nothing will ask about.
  fn default() -> Self {
    Self::new(NonZeroU64::MIN)
  }
}

impl Numbering {
  pub fn new(source: NonZeroU64) -> Self {
    Self::starting_at(source, 0)
  }

  pub fn starting_at(source: NonZeroU64, next: u32) -> Self {
    Self { source, next }
  }

  pub fn source(&self) -> NonZeroU64 {
    self.source
  }

  pub fn next_index(&self) -> u32 {
    self.next
  }

  fn origin(&mut self) -> Origin {
    let origin = Origin::new(self.source, self.next);
    let Some(next) = self.next.checked_add(1) else {
      stylex_panic!("A value has more nodes than the compiler can number.");
    };
    self.next = next;
    origin
  }

  /// The node an evaluated expression stands for.
  pub fn node(&mut self, expr: &Expr) -> Node {
    let origin = self.origin();

    let value = match expr {
      Expr::Lit(lit) => literal(lit),
      Expr::Array(array) => Value::Array(
        array
          .elems
          .iter()
          .map(|element| {
            element.as_ref().map(|element| Element {
              spread: element.spread.is_some(),
              node: self.node(&element.expr),
            })
          })
          .collect(),
      ),
      Expr::Object(object) => Value::Object(self.object(object)),
      Expr::Ident(ident) => opaque(OpaqueKind::Ident(ident.sym.to_string())),
      Expr::Tpl(tpl) => opaque(OpaqueKind::Template(template(tpl))),
      Expr::Bin(bin) => opaque(OpaqueKind::Binary {
        logical: matches!(
          bin.op,
          BinaryOp::LogicalOr | BinaryOp::LogicalAnd | BinaryOp::NullishCoalescing
        ),
      }),
      Expr::Call(_) => opaque(OpaqueKind::Call),
      Expr::Paren(paren) => opaque(OpaqueKind::Paren(Box::new(self.node(&paren.expr)))),
      other => opaque(OpaqueKind::Other(get_expr_node_kind(other))),
    };

    Node::new(value, origin)
  }

  /// The properties of an evaluated object, in order.
  pub fn object(&mut self, object: &ObjectLit) -> Object {
    Object::new(
      object
        .props
        .iter()
        .map(|prop| match prop {
          PropOrSpread::Spread(_) => Prop::Spread,
          PropOrSpread::Prop(prop) => match prop.as_ref() {
            SwcProp::KeyValue(key_value) => Prop::KeyValue(self.key_value(key_value)),
            SwcProp::Shorthand(ident) => {
              let name = ident.sym.to_string();
              Prop::KeyValue(KeyValue {
                key: Key::Ident(name.clone()),
                value: Node::new(opaque(OpaqueKind::Ident(name)), self.origin()),
                shorthand: true,
              })
            },
            _ => Prop::Other,
          },
        })
        .collect(),
    )
  }

  /// One `key: value` property.
  pub fn key_value(&mut self, key_value: &KeyValueProp) -> KeyValue {
    KeyValue::new(key(&key_value.key), self.node(&key_value.value))
  }
}

fn opaque(kind: OpaqueKind) -> Value {
  Value::Opaque(Opaque::new(kind))
}

/// A literal as a value.
pub fn literal(lit: &Lit) -> Value {
  match lit {
    Lit::Str(text) => match text.value.as_str() {
      Some(text) => Value::String(text.to_owned()),
      None => Value::IllFormedString(text.value.to_ill_formed_utf16().collect()),
    },
    Lit::Num(number) => Value::Number(number.value),
    Lit::Bool(boolean) => Value::Bool(boolean.value),
    Lit::Null(_) => Value::Null,
    Lit::BigInt(big_int) => Value::BigInt(big_int.value.to_string()),
    Lit::Regex(regex) => Value::Regex {
      pattern: regex.exp.to_string(),
      flags: regex.flags.to_string(),
    },
    Lit::JSXText(text) => Value::JsxText(text.value.to_atom_lossy().to_string()),
  }
}

/// A template literal, as far as a reader without the front end sees it.
pub fn template(tpl: &Tpl) -> Template {
  let simple =
    (tpl.exprs.is_empty() && tpl.quasis.len() == 1).then(|| match tpl.quasis[0].cooked.as_ref() {
      Some(cooked) => match cooked.as_str() {
        Some(text) => TemplateText::Text(text.to_owned()),
        None => TemplateText::IllFormed,
      },
      None => TemplateText::Missing,
    });

  Template { simple }
}

/// A property key as written.
pub fn key(key: &PropName) -> Key {
  match key {
    PropName::Ident(ident) => Key::Ident(ident.sym.to_string()),
    PropName::Str(text) => match text.value.as_str() {
      Some(text) => Key::Str(text.to_owned()),
      None => Key::IllFormedStr(text.value.to_ill_formed_utf16().collect()),
    },
    PropName::Num(number) => Key::Num(number.value),
    PropName::BigInt(big_int) => Key::BigInt(big_int.value.to_string()),
    PropName::Computed(computed) => Key::Computed(computed_key(&computed.expr)),
  }
}

fn computed_key(expr: &Expr) -> ComputedKey {
  match expr {
    Expr::Lit(lit) => ComputedKey::Literal(literal(lit)),
    Expr::Tpl(tpl) => ComputedKey::Template(template(tpl)),
    Expr::Paren(paren) => ComputedKey::Paren(Box::new(computed_key(&paren.expr))),
    other => ComputedKey::Other(get_expr_node_kind(other)),
  }
}

/// Walks expressions in the order [`Numbering`] numbers them, to the node
/// with one index.
pub struct Finder {
  next: u32,
  target: u32,
}

impl Finder {
  pub fn new(start: u32, target: u32) -> Self {
    Self {
      next: start,
      target,
    }
  }

  /// The expression numbered `target` within `expr`, if `expr` holds it.
  pub fn expr<'e>(&mut self, expr: &'e Expr) -> Option<Cow<'e, Expr>> {
    if self.next == self.target {
      return Some(Cow::Borrowed(expr));
    }
    self.next = self.next.saturating_add(1);

    match expr {
      Expr::Array(array) => array
        .elems
        .iter()
        .flatten()
        .find_map(|element| self.expr(&element.expr)),
      Expr::Object(object) => self.object(object),
      Expr::Paren(paren) => self.expr(&paren.expr),
      _ => None,
    }
  }

  fn object<'e>(&mut self, object: &'e ObjectLit) -> Option<Cow<'e, Expr>> {
    object.props.iter().find_map(|prop| match prop {
      PropOrSpread::Spread(_) => None,
      PropOrSpread::Prop(prop) => match prop.as_ref() {
        SwcProp::KeyValue(key_value) => self.expr(&key_value.value),
        SwcProp::Shorthand(ident) => {
          if self.next == self.target {
            return Some(Cow::Owned(Expr::Ident(ident.clone())));
          }
          self.next = self.next.saturating_add(1);
          None
        },
        _ => None,
      },
    })
  }

  /// The expression numbered `target` within a list of properties.
  pub fn key_values<'e>(&mut self, key_values: &'e [KeyValueProp]) -> Option<Cow<'e, Expr>> {
    key_values
      .iter()
      .find_map(|key_value| self.expr(&key_value.value))
  }
}

/// An expression with the value of a node the compiler made, with no source
/// spans, as the compiler built such values before the value model existed.
/// A value the compiler makes is plain data; an opaque value has no source to
/// rebuild from and becomes the `undefined` identifier.
pub fn node_to_expr(node: &Node) -> Expr {
  value_to_expr(&node.value)
}

fn value_to_expr(value: &Value) -> Expr {
  match value {
    Value::Null => Expr::Lit(Lit::Null(Null { span: DUMMY_SP })),
    Value::Undefined => undefined_expr(),
    Value::Bool(value) => Expr::Lit(Lit::Bool(Bool {
      span: DUMMY_SP,
      value: *value,
    })),
    Value::Number(value) => create_number_expr(*value),
    Value::String(text) => create_string_expr(text),
    Value::IllFormedString(units) => create_string_expr(&String::from_utf16_lossy(units)),
    Value::BigInt(text) => Expr::Lit(Lit::BigInt(BigInt {
      span: DUMMY_SP,
      value: Box::new(text.parse().unwrap_or_default()),
      raw: None,
    })),
    Value::Regex { pattern, flags } => Expr::Lit(Lit::Regex(Regex {
      span: DUMMY_SP,
      exp: pattern.as_str().into(),
      flags: flags.as_str().into(),
    })),
    Value::JsxText(text) => Expr::Lit(Lit::JSXText(JSXText {
      span: DUMMY_SP,
      value: text.as_str().into(),
      raw: text.as_str().into(),
    })),
    Value::Array(items) => Expr::Array(ArrayLit {
      span: DUMMY_SP,
      elems: items
        .iter()
        .map(|item| {
          item.as_ref().map(|element| ExprOrSpread {
            spread: element.spread.then_some(DUMMY_SP),
            expr: Box::new(node_to_expr(&element.node)),
          })
        })
        .collect(),
    }),
    Value::Object(object) => Expr::Object(ObjectLit {
      span: DUMMY_SP,
      props: object
        .props
        .iter()
        .map(|prop| match prop {
          Prop::KeyValue(key_value) if key_value.shorthand => {
            let name = crate::ast::values::shorthand_name(key_value);
            PropOrSpread::Prop(Box::new(SwcProp::Shorthand(Ident::from(name))))
          },
          Prop::KeyValue(key_value) => {
            PropOrSpread::Prop(Box::new(SwcProp::KeyValue(KeyValueProp {
              key: key_to_prop_name(&key_value.key),
              value: Box::new(node_to_expr(&key_value.value)),
            })))
          },
          Prop::Spread | Prop::Other => PropOrSpread::Spread(SpreadElement {
            dot3_token: DUMMY_SP,
            expr: Box::new(undefined_expr()),
          }),
        })
        .collect(),
    }),
    Value::Opaque(opaque) => match &opaque.kind {
      OpaqueKind::Ident(name) => Expr::Ident(Ident::from(name.as_str())),
      OpaqueKind::Paren(inner) => Expr::Paren(ParenExpr {
        span: DUMMY_SP,
        expr: Box::new(node_to_expr(inner)),
      }),
      OpaqueKind::Template(template) => template_to_expr(template),
      OpaqueKind::Binary { .. } | OpaqueKind::Call | OpaqueKind::Other(_) => undefined_expr(),
    },
  }
}

fn shorthand_name(key_value: &KeyValue) -> &str {
  match &key_value.key {
    Key::Ident(name) | Key::Str(name) => name,
    _ => "undefined",
  }
}

fn undefined_expr() -> Expr {
  Expr::Ident(Ident::from("undefined"))
}

fn template_to_expr(template: &Template) -> Expr {
  match &template.simple {
    Some(TemplateText::Text(text)) => Expr::Tpl(Tpl {
      span: DUMMY_SP,
      exprs: vec![],
      quasis: vec![TplElement {
        span: DUMMY_SP,
        tail: true,
        cooked: Some(text.as_str().into()),
        raw: text.as_str().into(),
      }],
    }),
    _ => undefined_expr(),
  }
}

fn key_to_prop_name(key: &Key) -> PropName {
  match key {
    Key::Ident(name) => PropName::Ident(IdentName::from(name.as_str())),
    Key::Str(text) => PropName::Str(Str::from(text.as_str())),
    Key::IllFormedStr(units) => PropName::Str(Str::from(String::from_utf16_lossy(units).as_str())),
    Key::Num(value) => PropName::Num(value.to_owned().into()),
    Key::BigInt(text) => PropName::BigInt(BigInt {
      span: DUMMY_SP,
      value: Box::new(text.parse().unwrap_or_default()),
      raw: None,
    }),
    Key::Computed(computed) => PropName::Computed(ComputedPropName {
      span: DUMMY_SP,
      expr: Box::new(computed_key_to_expr(computed)),
    }),
  }
}

fn computed_key_to_expr(computed: &ComputedKey) -> Expr {
  match computed {
    ComputedKey::Literal(value) => value_to_expr(value),
    ComputedKey::Template(template) => template_to_expr(template),
    ComputedKey::Paren(inner) => Expr::Paren(ParenExpr {
      span: DUMMY_SP,
      expr: Box::new(computed_key_to_expr(inner)),
    }),
    ComputedKey::Other(_) => undefined_expr(),
  }
}

#[cfg(test)]
#[path = "tests/values_tests.rs"]
mod tests;
