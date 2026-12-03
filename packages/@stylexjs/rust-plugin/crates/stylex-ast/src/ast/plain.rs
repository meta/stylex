//! Plain style data: an object literal whose keys are static names and whose
//! values are literals or more such objects.
//!
//! The evaluator folds such an object into a rebuilt object literal: every key
//! written as an identifier name, duplicates keeping the last value at the first
//! position, array-index names first. [`PlainObject`] is that result read
//! straight from the source, without folding or rebuilding anything:
//! [`PlainObject::rebuild`] gives the object the evaluator would have built, and
//! [`Numbering::plain_key_values`] gives the nodes the value boundary would have
//! read from it.

use std::borrow::Cow;

use rustc_hash::{FxHashMap, FxHashSet};
use stylex_oxc_ast::{
  AstBuilder,
  allocator::GetAllocator,
  ast::{Expression as Expr, ObjectExpression as ObjectLit, ObjectPropertyKind as PropOrSpread},
  clone_keep,
};
use stylex_utils::number::to_js_string;
use stylex_values::{Key, KeyValue, Node, Object, Prop as ValueProp, Value};

use super::{
  factories::{create_ident_key_value_prop, create_object_expression},
  objects::array_index_of,
  values::Numbering,
  views::{Prop, PropName, prop_name, prop_of},
};

/// A value of plain style data.
#[derive(Debug)]
pub enum PlainValue<'b, 'a> {
  /// A string, number, boolean or `null` literal.
  Literal(&'b Expr<'a>),
  Object(PlainObject<'b, 'a>),
}

/// One property of a plain object: its name and value.
#[derive(Debug)]
pub struct PlainProp<'b, 'a> {
  pub key: Cow<'b, str>,
  pub value: PlainValue<'b, 'a>,
}

/// The properties of a plain object in the order the evaluator leaves them.
#[derive(Debug, Default)]
pub struct PlainObject<'b, 'a> {
  pub props: Vec<PlainProp<'b, 'a>>,
}

/// What a plain object holds, beyond its properties.
#[derive(Debug, Default, Clone, Copy)]
pub struct PlainShape {
  /// Literal leaves, at every level.
  pub literals: usize,
  /// Object levels below the root (0 for a flat object).
  pub depth: usize,
}

/// Objects nested deeper than this are left to the evaluator.
const MAX_DEPTH: usize = 64;

/// Repeated keys are looked for by scanning up to this many properties.
const SCAN_LIMIT: usize = 8;

/// Whether two properties share a name.
fn has_repeats(props: &[PlainProp<'_, '_>]) -> bool {
  if props.len() <= SCAN_LIMIT {
    return props
      .iter()
      .enumerate()
      .any(|(at, prop)| props[..at].iter().any(|earlier| earlier.key == prop.key));
  }
  let mut seen: FxHashSet<&str> = FxHashSet::default();
  seen.reserve(props.len());
  !props.iter().all(|prop| seen.insert(prop.key.as_ref()))
}

impl<'b, 'a> PlainObject<'b, 'a> {
  /// `expr` read as plain data, or `None` if any part of it is not (a
  /// parenthesized node included). Reads only; never refuses.
  pub fn read(expr: &'b Expr<'a>, shape: &mut PlainShape) -> Option<Self> {
    match expr {
      Expr::ObjectExpression(object) => Self::read_object(object, 0, shape),
      _ => None,
    }
  }

  /// [`PlainObject::read`] for an object literal.
  pub fn read_literal(object: &'b ObjectLit<'a>, shape: &mut PlainShape) -> Option<Self> {
    Self::read_object(object, 0, shape)
  }

  fn read_object(object: &'b ObjectLit<'a>, level: usize, shape: &mut PlainShape) -> Option<Self> {
    if level > MAX_DEPTH {
      return None;
    }
    shape.depth = shape.depth.max(level);

    let mut props: Vec<PlainProp<'b, 'a>> = Vec::with_capacity(object.properties.len());

    for prop in &object.properties {
      let PropOrSpread::ObjectProperty(prop) = prop else {
        return None;
      };
      let Prop::KeyValue(key_value) = prop_of(prop) else {
        return None;
      };
      // The names the evaluator gives keys (`object_expression::evaluate`).
      let key: Cow<'b, str> = match prop_name(key_value) {
        PropName::Ident(ident) => Cow::Borrowed(ident.name.as_str()),
        PropName::Str(text) => Cow::Borrowed(text.value.as_str()?),
        PropName::Num(number) => Cow::Owned(to_js_string(number.value)),
        _ => return None,
      };
      // `__proto__` sets the prototype; left to the evaluator.
      if key == "__proto__" {
        return None;
      }
      // Parentheses are left to the evaluator, which counts them as nesting.
      let value = match &key_value.value {
        literal @ (Expr::StringLiteral(_)
        | Expr::NumericLiteral(_)
        | Expr::BooleanLiteral(_)
        | Expr::NullLiteral(_)) => {
          shape.literals += 1;
          PlainValue::Literal(literal)
        },
        Expr::ObjectExpression(inner) => {
          PlainValue::Object(Self::read_object(inner, level + 1, shape)?)
        },
        _ => return None,
      };
      props.push(PlainProp { key, value });
    }

    // The last value under a name, at the position the name first took.
    if has_repeats(&props) {
      let mut positions: FxHashMap<String, usize> = FxHashMap::default();
      let mut kept: Vec<PlainProp<'b, 'a>> = Vec::with_capacity(props.len());
      for prop in props {
        match positions.get(prop.key.as_ref()) {
          Some(&at) => kept[at].value = prop.value,
          None => {
            positions.insert(prop.key.as_ref().to_owned(), kept.len());
            kept.push(prop);
          },
        }
      }
      props = kept;
    }

    // Array-index names first, by index; the rest in insertion order.
    if props.iter().any(|prop| array_index_of(&prop.key).is_some()) {
      let (mut indexed, named): (Vec<_>, Vec<_>) = props
        .into_iter()
        .partition(|prop| array_index_of(&prop.key).is_some());
      indexed.sort_by_key(|prop| array_index_of(&prop.key));
      indexed.extend(named);
      props = indexed;
    }

    Some(Self { props })
  }

  /// The object literal the evaluator folds the source object to.
  pub fn rebuild(&self, b: &AstBuilder<'a>) -> Expr<'a> {
    let props = self
      .props
      .iter()
      .map(|prop| {
        let value = match &prop.value {
          PlainValue::Literal(literal) => clone_keep(*literal, b.allocator()),
          PlainValue::Object(object) => object.rebuild(b),
        };
        create_ident_key_value_prop(b, &prop.key, value)
      })
      .collect();
    create_object_expression(b, props)
  }
}

impl Numbering {
  /// The nodes [`Numbering::key_value`] reads from the properties of
  /// [`PlainObject::rebuild`], numbered the same way.
  pub fn plain_key_values(&mut self, object: &PlainObject<'_, '_>) -> Vec<KeyValue> {
    object
      .props
      .iter()
      .map(|prop| {
        KeyValue::new(
          Key::Ident(prop.key.as_ref().to_owned()),
          self.plain_node(&prop.value),
        )
      })
      .collect()
  }

  fn plain_node(&mut self, value: &PlainValue<'_, '_>) -> Node {
    match value {
      PlainValue::Literal(literal) => self.node(literal),
      PlainValue::Object(object) => {
        let origin = self.next_origin();
        let props = self
          .plain_key_values(object)
          .into_iter()
          .map(ValueProp::KeyValue)
          .collect();
        Node::new(Value::Object(Object::new(props)), origin)
      },
    }
  }
}
