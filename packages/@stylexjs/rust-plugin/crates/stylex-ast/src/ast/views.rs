//! Borrowed views that give oxc nodes the shapes the core's SWC code matched on.
//!
//! SWC kept a member's property, an object property's key and an object
//! property's form in their own enums (`MemberProp`, `PropName`, `Prop`). oxc
//! folds them into the node (three member expression variants, a key plus a
//! `computed` flag, `kind`/`method`/`shorthand` flags). These views put the
//! SWC shapes back so translated code keeps its structure.

use stylex_oxc_ast::ast::{
  BigIntLiteral, Expression, IdentifierName, IdentifierReference, MemberExpression, NumericLiteral,
  ObjectProperty, ObjectPropertyKind, PrivateIdentifier, PropertyKey, PropertyKind, StringLiteral,
};

/// SWC's `MemberProp`: the property of a member expression.
#[derive(Clone, Copy, Debug)]
pub enum MemberProp<'b, 'a> {
  /// `obj.name`
  Ident(&'b IdentifierName<'a>),
  /// `obj.#name`
  PrivateName(&'b PrivateIdentifier<'a>),
  /// `obj[expr]`
  Computed(&'b Expression<'a>),
}

impl<'b, 'a> MemberProp<'b, 'a> {
  /// The identifier name, for `obj.name`.
  pub fn as_ident(&self) -> Option<&'b IdentifierName<'a>> {
    match self {
      MemberProp::Ident(ident) => Some(ident),
      _ => None,
    }
  }

  /// The key expression, for `obj[expr]`.
  pub fn as_computed(&self) -> Option<&'b Expression<'a>> {
    match self {
      MemberProp::Computed(expr) => Some(expr),
      _ => None,
    }
  }

  pub fn is_computed(&self) -> bool {
    matches!(self, MemberProp::Computed(_))
  }
}

/// The property of `member`.
pub fn member_prop<'b, 'a>(member: &'b MemberExpression<'a>) -> MemberProp<'b, 'a> {
  match member {
    MemberExpression::StaticMemberExpression(member) => MemberProp::Ident(&member.property),
    MemberExpression::ComputedMemberExpression(member) => MemberProp::Computed(&member.expression),
    MemberExpression::PrivateFieldExpression(member) => MemberProp::PrivateName(&member.field),
  }
}

/// SWC's `PropName`: the key of an object property.
#[derive(Clone, Copy, Debug)]
pub enum PropName<'b, 'a> {
  /// `{ name: v }`
  Ident(&'b IdentifierName<'a>),
  /// `{ 'name': v }`
  Str(&'b StringLiteral<'a>),
  /// `{ 1: v }`
  Num(&'b NumericLiteral<'a>),
  /// `{ 1n: v }`
  BigInt(&'b BigIntLiteral<'a>),
  /// `{ [expr]: v }`
  Computed(&'b Expression<'a>),
  /// `#name` in a class body; never in an object literal.
  PrivateName(&'b PrivateIdentifier<'a>),
}

impl<'b, 'a> PropName<'b, 'a> {
  pub fn as_ident(&self) -> Option<&'b IdentifierName<'a>> {
    match self {
      PropName::Ident(ident) => Some(ident),
      _ => None,
    }
  }

  pub fn as_str(&self) -> Option<&'b StringLiteral<'a>> {
    match self {
      PropName::Str(strng) => Some(strng),
      _ => None,
    }
  }

  pub fn as_computed(&self) -> Option<&'b Expression<'a>> {
    match self {
      PropName::Computed(expr) => Some(expr),
      _ => None,
    }
  }

  pub fn is_computed(&self) -> bool {
    matches!(self, PropName::Computed(_))
  }
}

/// The key of a property written as `key` with `computed`.
pub fn prop_name_of<'b, 'a>(key: &'b PropertyKey<'a>, computed: bool) -> PropName<'b, 'a> {
  if computed && let Some(expr) = key.as_expression() {
    return PropName::Computed(expr);
  }

  match key {
    PropertyKey::StaticIdentifier(ident) => PropName::Ident(ident),
    PropertyKey::PrivateIdentifier(private) => PropName::PrivateName(private),
    PropertyKey::StringLiteral(strng) => PropName::Str(strng),
    PropertyKey::NumericLiteral(number) => PropName::Num(number),
    PropertyKey::BigIntLiteral(big_int) => PropName::BigInt(big_int),
    // An uncomputed key is one of the above; anything else reads as computed.
    key => match key.as_expression() {
      Some(expr) => PropName::Computed(expr),
      None => unreachable!("every property key that is not a name is an expression"),
    },
  }
}

/// The key of an object property.
#[inline]
pub fn prop_name<'b, 'a>(prop: &'b ObjectProperty<'a>) -> PropName<'b, 'a> {
  prop_name_of(&prop.key, prop.computed)
}

/// SWC's `Prop`: the form of an object property.
#[derive(Clone, Copy, Debug)]
pub enum Prop<'b, 'a> {
  /// `{ name }`
  Shorthand(&'b IdentifierReference<'a>),
  /// `{ key: value }`
  KeyValue(&'b ObjectProperty<'a>),
  /// `{ get key() {} }`
  Getter(&'b ObjectProperty<'a>),
  /// `{ set key(v) {} }`
  Setter(&'b ObjectProperty<'a>),
  /// `{ key() {} }`
  Method(&'b ObjectProperty<'a>),
}

impl<'b, 'a> Prop<'b, 'a> {
  pub fn as_key_value(&self) -> Option<&'b ObjectProperty<'a>> {
    match self {
      Prop::KeyValue(prop) => Some(prop),
      _ => None,
    }
  }

  pub fn as_shorthand(&self) -> Option<&'b IdentifierReference<'a>> {
    match self {
      Prop::Shorthand(ident) => Some(ident),
      _ => None,
    }
  }

  pub fn is_key_value(&self) -> bool {
    matches!(self, Prop::KeyValue(_))
  }
}

/// The form of an object property.
pub fn prop_of<'b, 'a>(prop: &'b ObjectProperty<'a>) -> Prop<'b, 'a> {
  match prop.kind {
    PropertyKind::Get => Prop::Getter(prop),
    PropertyKind::Set => Prop::Setter(prop),
    PropertyKind::Init if prop.method => Prop::Method(prop),
    PropertyKind::Init if prop.shorthand => match &prop.value {
      Expression::Identifier(ident) => Prop::Shorthand(ident),
      // `{ a = 1 }` only parses as a pattern; read it as a key-value.
      _ => Prop::KeyValue(prop),
    },
    PropertyKind::Init => Prop::KeyValue(prop),
  }
}

/// SWC's `PropOrSpread::Prop(prop)` with `Prop::KeyValue`: the property when it is a plain
/// `key: value` (not shorthand, method or accessor).
pub fn as_key_value<'b, 'a>(prop: &'b ObjectPropertyKind<'a>) -> Option<&'b ObjectProperty<'a>> {
  match prop {
    ObjectPropertyKind::ObjectProperty(prop) => prop_of(prop).as_key_value(),
    ObjectPropertyKind::SpreadProperty(_) => None,
  }
}

/// The property of `prop` when it is not a spread, in any form.
pub fn as_property<'b, 'a>(prop: &'b ObjectPropertyKind<'a>) -> Option<&'b ObjectProperty<'a>> {
  match prop {
    ObjectPropertyKind::ObjectProperty(prop) => Some(prop),
    ObjectPropertyKind::SpreadProperty(_) => None,
  }
}
