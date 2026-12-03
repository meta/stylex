//! Reading the static name of an object property or member key.

use stylex_constants::constants::messages::{
  ILLEGAL_PROP_VALUE, KEY_HAS_NO_NAME, SPREAD_NOT_SUPPORTED,
};
use stylex_macros::stylex_panic;
use stylex_oxc_ast::{
  Atom,
  ast::{Expression, ObjectExpression, ObjectProperty, ObjectPropertyKind},
};
use stylex_utils::number::to_js_string;

use super::{
  convertors::{big_int_digits, convert_str_lit_to_atom, normalize_expr, tpl_cooked_str},
  views::{MemberProp, Prop, PropName, prop_name, prop_of},
};

pub fn namespace_name_from_prop_key(key: PropName<'_, '_>) -> Option<Atom> {
  match key {
    PropName::Ident(ident) => Some(Atom::from(ident.name.as_str())),
    PropName::Str(strng) => Some(convert_str_lit_to_atom(strng)),
    // Spelled the way JavaScript spells the number (`1e21` names `1e+21`).
    PropName::Num(num) => Some(Atom::from(to_js_string(num.value))),
    PropName::BigInt(big_int) => Some(Atom::from(big_int_digits(big_int.value.as_str()))),
    PropName::Computed(expr) => namespace_name_from_expr(expr),
    PropName::PrivateName(_) => None,
  }
}

/// The authored name of a key, or `None` (including for invalid UTF-8; never panics).
/// [`namespace_name_from_prop_key`] refuses invalid UTF-8 instead.
pub fn try_namespace_name_from_prop_key(key: PropName<'_, '_>) -> Option<Atom> {
  match key {
    PropName::Ident(ident) => Some(Atom::from(ident.name.as_str())),
    PropName::Str(strng) => strng.value.as_str().map(Atom::from),
    PropName::Num(num) => Some(Atom::from(to_js_string(num.value))),
    PropName::BigInt(big_int) => Some(Atom::from(big_int_digits(big_int.value.as_str()))),
    PropName::Computed(expr) => try_namespace_name_from_expr(expr),
    PropName::PrivateName(_) => None,
  }
}

fn try_namespace_name_from_lit(lit: &Expression<'_>) -> Option<Atom> {
  match lit {
    Expression::StringLiteral(strng) => strng.value.as_str().map(Atom::from),
    Expression::NumericLiteral(num) => Some(Atom::from(to_js_string(num.value))),
    Expression::BigIntLiteral(big_int) => Some(Atom::from(big_int_digits(big_int.value.as_str()))),
    _ => None,
  }
}

fn try_namespace_name_from_expr(expr: &Expression<'_>) -> Option<Atom> {
  // Read through parentheses, matching `convert_member_prop_to_string`.
  match normalize_expr(expr) {
    // A template with one quasi and no interpolation names that quasi's text.
    Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() && tpl.quasis.len() == 1 => tpl
      .quasis[0]
      .value
      .cooked
      .as_ref()
      .and_then(|cooked| cooked.as_str().map(Atom::from)),
    expr => try_namespace_name_from_lit(expr),
  }
}

pub fn namespace_name_from_member_prop(prop: MemberProp<'_, '_>) -> Option<Atom> {
  match prop {
    MemberProp::Ident(ident) => Some(Atom::from(ident.name.as_str())),
    MemberProp::Computed(expr) => namespace_name_from_expr(expr),
    MemberProp::PrivateName(_) => None,
  }
}

fn namespace_name_from_lit(lit: &Expression<'_>) -> Option<Atom> {
  match lit {
    Expression::StringLiteral(strng) => Some(convert_str_lit_to_atom(strng)),
    Expression::NumericLiteral(num) => Some(Atom::from(to_js_string(num.value))),
    Expression::BigIntLiteral(big_int) => Some(Atom::from(big_int_digits(big_int.value.as_str()))),
    _ => None,
  }
}

fn namespace_name_from_expr(expr: &Expression<'_>) -> Option<Atom> {
  // Read through parentheses, as in [`try_namespace_name_from_expr`].
  match normalize_expr(expr) {
    Expression::TemplateLiteral(tpl) => tpl_cooked_str(tpl).map(Atom::from),
    expr => namespace_name_from_lit(expr),
  }
}

/// The literal keys of an object literal, in source order, duplicates included.
pub fn collect_object_lit_keys<'b>(
  object: &'b ObjectExpression<'_>,
) -> impl Iterator<Item = Atom> + 'b {
  object.properties.iter().filter_map(|prop| {
    prop_as_key_value(prop).and_then(|key_value| namespace_name_from_prop_key(prop_name(key_value)))
  })
}

/// A property's name and key-value; panics on any other shape (only reachable by hand).
pub fn named_key_value<'b, 'a>(prop: &'b ObjectPropertyKind<'a>) -> (Atom, &'b ObjectProperty<'a>) {
  let key_value = match prop {
    ObjectPropertyKind::SpreadProperty(_) => stylex_panic!("{}", SPREAD_NOT_SUPPORTED),
    ObjectPropertyKind::ObjectProperty(prop) => match prop_of(prop) {
      Prop::KeyValue(key_value) => key_value,
      _ => stylex_panic!("{}", ILLEGAL_PROP_VALUE),
    },
  };

  match namespace_name_from_prop_key(prop_name(key_value)) {
    Some(name) => (name, key_value),
    None => stylex_panic!("{}", KEY_HAS_NO_NAME),
  }
}

/// Returns the key-value of a plain `key: value` property; `None` for any other shape.
pub fn prop_as_key_value<'b, 'a>(
  prop: &'b ObjectPropertyKind<'a>,
) -> Option<&'b ObjectProperty<'a>> {
  match prop {
    ObjectPropertyKind::ObjectProperty(p) => prop_of(p).as_key_value(),
    _ => None,
  }
}
