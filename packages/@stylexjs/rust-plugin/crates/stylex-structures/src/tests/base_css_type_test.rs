//! Tests for `BaseCSSType`, its conversions and the CSS-value reader.
//! SWC's tests built objects by hand; these parse the same objects from source.

use crate::base_css_type::{BaseCSSType, get_css_value};
use stylex_ast::ast::{
  factories::create_object_expression,
  views::{PropName, as_key_value, prop_name},
};
use stylex_enums::value_with_default::ValueWithDefault;
use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression as Expr, ObjectExpression, ObjectProperty},
  testing::{parse_expr, test_allocator},
};

// ---------- helpers ----------

fn builder() -> &'static AstBuilder<'static> {
  Box::leak(Box::new(AstBuilder::new(test_allocator())))
}

/// The object literal `source` spells.
fn object(source: &str) -> &'static ObjectExpression<'static> {
  let expr: &'static Expr<'static> = Box::leak(Box::new(parse_expr(&format!("({source})"))));
  match expr.without_parentheses() {
    Expr::ObjectExpression(object) => object,
    other => panic!("`{source}` is not an object: {other:?}"),
  }
}

/// The first property of the object literal `source` spells.
fn declaration(source: &str) -> &'static ObjectProperty<'static> {
  match as_key_value(&object(source).properties[0]) {
    Some(prop) => prop,
    None => panic!("`{source}` does not start with a key-value property"),
  }
}

fn from_object(source: &str) -> BaseCSSType {
  BaseCSSType::from_object(builder(), object(source))
}

fn key_of(kv: &ObjectProperty<'_>) -> String {
  match prop_name(kv) {
    PropName::Str(s) => s.value.as_str().unwrap_or("").to_string(),
    PropName::Ident(i) => i.name.to_string(),
    _ => panic!("unexpected key kind"),
  }
}

// ---------- value_to_props ----------

#[test]
fn value_to_props_number_custom_key() {
  let b = builder();
  let props = BaseCSSType::value_to_props(b, ValueWithDefault::Number(7.0), Some("custom".into()));
  let Expr::ObjectExpression(object) = create_object_expression(b, props) else {
    panic!("not an object")
  };
  let kv = as_key_value(object.properties.last().unwrap()).unwrap();
  assert_eq!(key_of(kv), "custom");
}

// ---------- to_expr ----------

#[test]
fn a_css_type_writes_its_syntax_and_value() {
  let css = from_object("{ syntax: '<color>', value: { default: 'red', '@media x': 'blue' } }");
  let Expr::ObjectExpression(object) = css.to_expr(builder()) else {
    panic!("not an object")
  };
  let keys: Vec<String> = object
    .properties
    .iter()
    .map(|prop| key_of(as_key_value(prop).unwrap()))
    .collect();
  assert_eq!(keys, vec!["syntax", "value"]);
}

// ---------- from_object ----------

#[test]
fn from_object_lit_accepts_nested_value_map() {
  let css =
    from_object("{ syntax: '<color>', value: { default: 'red', states: { hover: 'blue' } } }");
  if let ValueWithDefault::Map(map) = &css.value {
    assert!(map.contains_key("states"));
    if let Some(ValueWithDefault::Map(nested_map)) = map.get("states") {
      assert!(nested_map.contains_key("hover"));
    } else {
      panic!("expected nested Map");
    }
  } else {
    panic!("expected Map value");
  }
}

#[test]
#[should_panic(expected = "Value must")]
fn from_object_lit_panics_on_non_lit_non_object_value() {
  // An identifier is not a literal and not an object, so it hits the catch-all panic.
  from_object("{ syntax: '<color>', value: noSuchThing }");
}

#[test]
#[should_panic(expected = "Expected a string value")]
fn from_object_lit_panics_when_promoted_lit_is_not_string() {
  // value: null (a literal but not a string) fails string conversion: VALUE_MUST_BE_STRING.
  from_object("{ syntax: '<color>', value: null }");
}

#[test]
#[should_panic(expected = "Expected a string value")]
fn from_object_lit_panics_when_deeply_nested_value_is_null_lit() {
  from_object("{ syntax: '<color>', value: { default: 'red', states: { hover: null } } }");
}

#[test]
#[should_panic(expected = "Value must be a string")]
fn from_object_lit_panics_when_deeply_nested_value_is_non_lit_non_object() {
  from_object("{ syntax: '<color>', value: { default: 'red', states: { hover: bad } } }");
}

#[test]
#[should_panic(expected = "Expected a string value")]
fn from_object_lit_panics_when_mid_level_value_is_null_lit() {
  from_object("{ syntax: '<color>', value: { default: null } }");
}

// The catch-alls below must name the node kind.

#[test]
#[should_panic(expected = "Value must be a string or object, but got: Identifier")]
fn from_object_lit_panics_when_mid_level_value_is_non_lit_non_object() {
  from_object("{ syntax: '<color>', value: { default: bad } }");
}

#[test]
#[should_panic(expected = "Value must be a string, but got: Identifier")]
fn from_object_lit_panics_when_deep_level_value_is_non_lit() {
  from_object("{ syntax: '<color>', value: { default: { '@media x': bad } } }");
}

mod get_css_value_tests {
  use super::*;

  // ---------- key spellings agree (shorthands still refused: they name identifiers) ----------

  /// What `get_css_value` answers: the value's kind, or the panic message.
  /// The panic hook swap is safe because `cargo nextest` runs each case in its own process.
  fn outcome_of(declaration: &'static ObjectProperty<'static>) -> Result<String, String> {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));

    let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      let (expr, css_type) = get_css_value(builder(), declaration);
      format!("{} typed={}", expr_kind(&expr), css_type.is_some())
    }));

    std::panic::set_hook(previous);

    answer.map_err(|payload| panic_message(payload.as_ref()))
  }

  /// The kind of an expression, named the way a reader of a failure needs it.
  fn expr_kind(expr: &Expr<'_>) -> String {
    match expr {
      Expr::Identifier(ident) => format!("ident {}", ident.name),
      expr if expr.is_literal() => "literal".to_owned(),
      Expr::ObjectExpression(_) => "object".to_owned(),
      other => format!("other {:?}", std::mem::discriminant(other)),
    }
  }

  /// The text a caught panic carries.
  fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<String>() {
      return text.clone();
    }

    match payload.downcast_ref::<&str>() {
      Some(text) => (*text).to_owned(),
      None => "a panic carrying no message".to_owned(),
    }
  }

  #[test]
  fn a_shorthand_syntax_answers_what_its_pair_answers() {
    let short = outcome_of(declaration("{ width: { syntax, value: 10 } }"));
    let spelled = outcome_of(declaration("{ width: { syntax: syntax, value: 10 } }"));

    assert_eq!(short, spelled);
  }

  #[test]
  fn a_plain_value_comes_back_untyped() {
    assert_eq!(
      outcome_of(declaration("{ width: 10 }")),
      Ok("literal typed=false".to_owned())
    );
    assert_eq!(
      outcome_of(declaration("{ width: { value: 10 } }")),
      Ok("object typed=false".to_owned())
    );
  }
}

mod get_css_value_panic_tests {
  use super::*;

  #[test]
  #[should_panic]
  fn syntax_obj_with_num_key_prop_hits_false_branch() {
    // A numeric key in the syntax object panics in the conversion.
    get_css_value(
      builder(),
      declaration("{ width: { syntax: '<length>', 42: 10, value: 10 } }"),
    );
  }

  #[test]
  #[should_panic]
  fn panics_on_spread_inside_syntax_obj_find() {
    get_css_value(
      builder(),
      declaration("{ width: { syntax: '<length>', ...1 } }"),
    );
  }

  #[test]
  #[should_panic]
  fn panics_on_getter_beside_a_syntax_key() {
    get_css_value(
      builder(),
      declaration("{ width: { syntax: '<length>', get value() {} } }"),
    );
  }
}
