//! The oxc side of the value boundary: evaluated oxc expressions become
//! [`stylex_values`] nodes once, and an [`Origin`] is mapped back to the
//! expression it was made from when the front end must answer for it.
//!
//! Origins number the nodes of one conversion in preorder: a node, then its
//! array elements or property values in order, then the inner value of a
//! parenthesized expression. [`Finder`] walks an expression in that same order.

use std::num::NonZeroU64;

use stylex_macros::stylex_panic;

use stylex_oxc_ast::{
  AstBuilder, DUMMY_SP,
  allocator::Vec as ArenaVec,
  ast::{
    ArrayExpressionElement, Expression as Expr, ObjectExpression as ObjectLit,
    ObjectProperty as KeyValueProp, ObjectPropertyKind as PropOrSpread, PropertyKey as PropName,
    PropertyKind, RegExp, RegExpFlags, RegExpPattern, TemplateLiteral as Tpl,
  },
  str::Str,
};
use stylex_utils::node_kind::get_expr_node_kind;
use stylex_values::{
  ComputedKey, Element, Key, KeyValue, Node, Object, Opaque, OpaqueKind, Origin, Prop, Template,
  TemplateText, Value,
};

use crate::ast::{
  convertors::{
    create_big_int_expr, create_bool_expr, create_ident_expr, create_null_expr, create_number_expr,
    create_string_expr, template_element,
  },
  views::{Prop as AstProp, prop_of},
};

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

  /// The origin of the next node numbered.
  pub fn next_origin(&mut self) -> Origin {
    self.origin()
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
  pub fn node(&mut self, expr: &Expr<'_>) -> Node {
    let origin = self.origin();

    let value = match expr {
      Expr::StringLiteral(_)
      | Expr::NumericLiteral(_)
      | Expr::BooleanLiteral(_)
      | Expr::NullLiteral(_)
      | Expr::BigIntLiteral(_)
      | Expr::RegExpLiteral(_) => literal(expr).unwrap_or(Value::Undefined),
      Expr::ArrayExpression(array) => Value::Array(
        array
          .elements
          .iter()
          .map(|element| match element {
            ArrayExpressionElement::Elision(_) => None,
            ArrayExpressionElement::SpreadElement(spread) => Some(Element {
              spread: true,
              node: self.node(&spread.argument),
            }),
            other => other.as_expression().map(|expr| Element {
              spread: false,
              node: self.node(expr),
            }),
          })
          .collect(),
      ),
      Expr::ObjectExpression(object) => Value::Object(self.object(object)),
      Expr::Identifier(ident) => opaque(OpaqueKind::Ident(ident.name.to_string())),
      Expr::TemplateLiteral(tpl) => opaque(OpaqueKind::Template(template(tpl))),
      // SWC held `a || b` (oxc's logical expression) as a binary expression.
      Expr::BinaryExpression(_) => opaque(OpaqueKind::Binary { logical: false }),
      Expr::LogicalExpression(_) => opaque(OpaqueKind::Binary { logical: true }),
      Expr::CallExpression(_) => opaque(OpaqueKind::Call),
      Expr::ParenthesizedExpression(paren) => {
        opaque(OpaqueKind::Paren(Box::new(self.node(&paren.expression))))
      },
      other => opaque(OpaqueKind::Other(get_expr_node_kind(other))),
    };

    Node::new(value, origin)
  }

  /// The properties of an evaluated object, in order.
  pub fn object(&mut self, object: &ObjectLit<'_>) -> Object {
    Object::new(
      object
        .properties
        .iter()
        .map(|prop| match prop {
          PropOrSpread::SpreadProperty(_) => Prop::Spread,
          PropOrSpread::ObjectProperty(prop) => match prop_of(prop) {
            AstProp::KeyValue(key_value) => Prop::KeyValue(self.key_value(key_value)),
            AstProp::Shorthand(_) => {
              let name = match &prop.key {
                PropName::StaticIdentifier(ident) => ident.name.to_string(),
                _ => String::new(),
              };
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
  pub fn key_value(&mut self, key_value: &KeyValueProp<'_>) -> KeyValue {
    KeyValue::new(key(key_value), self.node(&key_value.value))
  }
}

fn opaque(kind: OpaqueKind) -> Value {
  Value::Opaque(Opaque::new(kind))
}

/// A literal as a value (SWC's `Lit`; oxc holds no JSX text as an expression).
pub fn literal(lit: &Expr<'_>) -> Option<Value> {
  Some(match lit {
    Expr::StringLiteral(text) => match text.value.as_str() {
      Some(text) => Value::String(text.to_owned()),
      None => Value::IllFormedString(text.value.encode_utf16().collect()),
    },
    Expr::NumericLiteral(number) => Value::Number(number.value),
    Expr::BooleanLiteral(boolean) => Value::Bool(boolean.value),
    Expr::NullLiteral(_) => Value::Null,
    Expr::BigIntLiteral(big_int) => Value::BigInt(crate::ast::convertors::big_int_digits(
      big_int.value.as_str(),
    )),
    Expr::RegExpLiteral(regex) => Value::Regex {
      pattern: regex.regex.pattern.text.to_string(),
      flags: regex.regex.flags.to_string(),
    },
    _ => return None,
  })
}

/// A template literal, as far as a reader without the front end sees it.
pub fn template(tpl: &Tpl<'_>) -> Template {
  let simple = (tpl.expressions.is_empty() && tpl.quasis.len() == 1).then(|| {
    match tpl.quasis[0].value.cooked.as_ref() {
      Some(cooked) => match cooked.as_str() {
        Some(text) => TemplateText::Text(text.to_owned()),
        None => TemplateText::IllFormed,
      },
      None => TemplateText::Missing,
    }
  });

  Template { simple }
}

/// A property key as written.
pub fn key(property: &KeyValueProp<'_>) -> Key {
  if property.computed {
    return Key::Computed(match property.key.as_expression() {
      Some(expr) => computed_key(expr),
      None => ComputedKey::Other("PrivateName"),
    });
  }
  match &property.key {
    PropName::StaticIdentifier(ident) => Key::Ident(ident.name.to_string()),
    PropName::StringLiteral(text) => match text.value.as_str() {
      Some(text) => Key::Str(text.to_owned()),
      None => Key::IllFormedStr(text.value.encode_utf16().collect()),
    },
    PropName::NumericLiteral(number) => Key::Num(number.value),
    PropName::BigIntLiteral(big_int) => Key::BigInt(crate::ast::convertors::big_int_digits(
      big_int.value.as_str(),
    )),
    other => Key::Computed(match other.as_expression() {
      Some(expr) => computed_key(expr),
      None => ComputedKey::Other("PrivateName"),
    }),
  }
}

fn computed_key(expr: &Expr<'_>) -> ComputedKey {
  match expr {
    Expr::TemplateLiteral(tpl) => ComputedKey::Template(template(tpl)),
    Expr::ParenthesizedExpression(paren) => {
      ComputedKey::Paren(Box::new(computed_key(&paren.expression)))
    },
    other => match literal(other) {
      Some(value) => ComputedKey::Literal(value),
      None => ComputedKey::Other(get_expr_node_kind(other)),
    },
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
  pub fn expr<'e, 'a>(&mut self, expr: &'e Expr<'a>) -> Option<&'e Expr<'a>> {
    if self.next == self.target {
      return Some(expr);
    }
    self.next = self.next.saturating_add(1);

    match expr {
      Expr::ArrayExpression(array) => array.elements.iter().find_map(|element| match element {
        ArrayExpressionElement::Elision(_) => None,
        ArrayExpressionElement::SpreadElement(spread) => self.expr(&spread.argument),
        other => other.as_expression().and_then(|expr| self.expr(expr)),
      }),
      Expr::ObjectExpression(object) => self.object(object),
      Expr::ParenthesizedExpression(paren) => self.expr(&paren.expression),
      _ => None,
    }
  }

  fn object<'e, 'a>(&mut self, object: &'e ObjectLit<'a>) -> Option<&'e Expr<'a>> {
    object.properties.iter().find_map(|prop| match prop {
      PropOrSpread::SpreadProperty(_) => None,
      PropOrSpread::ObjectProperty(prop) => match prop_of(prop) {
        AstProp::KeyValue(key_value) => self.expr(&key_value.value),
        // oxc holds the shorthand's value as its identifier reference.
        AstProp::Shorthand(_) => {
          if self.next == self.target {
            return Some(&prop.value);
          }
          self.next = self.next.saturating_add(1);
          None
        },
        _ => None,
      },
    })
  }

  /// The expression numbered `target` within a list of properties.
  pub fn key_values<'e, 'a>(
    &mut self,
    key_values: &[&'e KeyValueProp<'a>],
  ) -> Option<&'e Expr<'a>> {
    key_values
      .iter()
      .find_map(|key_value| self.expr(&key_value.value))
  }
}

/// An expression with the value of a node the compiler made, with no source
/// spans, as the compiler built such values before the value model existed.
/// A value the compiler makes is plain data; an opaque value has no source to
/// rebuild from and becomes the `undefined` identifier.
pub fn node_to_expr<'a>(b: &AstBuilder<'a>, node: &Node) -> Expr<'a> {
  value_to_expr(b, &node.value)
}

fn value_to_expr<'a>(b: &AstBuilder<'a>, value: &Value) -> Expr<'a> {
  match value {
    Value::Null => create_null_expr(b),
    Value::Undefined => undefined_expr(b),
    Value::Bool(value) => create_bool_expr(b, *value),
    Value::Number(value) => create_number_expr(b, *value),
    Value::String(text) => create_string_expr(b, text),
    Value::IllFormedString(units) => create_string_expr(b, &String::from_utf16_lossy(units)),
    Value::BigInt(text) => create_big_int_expr(b, text),
    Value::Regex { pattern, flags } => {
      let flags = flags
        .chars()
        .filter_map(|flag| RegExpFlags::try_from(flag).ok())
        .fold(RegExpFlags::empty(), |all, flag| all | flag);
      Expr::new_reg_exp_literal(
        DUMMY_SP,
        RegExp {
          pattern: RegExpPattern {
            text: Str::from_str_in(pattern, b),
            pattern: None,
          },
          flags,
        },
        None,
        b,
      )
    },
    // oxc has no JSX text expression; its text is the nearest value.
    Value::JsxText(text) => create_string_expr(b, text),
    Value::Array(items) => Expr::new_array_expression(
      DUMMY_SP,
      ArenaVec::from_iter_in(
        items.iter().map(|item| match item {
          None => ArrayExpressionElement::new_elision(DUMMY_SP, b),
          Some(element) if element.spread => {
            ArrayExpressionElement::new_spread_element(DUMMY_SP, node_to_expr(b, &element.node), b)
          },
          Some(element) => ArrayExpressionElement::from(node_to_expr(b, &element.node)),
        }),
        b,
      ),
      b,
    ),
    Value::Object(object) => Expr::new_object_expression(
      DUMMY_SP,
      ArenaVec::from_iter_in(
        object.props.iter().map(|prop| match prop {
          Prop::KeyValue(key_value) if key_value.shorthand => {
            let name = shorthand_name(key_value);
            PropOrSpread::new_object_property(
              DUMMY_SP,
              PropertyKind::Init,
              PropName::new_static_identifier(DUMMY_SP, Str::from_str_in(name, b), b),
              create_ident_expr(b, name),
              false,
              true,
              false,
              b,
            )
          },
          Prop::KeyValue(key_value) => {
            let (key, computed) = key_to_prop_name(b, &key_value.key);
            PropOrSpread::new_object_property(
              DUMMY_SP,
              PropertyKind::Init,
              key,
              node_to_expr(b, &key_value.value),
              false,
              false,
              computed,
              b,
            )
          },
          Prop::Spread | Prop::Other => {
            PropOrSpread::new_spread_property(DUMMY_SP, undefined_expr(b), b)
          },
        }),
        b,
      ),
      b,
    ),
    Value::Opaque(opaque) => match &opaque.kind {
      OpaqueKind::Ident(name) => create_ident_expr(b, name),
      OpaqueKind::Paren(inner) => {
        Expr::new_parenthesized_expression(DUMMY_SP, node_to_expr(b, inner), b)
      },
      OpaqueKind::Template(template) => template_to_expr(b, template),
      OpaqueKind::Binary { .. } | OpaqueKind::Call | OpaqueKind::Other(_) => undefined_expr(b),
    },
  }
}

fn shorthand_name(key_value: &KeyValue) -> &str {
  match &key_value.key {
    Key::Ident(name) | Key::Str(name) => name,
    _ => "undefined",
  }
}

fn undefined_expr<'a>(b: &AstBuilder<'a>) -> Expr<'a> {
  create_ident_expr(b, "undefined")
}

fn template_to_expr<'a>(b: &AstBuilder<'a>, template: &Template) -> Expr<'a> {
  match &template.simple {
    Some(TemplateText::Text(text)) => Expr::new_template_literal(
      DUMMY_SP,
      ArenaVec::from_iter_in([template_element(b, text, true)], b),
      ArenaVec::new_in(b),
      b,
    ),
    _ => undefined_expr(b),
  }
}

/// A key as a property key, and whether it is computed.
fn key_to_prop_name<'a>(b: &AstBuilder<'a>, key: &Key) -> (PropName<'a>, bool) {
  match key {
    Key::Ident(name) => (
      PropName::new_static_identifier(DUMMY_SP, Str::from_str_in(name, b), b),
      false,
    ),
    Key::Str(text) => (PropName::from(create_string_expr(b, text)), false),
    Key::IllFormedStr(units) => (
      PropName::from(create_string_expr(b, &String::from_utf16_lossy(units))),
      false,
    ),
    Key::Num(value) => (PropName::from(create_number_expr(b, *value)), false),
    Key::BigInt(text) => (PropName::from(create_big_int_expr(b, text)), false),
    Key::Computed(computed) => (PropName::from(computed_key_to_expr(b, computed)), true),
  }
}

fn computed_key_to_expr<'a>(b: &AstBuilder<'a>, computed: &ComputedKey) -> Expr<'a> {
  match computed {
    ComputedKey::Literal(value) => value_to_expr(b, value),
    ComputedKey::Template(template) => template_to_expr(b, template),
    ComputedKey::Paren(inner) => {
      Expr::new_parenthesized_expression(DUMMY_SP, computed_key_to_expr(b, inner), b)
    },
    ComputedKey::Other(_) => undefined_expr(b),
  }
}

#[cfg(test)]
#[path = "tests/values_tests.rs"]
mod tests;
