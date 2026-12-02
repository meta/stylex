// Source: crates/stylex-js/src/coercions.rs

use super::*;
use stylex_oxc_ast::{
  allocator::Vec as ArenaVec,
  ast::{
    BigintBase, BindingPattern, FormalParameter, FormalParameterKind, FormalParameters,
    FunctionBody, ObjectPropertyKind as PropOrSpread, PropertyKind,
  },
  span::SPAN,
  str::Ident as Name,
};

type E = Expr<'static>;

fn b() -> &'static AstBuilder<'static> {
  thread_local! {
    static BUILDER: &'static AstBuilder<'static> =
      Box::leak(Box::new(AstBuilder::new(stylex_oxc_ast::testing::test_allocator())));
  }
  BUILDER.with(|builder| *builder)
}

fn dup(expr: &E) -> E {
  clone_keep(expr, b().allocator())
}

fn str_expr(value: &str) -> E {
  Expr::new_string_literal(SPAN, JSStr::from_str_in(value, b()), None, b())
}

fn num_expr(value: f64) -> E {
  Expr::new_numeric_literal(SPAN, value, None, NumberBase::Decimal, b())
}

fn bool_expr(value: bool) -> E {
  Expr::new_boolean_literal(SPAN, value, b())
}

fn null_expr() -> E {
  Expr::new_null_literal(SPAN, b())
}

fn ident_expr(name: &str) -> E {
  Expr::new_identifier(SPAN, Name::from_str_in(name, b()), b())
}

fn big_int_expr(value: i64) -> E {
  Expr::new_big_int_literal(
    SPAN,
    Str::from_str_in(&value.to_string(), b()),
    None,
    BigintBase::Decimal,
    b(),
  )
}

/// A regular expression literal, parsed so its pattern and flags are oxc's own.
fn regex_expr(exp: &str, flags: &str) -> E {
  let source = if exp.is_empty() {
    format!("/(?:)/{flags}")
  } else {
    format!("/{exp}/{flags}")
  };
  let parsed = stylex_oxc_ast::testing::parse_expr(&source);
  if exp.is_empty() {
    // `//` opens a comment; read the pattern as empty as SWC's hand-built node had it.
    let Expr::RegExpLiteral(mut regex) = parsed else {
      panic!("not a regular expression")
    };
    regex.regex.pattern.text = Str::from_str_in("", b());
    regex.raw = Some(Str::from_str_in(&format!("//{flags}"), b()));
    return Expr::RegExpLiteral(regex);
  }
  parsed
}

fn array_expr(elems: Vec<Option<E>>) -> E {
  let elems = elems.into_iter().map(|elem| match elem {
    Some(expr) => ArrayExpressionElement::from(expr),
    None => ArrayExpressionElement::new_elision(SPAN, b()),
  });
  Expr::new_array_expression(SPAN, ArenaVec::from_iter_in(elems, b()), b())
}

fn empty_object_expr() -> E {
  object_expr(vec![])
}

fn arrow_with(params: Vec<&str>, body: ArrowFunctionBody<'static>) -> E {
  let items = params.into_iter().map(|name| {
    FormalParameter::new(
      SPAN,
      ArenaVec::new_in(b()),
      BindingPattern::new_binding_identifier(SPAN, Name::from_str_in(name, b()), b()),
      None,
      None,
      false,
      None,
      false,
      false,
      b(),
    )
  });
  let params = FormalParameters::boxed(
    SPAN,
    FormalParameterKind::ArrowFormalParameters,
    ArenaVec::from_iter_in(items, b()),
    None,
    b(),
  );
  Expr::new_arrow_function_expression(SPAN, false, None, params, None, body, b())
}

fn arrow_expr() -> E {
  returning_arrow(num_expr(1.0))
}

#[test]
fn a_regular_expression_renders_its_own_source() {
  assert_eq!(to_js_string(&regex_expr("x", "")).as_deref(), Some("/x/"));
  assert_eq!(
    to_js_string(&regex_expr("a+b", "gi")).as_deref(),
    Some("/a+b/gi")
  );
  assert!(
    to_js_number(&regex_expr("x", ""))
      .expect("a regular expression has a number")
      .is_nan()
  );
}

fn object_expr(props: Vec<PropOrSpread<'static>>) -> E {
  Expr::new_object_expression(SPAN, ArenaVec::from_iter_in(props, b()), b())
}

/// SWC's `PropName`, as these tests spell keys.
enum Key {
  Ident(&'static str),
  Str(&'static str),
  Num(f64),
  BigInt(i64),
  Computed(E),
}

fn property(
  kind: PropertyKind,
  key: Key,
  value: E,
  method: bool,
  shorthand: bool,
) -> PropOrSpread<'static> {
  let (key, computed) = match key {
    Key::Ident(name) => (
      PropertyKey::new_static_identifier(SPAN, Name::from_str_in(name, b()), b()),
      false,
    ),
    Key::Str(text) => (PropertyKey::from(str_expr(text)), false),
    Key::Num(value) => (PropertyKey::from(num_expr(value)), false),
    Key::BigInt(value) => (PropertyKey::from(big_int_expr(value)), false),
    Key::Computed(expr) => (PropertyKey::from(expr), true),
  };
  PropOrSpread::new_object_property(SPAN, kind, key, value, method, shorthand, computed, b())
}

fn key_value_prop(key: Key, value: E) -> PropOrSpread<'static> {
  property(PropertyKind::Init, key, value, false, false)
}

fn ident_key(name: &'static str) -> Key {
  Key::Ident(name)
}

/// A zero-parameter arrow returning `body`.
fn returning_arrow(body: E) -> E {
  arrow_with(vec![], ArrowFunctionBody::from(body))
}

#[test]
fn an_own_to_string_answers_the_string_coercion() {
  let overriding = object_expr(vec![key_value_prop(
    ident_key("toString"),
    returning_arrow(str_expr("red")),
  )]);

  assert_eq!(to_js_string(&overriding).as_deref(), Some("red"));

  let string_key = object_expr(vec![key_value_prop(
    Key::Str("toString"),
    returning_arrow(str_expr("red")),
  )]);

  assert_eq!(to_js_string(&string_key).as_deref(), Some("red"));
}

#[test]
fn an_object_whose_keys_cannot_be_named_has_no_coercion() {
  let spread = object_expr(vec![PropOrSpread::new_spread_property(
    SPAN,
    empty_object_expr(),
    b(),
  )]);

  assert_eq!(to_js_string(&spread), None);

  let computed = object_expr(vec![key_value_prop(
    Key::Computed(str_expr("a")),
    num_expr(1.0),
  )]);

  assert_eq!(to_js_string(&computed), None);
}

#[test]
fn a_string_of_decimal_digits_is_its_value() {
  assert_eq!(string_to_js_number("10"), 10.0);
  assert_eq!(string_to_js_number("00.5"), 0.5);
  assert_eq!(string_to_js_number(".5"), 0.5);
  assert_eq!(string_to_js_number("5."), 5.0);
  assert_eq!(string_to_js_number("+5"), 5.0);
  assert_eq!(string_to_js_number("-5"), -5.0);
  assert_eq!(string_to_js_number("1e3"), 1000.0);
  assert_eq!(string_to_js_number("1E3"), 1000.0);
  assert_eq!(string_to_js_number("1e-3"), 0.001);
  assert_eq!(string_to_js_number("1e+3"), 1000.0);
}

#[test]
fn the_radix_prefixes_are_read_as_javascript_reads_them() {
  assert_eq!(string_to_js_number("0x1f"), 31.0);
  assert_eq!(string_to_js_number("0X1F"), 31.0);
  assert_eq!(string_to_js_number("0b101"), 5.0);
  assert_eq!(string_to_js_number("0B101"), 5.0);
  assert_eq!(string_to_js_number("0o17"), 15.0);
  assert_eq!(string_to_js_number("0O17"), 15.0);
  assert_eq!(string_to_js_number("  0x1f  "), 31.0);
  assert_eq!(
    string_to_js_number("0xdeadbeefdeadbeefdeadbeef"),
    6.891571802158121e28
  );
  assert_eq!(
    string_to_js_number("0x1000000000000000000000000000000000"),
    5.444517870735016e39
  );
}

#[test]
fn a_radix_prefix_without_digits_of_that_radix_is_not_a_number() {
  assert!(string_to_js_number("0x").is_nan());
  assert!(string_to_js_number("0xg").is_nan());
  assert!(string_to_js_number("0b2").is_nan());
  assert!(string_to_js_number("0o8").is_nan());
  assert!(string_to_js_number("-0x1f").is_nan());
  assert!(string_to_js_number("+0x1f").is_nan());
}

#[test]
fn every_value_but_a_function_coerces_to_a_plain_object() {
  assert_eq!(to_object(&null_expr()), Some(ObjectCoercion::Object));
  assert_eq!(
    to_object(&ident_expr("undefined")),
    Some(ObjectCoercion::Object)
  );
  assert_eq!(
    to_object(&empty_object_expr()),
    Some(ObjectCoercion::Object)
  );
  assert_eq!(
    to_object(&array_expr(vec![Some(str_expr("a"))])),
    Some(ObjectCoercion::Object)
  );
  assert_eq!(to_object(&str_expr("red")), Some(ObjectCoercion::Object));
  assert_eq!(to_object(&num_expr(10.0)), Some(ObjectCoercion::Object));
  assert_eq!(to_object(&bool_expr(true)), Some(ObjectCoercion::Object));
  assert_eq!(to_object(&ident_expr("NaN")), Some(ObjectCoercion::Object));
  assert_eq!(
    to_object(&ident_expr("Infinity")),
    Some(ObjectCoercion::Object)
  );
}

/// An unresolved `this` expression.
fn this_expr() -> E {
  Expr::new_this_expression(SPAN, b())
}

/// A one-parameter arrow returning `body`.
fn parameterised_arrow(body: E) -> E {
  arrow_with(vec!["x"], ArrowFunctionBody::from(body))
}

/// A block-bodied arrow.
fn block_bodied_arrow() -> E {
  arrow_with(
    vec![],
    ArrowFunctionBody::FunctionBody(FunctionBody::boxed(
      SPAN,
      ArenaVec::new_in(b()),
      ArenaVec::new_in(b()),
      b(),
    )),
  )
}

/// An accessor or method, parsed from source so its function is oxc's own.
fn parsed_prop(source: &str) -> PropOrSpread<'static> {
  let Expr::ParenthesizedExpression(paren) =
    stylex_oxc_ast::testing::parse_expr(&format!("({{ {source} }})"))
  else {
    panic!("not parenthesized")
  };
  let Expr::ObjectExpression(object) = &paren.expression else {
    panic!("not an object")
  };
  clone_keep(&object.properties[0], b().allocator())
}

fn getter_prop(name: &str) -> PropOrSpread<'static> {
  parsed_prop(&format!("get {name}() {{}}"))
}

fn setter_prop(name: &str) -> PropOrSpread<'static> {
  parsed_prop(&format!("set {name}(value) {{}}"))
}

fn method_prop(name: &str) -> PropOrSpread<'static> {
  parsed_prop(&format!("{name}() {{}}"))
}

fn shorthand_prop(name: &str) -> PropOrSpread<'static> {
  parsed_prop(name)
}

#[test]
fn an_expression_that_is_not_a_value_has_no_coercion_at_all() {
  assert_eq!(to_js_string(&this_expr()), None);
  assert_eq!(to_js_number(&this_expr()), None);
  assert_eq!(to_object(&this_expr()), None);
}

#[test]
fn a_conversion_method_written_as_a_method_or_an_accessor_has_no_coercion() {
  assert_eq!(
    to_js_string(&object_expr(vec![method_prop("toString")])),
    None
  );
  assert_eq!(
    to_js_string(&object_expr(vec![getter_prop("toString")])),
    None
  );
  assert_eq!(
    to_js_string(&object_expr(vec![setter_prop("toString")])),
    None
  );
}

#[test]
fn a_conversion_arrow_the_crate_cannot_read_has_no_coercion() {
  let parameterised = object_expr(vec![key_value_prop(
    ident_key("toString"),
    parameterised_arrow(str_expr("red")),
  )]);

  assert_eq!(to_js_string(&parameterised), None);

  let block_bodied = object_expr(vec![key_value_prop(
    ident_key("toString"),
    block_bodied_arrow(),
  )]);

  assert_eq!(to_js_string(&block_bodied), None);
}

#[test]
fn a_shorthand_or_assignment_property_names_a_method_the_same_way() {
  assert_eq!(
    to_js_string(&object_expr(vec![shorthand_prop("toString")])),
    None
  );
  // SWC's `Prop::Assign` (`{ toString = 'red' }`) only parses as a pattern in oxc, so it has no
  // object-expression case here.
  assert_eq!(
    to_js_string(&object_expr(vec![shorthand_prop("a")])).as_deref(),
    Some(OBJECT_TO_STRING)
  );
}

#[test]
fn a_key_that_is_not_a_name_is_not_a_conversion_method() {
  let numeric = object_expr(vec![key_value_prop(Key::Num(1.0), str_expr("a"))]);

  assert_eq!(to_js_string(&numeric).as_deref(), Some(OBJECT_TO_STRING));

  let big_int_key = object_expr(vec![key_value_prop(Key::BigInt(1), str_expr("a"))]);

  assert_eq!(
    to_js_string(&big_int_key).as_deref(),
    Some(OBJECT_TO_STRING)
  );
}

fn void_expr(operand: E) -> E {
  Expr::new_unary_expression(SPAN, UnaryOperator::Void, operand, b())
}

#[test]
fn a_primitive_that_is_not_on_that_list_is_truthy() {
  assert_eq!(to_js_boolean(&str_expr("0")), Some(true));
  assert_eq!(to_js_boolean(&str_expr("false")), Some(true));
  assert_eq!(to_js_boolean(&num_expr(-1.0)), Some(true));
  assert_eq!(to_js_boolean(&num_expr(f64::INFINITY)), Some(true));
  assert_eq!(to_js_boolean(&bool_expr(true)), Some(true));
  assert_eq!(to_js_boolean(&ident_expr("Infinity")), Some(true));
}

#[test]
fn the_two_spellings_of_a_value_agree_on_its_boolean_and_its_nullishness() {
  for expr in [void_expr(num_expr(0.0)), ident_expr("undefined")] {
    assert_eq!(to_js_boolean(&expr), Some(false));
    assert!(is_nullish(&expr));
  }

  for expr in [num_expr(f64::NAN), ident_expr("NaN")] {
    assert_eq!(to_js_boolean(&expr), Some(false));
    assert!(!is_nullish(&expr));
  }
}

#[test]
fn zero_is_the_only_falsy_big_integer() {
  assert_eq!(to_js_boolean(&big_int_expr(0)), Some(false));
  assert_eq!(to_js_boolean(&big_int_expr(1)), Some(true));
  assert_eq!(to_js_boolean(&big_int_expr(-1)), Some(true));
}

#[test]
fn every_object_is_truthy_however_empty_it_is() {
  assert_eq!(to_js_boolean(&empty_object_expr()), Some(true));
  assert_eq!(to_js_boolean(&array_expr(vec![])), Some(true));
  assert_eq!(to_js_boolean(&regex_expr("", "")), Some(true));
  assert_eq!(to_js_boolean(&arrow_expr()), Some(true));
}

#[test]
fn a_value_of_no_readable_kind_has_no_boolean() {
  assert_eq!(to_js_boolean(&ident_expr("someBinding")), None);
  assert_eq!(to_js_boolean(&this_expr()), None);
}

#[test]
fn to_js_primitive_reads_every_primitive_spelling() {
  assert!(matches!(
    to_js_primitive(&str_expr("a")),
    Some(Primitive::String(_))
  ));
  assert!(matches!(
    to_js_primitive(&num_expr(1.0)),
    Some(Primitive::Number(value)) if value == 1.0
  ));
  assert!(matches!(
    to_js_primitive(&bool_expr(true)),
    Some(Primitive::Boolean(true))
  ));
  assert!(matches!(
    to_js_primitive(&null_expr()),
    Some(Primitive::Null)
  ));
  assert!(matches!(
    to_js_primitive(&ident_expr("undefined")),
    Some(Primitive::Undefined)
  ));
  assert!(matches!(
    to_js_primitive(&ident_expr("NaN")),
    Some(Primitive::Number(value)) if value.is_nan()
  ));
  assert!(matches!(
    to_js_primitive(&ident_expr("Infinity")),
    Some(Primitive::Number(value)) if value.is_infinite()
  ));
  assert!(matches!(
    to_js_primitive(&void_expr(num_expr(1.0))),
    Some(Primitive::Undefined)
  ));
}

// Node oracle: `node -e "console.log(a === b)"`.
#[test]
fn strict_equals_compares_the_type_before_the_value() {
  let cases: [(E, E, bool); 12] = [
    (num_expr(1.0), num_expr(1.0), true),
    (num_expr(1.0), num_expr(2.0), false),
    (num_expr(0.0), num_expr(-0.0), true),
    (ident_expr("NaN"), ident_expr("NaN"), false),
    (str_expr("a"), str_expr("a"), true),
    (str_expr("a"), str_expr("b"), false),
    (bool_expr(true), bool_expr(true), true),
    (null_expr(), null_expr(), true),
    (ident_expr("undefined"), ident_expr("undefined"), true),
    (num_expr(1.0), str_expr("1"), false),
    (null_expr(), ident_expr("undefined"), false),
    (bool_expr(true), num_expr(1.0), false),
  ];

  for (left, right, expected) in cases {
    let (left_value, right_value) = primitive_pair(&left, &right);

    assert_eq!(
      strict_equals(&left_value, &right_value),
      expected,
      "{:?} === {:?}",
      left,
      right
    );
  }
}

// Node oracle: `node -e "console.log(a == b)"`.
#[test]
fn loose_equals_applies_the_three_coercions_and_no_others() {
  let cases: [(E, E, bool); 14] = [
    (num_expr(1.0), str_expr("1"), true),
    (str_expr("1"), num_expr(1.0), true),
    (num_expr(1.0), str_expr("1px"), false),
    (num_expr(0.0), str_expr(""), true),
    (num_expr(0.0), str_expr("  "), true),
    (bool_expr(true), num_expr(1.0), true),
    (num_expr(0.0), bool_expr(false), true),
    (bool_expr(true), str_expr("1"), true),
    (null_expr(), ident_expr("undefined"), true),
    (null_expr(), num_expr(0.0), false),
    (ident_expr("undefined"), str_expr(""), false),
    (null_expr(), bool_expr(false), false),
    (str_expr("a"), str_expr("a"), true),
    (ident_expr("NaN"), ident_expr("NaN"), false),
  ];

  for (left, right, expected) in cases {
    let (left_value, right_value) = primitive_pair(&left, &right);

    assert_eq!(
      loose_equals(&left_value, &right_value),
      expected,
      "{:?} == {:?}",
      left,
      right
    );
  }
}

#[test]
fn two_lone_surrogates_are_not_the_same_string() {
  let high = lone_surrogate_expr(0xD83D);
  let low = lone_surrogate_expr(0xDE00);

  let (high_value, low_value) = primitive_pair(&high, &low);
  assert!(!strict_equals(&high_value, &low_value));
  assert!(!loose_equals(&high_value, &low_value));

  let same_high = lone_surrogate_expr(0xD83D);
  let (high_value, same) = primitive_pair(&high, &same_high);
  assert!(strict_equals(&high_value, &same));

  let zero_expr = num_expr(0.0);
  let (high_value, zero) = primitive_pair(&high, &zero_expr);
  assert!(!loose_equals(&high_value, &zero));
}

// Node oracle: `node -e "console.log(a < b)"`.
#[test]
fn js_less_than_orders_two_strings_by_code_unit_and_everything_else_by_number() {
  let cases: [(E, E, bool); 12] = [
    (str_expr("10"), str_expr("9"), true),
    (str_expr("2"), str_expr("10"), false),
    (str_expr("a"), str_expr("b"), true),
    (str_expr(""), str_expr("a"), true),
    (str_expr("a"), str_expr(""), false),
    (str_expr("10"), num_expr(9.0), false),
    (num_expr(9.0), str_expr("10"), true),
    (null_expr(), num_expr(1.0), true),
    (num_expr(1.0), null_expr(), false),
    (bool_expr(false), num_expr(1.0), true),
    (num_expr(1.0), bool_expr(true), false),
    (num_expr(0.0), num_expr(-0.0), false),
  ];

  for (left, right, expected) in cases {
    let (left_value, right_value) = primitive_pair(&left, &right);

    assert_eq!(
      js_less_than(&left_value, &right_value),
      Some(Some(expected)),
      "{:?} < {:?}",
      left,
      right
    );
  }
}

#[test]
fn to_js_default_primitive_prefers_an_own_value_of() {
  let both = object_expr(vec![
    key_value_prop(ident_key("valueOf"), returning_arrow(num_expr(2.0))),
    key_value_prop(ident_key("toString"), returning_arrow(str_expr("9"))),
  ]);

  assert_eq!(
    to_js_default_primitive(&both)
      .and_then(to_js_string)
      .as_deref(),
    Some("2")
  );

  let to_string_only = object_expr(vec![key_value_prop(
    ident_key("toString"),
    returning_arrow(str_expr("5")),
  )]);

  assert_eq!(
    to_js_default_primitive(&to_string_only)
      .and_then(to_js_string)
      .as_deref(),
    Some("5")
  );
}

#[test]
fn to_js_default_primitive_leaves_the_default_pair_to_the_string_path() {
  assert!(to_js_default_primitive(&object_expr(vec![])).is_none());

  let answers_an_object = object_expr(vec![key_value_prop(
    ident_key("valueOf"),
    returning_arrow(object_expr(vec![])),
  )]);

  assert!(to_js_default_primitive(&answers_an_object).is_none());
}

#[track_caller]
fn primitive_pair<'a>(left: &'a E, right: &'a E) -> (Primitive<'static>, Primitive<'static>) {
  match (to_js_primitive(left), to_js_primitive(right)) {
    (Some(left), Some(right)) => (left, right),
    _ => panic!("both sides of a case have to be primitives"),
  }
}

/// A string literal containing one lone surrogate.
fn lone_surrogate_expr(code_unit: u16) -> E {
  stylex_oxc_ast::testing::parse_expr(&format!("'\\u{code_unit:04X}'"))
}

#[test]
fn a_streamed_join_writes_what_the_collected_one_answered() {
  let cases: &[(E, &str)] = &[
    (array_expr(vec![]), ""),
    (array_expr(vec![Some(str_expr("a"))]), "a"),
    (
      array_expr(vec![Some(str_expr("a")), Some(str_expr("b"))]),
      "a,b",
    ),
    (
      array_expr(vec![Some(null_expr()), Some(ident_expr("undefined"))]),
      ",",
    ),
    (array_expr(vec![None, Some(str_expr("a")), None]), ",a,"),
    (
      array_expr(vec![
        Some(array_expr(vec![Some(str_expr("a")), Some(str_expr("b"))])),
        Some(str_expr("c")),
      ]),
      "a,b,c",
    ),
    (
      array_expr(vec![Some(num_expr(1.0)), Some(bool_expr(true))]),
      "1,true",
    ),
  ];

  for (expr, expected) in cases {
    let mut streamed = String::new();

    assert!(
      write_js_string_of(expr, FunctionForm::Refuse, &mut streamed).is_ok(),
      "expected `{:?}` to have a string",
      expr
    );
    assert_eq!(streamed, *expected);
    assert_eq!(to_js_string(expr).as_deref(), Some(*expected));
  }
}

#[test]
fn every_character_a_numeric_literal_holds_is_admitted() {
  let literals = [
    "0",
    "9",
    "0x1234567890abcdefABCDEF",
    "0X1F",
    "0o17",
    "0O7",
    "0b01",
    "0B1",
    "1.5",
    "+1",
    "-1",
    "1e10",
    "1E-10",
    "Infinity",
    "-Infinity",
    " \t\n\r\u{000B}\u{000C}\u{00A0}\u{FEFF}1 ",
  ];

  for literal in literals {
    for character in literal.chars() {
      assert!(
        can_appear_in_a_number(character),
        "`{}` appears in the numeric literal `{}` and must be admitted",
        character,
        literal
      );
    }
  }
}

#[test]
fn a_big_integer_has_no_number_where_it_is_read_as_one() {
  let returning = |method: &'static str| {
    object_expr(vec![key_value_prop(
      ident_key(method),
      returning_arrow(big_int_expr(2)),
    )])
  };

  for expr in [big_int_expr(2), returning("valueOf"), returning("toString")] {
    assert_eq!(to_js_number(&expr), None, "{expr:?}");
  }

  assert_eq!(to_js_string(&big_int_expr(2)).as_deref(), Some("2"));
}

#[test]
fn a_conversion_method_held_by_a_name_has_no_coercion() {
  let held =
    |name: &'static str| object_expr(vec![key_value_prop(ident_key(name), ident_expr("convert"))]);

  assert_eq!(to_js_number(&held("valueOf")), None);
  assert_eq!(
    to_js_string(&held("valueOf")).as_deref(),
    Some(OBJECT_TO_STRING)
  );
  assert_eq!(to_js_number(&held("toString")), None);
  assert_eq!(to_js_string(&held("toString")), None);
}

// Babel refuses RegExp conversion methods; see coercions.rs::own_conversion_method.
#[test]
fn a_regular_expression_in_a_conversion_method_has_no_coercion() {
  for value in [returning_arrow(regex_expr("a", "")), regex_expr("a", "")] {
    let to_string = object_expr(vec![key_value_prop(ident_key("toString"), dup(&value))]);
    let value_of = object_expr(vec![key_value_prop(ident_key("valueOf"), value)]);

    assert_eq!(to_js_number(&to_string), None);
    assert_eq!(to_js_string(&to_string), None);
    assert_eq!(to_js_number(&value_of), None);
    assert_eq!(to_js_string(&value_of).as_deref(), Some(OBJECT_TO_STRING));
  }
}
