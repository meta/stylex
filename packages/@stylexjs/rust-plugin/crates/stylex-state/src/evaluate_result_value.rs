use std::{fmt, rc::Rc};

use serde::{
  Deserialize, Deserializer, Serialize,
  de::{Error, Visitor},
  ser::Serializer,
};
use stylex_ast::ast::views::{PropName, as_key_value, prop_name};
use stylex_macros::stylex_unimplemented;
use stylex_oxc_ast::ast::{Expression as Expr, ObjectExpression as ObjectLit, ObjectProperty};
use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_utils::hash::{ExprKey, expr_eq};

use crate::{
  functions::FunctionConfig,
  theme_ref::ThemeRef,
  types::{EvaluationCallback, FunctionConfigMap},
};
use stylex_constants::constants::common::COMPILED_KEY;
use stylex_js::coercions::to_js_string;
use stylex_structures::stylex_env::EnvEntry;
use stylex_types::traits::WhenMarkerValue;
use stylex_utils::front_end::{PrintStyle, print_expression};

/// A host value and its read-time method receiver.
#[derive(Clone, Debug)]
pub struct HostedValue {
  pub value: stylex_structures::stylex_env::HostValue,
  pub receiver: stylex_structures::stylex_env::HostValue,
}
impl PartialEq for HostedValue {
  fn eq(&self, other: &Self) -> bool {
    self.value == other.value
  }
}
#[derive(Clone, Debug)]
pub struct EvaluatedObject<'a> {
  pub entries: IndexMap<String, EvaluateResultValue<'a>>,
  pub null_prototype: bool,
  pub custom_prototype: bool,
  /// The custom prototype, when the evaluator knows it (`custom_prototype`).
  pub prototype: Option<Rc<EvaluatedObject<'a>>>,
  /// The custom prototype is an array or a function: its chain reaches
  /// Object.prototype through Array.prototype or Function.prototype, which
  /// redefine none of Object.prototype's own-property methods.
  pub builtin_prototype: bool,
}

impl<'a> EvaluatedObject<'a> {
  /// What a read of `key` finds along the prototype chain: the value, `Some(None)` when no
  /// object on the chain has it (the read is undefined; Object.prototype's own members are
  /// not modeled here), or `None` when a prototype on the way is unknown.
  pub fn lookup(&self, key: &str) -> Option<Option<&EvaluateResultValue<'a>>> {
    if let Some(value) = self.entries.get(key) {
      return Some(Some(value));
    }
    if self.null_prototype {
      return Some(None);
    }
    if self.custom_prototype {
      return self.prototype.as_deref()?.lookup(key);
    }
    Some(None)
  }

  /// Whether the prototype chain is known and ends at Object.prototype.
  pub fn reaches_object_prototype(&self) -> bool {
    if self.null_prototype {
      return false;
    }
    if self.custom_prototype {
      return self.builtin_prototype
        || self
          .prototype
          .as_deref()
          .is_some_and(EvaluatedObject::reaches_object_prototype);
    }
    true
  }

  /// Whether the prototype chain is known and leaves Object.prototype's
  /// `method` (an own-property question) as it is.
  pub fn inherits_object_method(&self, method: &str) -> bool {
    if !self.reaches_object_prototype() {
      return false;
    }
    !self.custom_prototype
      || self.builtin_prototype
      || self
        .prototype
        .as_deref()
        .is_some_and(|prototype| prototype.lookup(method) == Some(None)
          && prototype.inherits_object_method(method))
  }
}
/// An evaluated value. A value that holds a node holds an arena clone owned by no tree
/// (`&'a`), so values copy freely and the program can be rewritten while they are alive.
pub enum EvaluateResultValue<'a> {
  Null,
  Expr(&'a Expr<'a>),
  Vec(Vec<EvaluateResultValue<'a>>),
  NativeArray(Rc<Vec<stylex_js::native::Value>>),
  SharedArray(Rc<Vec<EvaluateResultValue<'a>>>),
  Object(Rc<EvaluatedObject<'a>>),
  /// SWC keyed this map by owned `Expr`s, compared with spans; [`ExprKey`] keeps that equality.
  Map(IndexMap<ExprKey<'a>, Vec<&'a ObjectProperty<'a>>>),
  Callback(EvaluationCallback<'a>),
  FunctionConfig(FunctionConfig<'a>),
  FunctionConfigMap(FunctionConfigMap<'a>),
  ThemeRef(ThemeRef),
  Host(HostedValue),
  /// An env object from the `env` config option.
  EnvObject(Rc<indexmap::IndexMap<String, EnvEntry>>),
}

#[cfg_attr(coverage_nightly, coverage(off))]
impl Serialize for EvaluateResultValue<'_> {
  fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
  where
    S: Serializer,
  {
    match self {
      Self::NativeArray(_) | Self::SharedArray(_) | Self::Object(_) => Err(
        serde::ser::Error::custom("typed values are not source serialization"),
      ),
      Self::Host(_) => Err(serde::ser::Error::custom(
        "live host values cannot be serialized as source",
      )),
      Self::Null => serializer.serialize_none(),
      Self::Expr(expr) => {
        // SWC printed a one-statement module minified, without its last semicolon.
        let printed_module =
          print_expression(expr, PrintStyle::Minified).unwrap_or_else(|message| {
            log::warn!("Failed to print a module: {}", message);
            String::new()
          });

        serializer.serialize_str(&printed_module)
      },
      Self::Map(_) => stylex_unimplemented!("Serialization of Map values is not yet supported."),
      Self::Callback(_) => {
        stylex_unimplemented!("Serialization of Callback values is not yet supported.")
      },
      Self::FunctionConfig(_) => {
        stylex_unimplemented!("Serialization of FunctionConfig values is not yet supported.")
      },
      Self::FunctionConfigMap(_) => {
        stylex_unimplemented!("Serialization of FunctionConfigMap values is not yet supported.")
      },
      Self::ThemeRef(_) => {
        stylex_unimplemented!("Serialization of ThemeRef values is not yet supported.")
      },
      Self::Vec(_) => {
        stylex_unimplemented!("Serialization of Vec values is not yet supported.")
      },
      Self::EnvObject(_) => {
        stylex_unimplemented!("Serialization of EnvObject values is not yet supported.")
      },
    }
  }
}

#[cfg_attr(coverage_nightly, coverage(off))]
impl<'de> Deserialize<'de> for EvaluateResultValue<'_> {
  fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
  where
    D: Deserializer<'de>,
  {
    struct EvaluateResultValueVisitor<'a>(std::marker::PhantomData<&'a ()>);

    impl<'de, 'a> Visitor<'de> for EvaluateResultValueVisitor<'a> {
      type Value = EvaluateResultValue<'a>;

      fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("null")
      }

      fn visit_none<E>(self) -> Result<Self::Value, E>
      where
        E: Error,
      {
        Ok(EvaluateResultValue::Null)
      }

      fn visit_unit<E>(self) -> Result<Self::Value, E>
      where
        E: Error,
      {
        Ok(EvaluateResultValue::Null)
      }

      fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
      where
        D: Deserializer<'de>,
      {
        let _ = deserializer;
        Err(Error::custom(
          "only null EvaluateResultValue deserialization is supported",
        ))
      }
    }

    deserializer.deserialize_option(EvaluateResultValueVisitor(std::marker::PhantomData))
  }
}

#[cfg_attr(coverage_nightly, coverage(off))]
impl Clone for EvaluateResultValue<'_> {
  fn clone(&self) -> Self {
    match self {
      Self::Host(value) => Self::Host(value.clone()),
      Self::Null => Self::Null,
      Self::Expr(e) => Self::Expr(e),
      Self::Vec(v) => Self::Vec(v.clone()),
      Self::NativeArray(v) => Self::NativeArray(v.clone()),
      Self::SharedArray(v) => Self::SharedArray(v.clone()),
      Self::Object(v) => Self::Object(v.clone()),
      Self::Map(m) => Self::Map(m.clone()),
      Self::FunctionConfig(f) => Self::FunctionConfig(f.clone()),
      Self::FunctionConfigMap(f) => Self::FunctionConfigMap(f.clone()),
      Self::Callback(c) => Self::Callback(Rc::clone(c)),
      Self::ThemeRef(tr) => Self::ThemeRef(tr.clone()),
      Self::EnvObject(e) => Self::EnvObject(e.clone()),
    }
  }
}

#[cfg_attr(coverage_nightly, coverage(off))]
impl fmt::Debug for EvaluateResultValue<'_> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Host(value) => f.debug_tuple("Host").field(value).finish(),
      Self::Null => f.debug_tuple("Null").finish(),
      Self::Expr(e) => f.debug_tuple("Expr").field(e).finish(),
      Self::Vec(v) => f.debug_tuple("Vec").field(v).finish(),
      Self::NativeArray(v) => f.debug_tuple("NativeArray").field(v).finish(),
      Self::SharedArray(v) => f.debug_tuple("SharedArray").field(v).finish(),
      Self::Object(v) => f.debug_tuple("Object").field(v).finish(),
      Self::Map(m) => f.debug_tuple("Map").field(m).finish(),
      Self::FunctionConfig(e) => f.debug_tuple("FunctionConfig").field(e).finish(),
      Self::FunctionConfigMap(e) => f.debug_tuple("FunctionConfigMap").field(e).finish(),
      Self::ThemeRef(e) => f.debug_tuple("ThemeRef").field(e).finish(),
      Self::Callback(_) => f.debug_tuple("Callback").field(&"Callback").finish(),
      Self::EnvObject(e) => f.debug_tuple("EnvObject").field(e).finish(),
    }
  }
}

#[cfg_attr(coverage_nightly, coverage(off))]
impl PartialEq for EvaluateResultValue<'_> {
  fn eq(&self, other: &Self) -> bool {
    match (self, other) {
      (Self::Host(a), Self::Host(b)) => a == b,
      (Self::Null, Self::Null) => true,
      (Self::Expr(e1), Self::Expr(e2)) => expr_eq(e1, e2),
      (Self::Vec(v1), Self::Vec(v2)) => v1 == v2,
      (Self::NativeArray(a), Self::NativeArray(b)) => Rc::ptr_eq(a, b),
      (Self::SharedArray(a), Self::SharedArray(b)) => Rc::ptr_eq(a, b),
      (Self::Object(a), Self::Object(b)) => Rc::ptr_eq(a, b),
      (Self::ThemeRef(v1), Self::ThemeRef(v2)) => v1 == v2,
      (Self::Map(m1), Self::Map(m2)) => {
        m1.len() == m2.len()
          && m1.iter().zip(m2.iter()).all(|((k1, v1), (k2, v2))| {
            k1 == k2
              && v1.len() == v2.len()
              && v1.iter().zip(v2.iter()).all(|(p1, p2)| props_eq(p1, p2))
          })
      },
      (Self::FunctionConfig(f1), Self::FunctionConfig(f2)) => f1 == f2,
      (Self::FunctionConfigMap(f1), Self::FunctionConfigMap(f2)) => f1 == f2,
      (Self::Callback(_), Self::Callback(_)) => false,
      (Self::EnvObject(_), Self::EnvObject(_)) => false,
      _ => false,
    }
  }
}

/// SWC's derived `KeyValueProp == KeyValueProp`.
fn props_eq(left: &ObjectProperty<'_>, right: &ObjectProperty<'_>) -> bool {
  std::ptr::eq(left, right)
    || (left.span == right.span
      && left.computed == right.computed
      && left.shorthand == right.shorthand
      && stylex_oxc_ast::span::ContentEq::content_eq(&left.key, &right.key)
      && expr_eq(&left.value, &right.value))
}

impl<'a> EvaluateResultValue<'a> {
  /// Extracts a string key from an `EvaluateResultValue::Expr` variant.
  #[inline]
  pub fn as_string_key(&self) -> Option<String> {
    match self {
      Self::Expr(expr) => string_key_of_expr(expr),
      _ => None,
    }
  }

  pub fn as_expr(&self) -> Option<&'a Expr<'a>> {
    match self {
      EvaluateResultValue::Expr(value) => Some(value),
      _ => None,
    }
  }

  pub fn as_vec(&self) -> Option<&Vec<EvaluateResultValue<'a>>> {
    match self {
      EvaluateResultValue::Vec(value) => Some(value),
      _ => None,
    }
  }

  pub fn as_map(&self) -> Option<&IndexMap<ExprKey<'a>, Vec<&'a ObjectProperty<'a>>>> {
    match self {
      EvaluateResultValue::Map(value) => Some(value),
      _ => None,
    }
  }

  pub fn as_theme_ref(&self) -> Option<&ThemeRef> {
    match self {
      EvaluateResultValue::ThemeRef(value) => Some(value),
      _ => None,
    }
  }
}

/// Lets `stylex-css` read a marker out of an evaluated value without naming any of the evaluator's types.
impl WhenMarkerValue for EvaluateResultValue<'_> {
  fn as_str_value(&self) -> Option<&str> {
    match self {
      Self::Expr(Expr::StringLiteral(str_lit)) => str_lit.value.as_str(),
      _ => None,
    }
  }

  fn is_proxy(&self) -> bool {
    matches!(self, Self::ThemeRef(_))
  }

  fn as_proxy_string(&self) -> Option<String> {
    match self {
      Self::ThemeRef(theme_ref) => Some(theme_ref.to_string_value()),
      _ => None,
    }
  }

  fn first_css_key(&self) -> Option<&str> {
    let Self::Expr(Expr::ObjectExpression(object)) = self else {
      return None;
    };

    // The second pass stops at the first non-`$$css` key — the marker class — so for the two-key object `defineMarker` emits, neither pass reads more than it must.
    let is_compiled = key_value_props(object).any(|(key, value)| {
      key == COMPILED_KEY && matches!(value, Expr::BooleanLiteral(compiled) if compiled.value)
    });

    if !is_compiled {
      return None;
    }

    key_value_props(object)
      .map(|(key, _)| key)
      .find(|key| *key != COMPILED_KEY)
  }

  fn class_name_prefix(&self) -> Option<&str> {
    None
  }
}

/// The plain key/value properties of an object literal, paired with their values.
fn key_value_props<'b, 'a>(
  object: &'b ObjectLit<'a>,
) -> impl Iterator<Item = (&'a str, &'b Expr<'a>)> + 'b {
  object.properties.iter().filter_map(|prop| {
    as_key_value(prop).and_then(|key_value| {
      prop_name_as_str(prop_name(key_value)).map(|key| (key, &key_value.value))
    })
  })
}

/// The property one expression names, which is `String(key)`.
pub fn string_key_of_expr(expr: &Expr<'_>) -> Option<String> {
  match expr {
    Expr::Identifier(ident) => Some(ident.name.to_string()),

    expr => to_js_string(expr),
  }
}

/// Reads a property name as a string, for the key shapes a compiled StyleX object can carry.
fn prop_name_as_str<'a>(key: PropName<'_, 'a>) -> Option<&'a str> {
  match key {
    PropName::Ident(ident) => Some(ident.name.as_str()),
    PropName::Str(str_lit) => str_lit.value.as_str(),
    _ => None,
  }
}

#[cfg(test)]
mod string_key_tests {
  use stylex_oxc_ast::AstBuilder;

  use super::EvaluateResultValue;

  fn key_of(value: f64) -> Option<String> {
    let allocator = stylex_oxc_ast::testing::test_allocator();
    let b = AstBuilder::new(allocator);
    let expr = allocator.alloc(stylex_ast::ast::convertors::create_number_expr(&b, value));
    EvaluateResultValue::Expr(expr).as_string_key()
  }

  /// A property key is `ToPropertyKey`, which is `ToString`.
  /// Rust's `Display` agrees on the ordinary magnitudes and parts company on three shapes: it signs negative zero, and it never switches to exponential form at either end of the range.
  #[test]
  fn a_number_key_is_spelled_the_way_the_language_spells_it() {
    assert_eq!(key_of(-0.0).as_deref(), Some("0"));
    assert_eq!(key_of(1e-7).as_deref(), Some("1e-7"));
    assert_eq!(key_of(1e21).as_deref(), Some("1e+21"));
  }

  #[test]
  fn an_ordinary_number_key_is_unchanged() {
    assert_eq!(key_of(0.0).as_deref(), Some("0"));
    assert_eq!(key_of(1.0).as_deref(), Some("1"));
    assert_eq!(key_of(42.5).as_deref(), Some("42.5"));
    assert_eq!(key_of(-7.0).as_deref(), Some("-7"));
  }
}
