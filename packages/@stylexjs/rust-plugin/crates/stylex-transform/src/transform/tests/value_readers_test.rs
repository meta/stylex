//! The plain readers answer exactly what the SWC readers they replace answer,
//! refusals included, on every key and literal shape a folded value can hold.

use std::panic::{AssertUnwindSafe, catch_unwind};

use stylex_ast::ast::{
  convertors::{convert_key_value_to_str, convert_lit_to_string, get_key_values_from_object},
  keys::try_namespace_name_from_prop_key,
  values::{Numbering, literal},
};
use stylex_state::resolution::convertors::convert_lit_to_raw_value;
use stylex_structures::value_read::{
  key_name, key_name_lenient, key_values, literal_text, raw_value,
};
use stylex_values::Value;
use swc_core::ecma::ast::{Expr, KeyValueProp, Lit, ObjectLit, Prop, PropOrSpread};

use crate::tests::support::{expr, object};

/// The answer, or the refusal's message.
fn outcome<T: std::fmt::Debug>(read: impl FnOnce() -> T) -> String {
  match catch_unwind(AssertUnwindSafe(read)) {
    Ok(value) => format!("ok {value:?}"),
    Err(payload) => format!(
      "refused {}",
      payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_default()
    ),
  }
}

/// Every key-value property of `object`, shorthands left out.
fn key_value_props(object: &ObjectLit) -> Vec<KeyValueProp> {
  object
    .props
    .iter()
    .filter_map(|prop| match prop {
      PropOrSpread::Prop(prop) => match prop.as_ref() {
        Prop::KeyValue(key_value) => Some(key_value.clone()),
        _ => None,
      },
      PropOrSpread::Spread(_) => None,
    })
    .collect()
}

/// A string literal with a lone surrogate, which no source text can carry through the parser.
fn lone_surrogate() -> swc_core::ecma::ast::Str {
  swc_core::ecma::ast::Str {
    span: Default::default(),
    value: unsafe { swc_core::atoms::Wtf8Atom::from_bytes_unchecked(&[0xed, 0xa0, 0x80]) },
    raw: None,
  }
}

const KEYS: &str = "{
  plain: 1, 'quoted': 1, 0.5: 1, 1e21: 1, 12n: 1,
  ['computed']: 1, [7]: 1, [8n]: 1, [`tpl`]: 1, [`a${b}`]: 1, [true]: 1, [null]: 1,
  [('paren')]: 1, [(`x`)]: 1, [a + b]: 1, [name]: 1, [/re/]: 1
}";

#[test]
fn key_names_match_the_ast_readers() {
  let mut key_values = key_value_props(&object(KEYS));
  key_values.push(KeyValueProp {
    key: swc_core::ecma::ast::PropName::Str(lone_surrogate()),
    value: Box::new(expr("1")),
  });
  key_values.push(KeyValueProp {
    key: swc_core::ecma::ast::PropName::Computed(swc_core::ecma::ast::ComputedPropName {
      span: Default::default(),
      expr: Box::new(Expr::Lit(Lit::Str(lone_surrogate()))),
    }),
    value: Box::new(expr("1")),
  });
  assert_eq!(key_values.len(), 19);

  for key_value in &key_values {
    let converted = Numbering::default().key_value(key_value);

    assert_eq!(
      outcome(|| key_name(&converted.key).into_owned()),
      outcome(|| convert_key_value_to_str(key_value)),
      "key {:?}",
      key_value.key
    );
    assert_eq!(
      outcome(|| key_name_lenient(&converted.key).map(|name| name.into_owned())),
      outcome(|| try_namespace_name_from_prop_key(&key_value.key).map(|name| name.to_string())),
      "lenient key {:?}",
      key_value.key
    );
  }
}

#[test]
fn literals_match_the_ast_readers() {
  let mut literals: Vec<Lit> = [
    "'text'", "''", "0", "-0", "1.5", "1e21", "1e-7", "12n", "true", "false", "null", "/re/g",
  ]
  .iter()
  .map(|code| match expr(code) {
    Expr::Lit(lit) => lit,
    // `-0` parses as a unary minus; its folded value is the literal.
    Expr::Unary(unary) => match *unary.arg {
      Expr::Lit(Lit::Num(number)) => Lit::Num((-number.value).into()),
      other => panic!("not a literal: {other:?}"),
    },
    other => panic!("not a literal: {other:?}"),
  })
  .collect();
  literals.push(Lit::Str(lone_surrogate()));

  for lit in &literals {
    let value: Value = literal(lit);

    assert!(value.is_literal(), "{lit:?}");
    assert_eq!(
      outcome(|| literal_text(&value)),
      outcome(|| convert_lit_to_string(lit)),
      "literal {lit:?}"
    );
    assert_eq!(
      outcome(|| raw_value(&value)),
      outcome(|| convert_lit_to_raw_value(lit)),
      "raw value {lit:?}"
    );
  }
}

#[test]
fn property_lists_match_the_ast_reader() {
  for code in [
    "{ a: 1, 'b': 2 }",
    "{ a: 1, ...rest }",
    "{ ...rest, a: 1 }",
    "{ a, b: 1 }",
    "{ a() {}, b: 1 }",
    "{ get a() { return 1 }, b: 1 }",
    "{}",
  ] {
    let object = object(code);
    let converted = Numbering::default().object(&object);

    assert_eq!(
      outcome(|| {
        key_values(&converted)
          .into_iter()
          .map(|key_value| key_name(&key_value.key).into_owned())
          .collect::<Vec<_>>()
      }),
      outcome(|| {
        get_key_values_from_object(&object)
          .iter()
          .map(convert_key_value_to_str)
          .collect::<Vec<_>>()
      }),
      "object {code}"
    );
  }
}
