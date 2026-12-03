//! Tests for AST convertor functions that transform between node types.

use stylex_oxc_ast::ast::{Expression, ObjectPropertyKind, Statement};

use super::{builder, expr, first_property, member};
use crate::ast::{convertors::*, factories::*, views::member_prop};

/// The error names the literal kind it could not read.
#[test]
fn convert_lit_to_number_names_the_literal_kind_it_refused() {
  // SWC's `Lit::JSXText` has no oxc expression form, so it is not a case here.
  let cases = [("null", "NullLiteral"), ("/a/", "RegExpLiteral")];

  for (source, kind) in cases {
    let lit = expr(source);
    match convert_lit_to_number(lit) {
      Ok(number) => panic!("expected {source} to refuse, got {number}"),
      Err(error) => assert_eq!(
        error.to_string(),
        format!("Value is not a number: {}", kind),
        "wrong label for {source}"
      ),
    }
  }
}

/// Half of an astral character answers U+FFFD, from both well-formed and lone-surrogate text;
/// `None` means only past the end.
#[test]
fn atom_utf16_char_at_replaces_half_of_a_character() {
  let Expression::StringLiteral(paired) = expr("'\\u{1F600}a'") else {
    panic!("not a string")
  };
  let paired = paired.value;

  assert_eq!(
    atom_utf16_char_at(&paired, 0),
    Some(char::REPLACEMENT_CHARACTER)
  );
  assert_eq!(
    atom_utf16_char_at(&paired, 1),
    Some(char::REPLACEMENT_CHARACTER)
  );
  assert_eq!(atom_utf16_char_at(&paired, 2), Some('a'));

  let Expression::StringLiteral(lone) = expr("'a\\uD83Db'") else {
    panic!("not a string")
  };
  let lone = lone.value;

  assert!(
    lone.as_str().is_none(),
    "expected a string with no UTF-8 form to test against"
  );
  assert_eq!(atom_utf16_length(&lone), 3);
  assert_eq!(atom_utf16_char_at(&lone, 0), Some('a'));
  assert_eq!(
    atom_utf16_char_at(&lone, 1),
    Some(char::REPLACEMENT_CHARACTER)
  );
  assert_eq!(atom_utf16_char_at(&lone, 2), Some('b'));
  assert_eq!(atom_utf16_char_at(&lone, 3), None);
}

#[test]
fn extract_tpl_cooked_value_valid() {
  let Expression::TemplateLiteral(tpl) = expr("`cooked`") else {
    panic!("not a template")
  };
  assert_eq!(extract_tpl_cooked_value(&tpl.quasis[0]), "cooked");
}

#[test]
fn convert_lit_to_string_bigint() {
  assert_eq!(convert_lit_to_string(expr("99n")), Some("99".to_string()));
  assert_eq!(convert_lit_to_string(expr("0x1Fn")), Some("31".to_string()));
}

#[test]
fn extract_str_lit_ref_num_returns_none() {
  let lit = create_number_expr(builder(), 1.0);
  assert!(extract_str_lit_ref(&lit).is_none());
}

#[test]
fn expand_shorthand_prop_converts() {
  let mut prop = stylex_oxc_ast::clone_keep(first_property("({ x })"), builder_alloc());
  assert!(prop.shorthand);
  expand_shorthand_prop(&mut prop);
  assert!(!prop.shorthand);
  assert!(matches!(&prop.value, Expression::Identifier(ident) if ident.name == "x"));
}

fn builder_alloc() -> &'static stylex_oxc_ast::allocator::Allocator {
  stylex_oxc_ast::testing::test_allocator()
}

#[test]
fn convert_member_prop_to_string_bigint() {
  // A computed BigInt key (`obj[123n]`) renders as its decimal digits.
  assert_eq!(
    convert_member_prop_to_string(member_prop(member("obj[123n]"))).as_deref(),
    Some("123")
  );
  assert_eq!(
    convert_member_prop_to_string(member_prop(member("obj[(45n)]"))).as_deref(),
    Some("45")
  );
}

#[test]
fn normalize_expr_handles_deeply_nested_parens_without_recursion() {
  let b = builder();
  let mut expr = create_string_expr(b, "before");
  for _ in 0..16_384 {
    expr = wrap_in_paren(b, expr);
  }

  assert!(matches!(
    normalize_expr(&expr),
    Expression::StringLiteral(_)
  ));
  *normalize_expr_mut(&mut expr) = create_string_expr(b, "after");
  assert!(matches!(normalize_expr(&expr), Expression::StringLiteral(s) if s.value == "after"));
}

#[test]
#[should_panic(expected = "Variable declaration must be initialized")]
fn get_expr_from_var_decl_panics_without_initializer() {
  let program = stylex_oxc_ast::testing::parse_program("let a;", stylex_oxc_ast::testing::es_jsx());
  let program: &'static _ = Box::leak(Box::new(program));
  let Statement::VariableDeclaration(declaration) = &program.body[0] else {
    panic!("not a declaration")
  };
  get_expr_from_var_decl(&declaration.declarations[0]);
}

#[test]
fn concat_calls_become_templates() {
  let b = builder();
  let call = stylex_oxc_ast::clone_keep(expr("'a'.concat(b, c)"), builder_alloc());
  let Expression::TemplateLiteral(tpl) = convert_concat_to_tpl_expr(b, call) else {
    panic!("not converted")
  };
  assert_eq!(tpl.quasis.len(), 3);
  assert_eq!(tpl.expressions.len(), 2);
  assert_eq!(extract_tpl_cooked_value(&tpl.quasis[0]), "a");
  assert!(tpl.quasis[2].tail);

  let untouched = stylex_oxc_ast::clone_keep(expr("x.concat(b)"), builder_alloc());
  assert!(matches!(
    convert_concat_to_tpl_expr(b, untouched),
    Expression::CallExpression(_)
  ));
}

#[test]
fn a_key_is_quoted_only_when_it_cannot_be_an_identifier() {
  for key in ["color", "Color", "_x", "$y", "class", "default", "\u{4f60}"] {
    assert!(!key_needs_quotes(key), "{key} should stay an identifier");
  }
  for key in [
    "--x", "a-b", "1a", "", "let", "static", "await", "eval", "yield", "a b",
  ] {
    assert!(key_needs_quotes(key), "{key} should be quoted");
  }
  let b = builder();
  let ObjectPropertyKind::ObjectProperty(prop) =
    create_key_value_prop(b, "--x", create_null_expr(b))
  else {
    panic!("not a property")
  };
  assert!(matches!(
    prop.key,
    stylex_oxc_ast::ast::PropertyKey::StringLiteral(_)
  ));
}

#[test]
fn a_js_number_is_spelled_as_babel_spells_it() {
  let b = builder();
  assert!(
    matches!(create_js_number_expr(b, f64::NAN), Expression::Identifier(i) if i.name == "NaN")
  );
  assert!(matches!(
    create_js_number_expr(b, f64::INFINITY),
    Expression::Identifier(i) if i.name == "Infinity"
  ));
  assert!(matches!(
    create_js_number_expr(b, -2.0),
    Expression::UnaryExpression(_)
  ));
  let Expression::NumericLiteral(zero) = create_js_number_expr(b, -0.0) else {
    panic!("not a number")
  };
  assert_eq!(zero.raw.map(|raw| raw.as_str()), Some("0"));
}

// is_js_undefined
