use super::scaffolding::parse_expr;
use crate::state::EvaluationState;
use stylex_ast::ast::convertors::{
  convert_concat_to_tpl_expr, convert_key_value_to_str, create_number_expr, create_string_expr,
};
use stylex_ast::ast::factories::{
  create_binding_ident, create_ident, create_object_expression, create_var_declarator,
};
use stylex_oxc_ast::{
  AstBuilder,
  ast::{
    BinaryExpression, Expression, IdentifierReference, TemplateLiteral, UnaryExpression,
    VariableDeclarator,
  },
  testing::test_allocator,
};
use stylex_state::state_writers::fill_state_declarations;
use stylex_state::{functions::FunctionMap, state_manager::StateManager};
use stylex_structures::stylex_options::StyleXOptions;

/// A builder over a fresh leaked arena.
fn builder() -> AstBuilder<'static> {
  AstBuilder::new(test_allocator())
}

/// A fresh evaluation state, module state and empty function map.
fn states() -> (
  EvaluationState<'static>,
  StateManager<'static>,
  FunctionMap<'static>,
) {
  let allocator = test_allocator();

  (
    EvaluationState::new(allocator),
    StateManager::new(allocator, StyleXOptions::default()),
    FunctionMap::default(),
  )
}

/// Registers a source declaration in the module's declaration table.
fn make_var_declarator(name: &str, init: Expression<'static>) -> VariableDeclarator<'static> {
  let b = builder();
  create_var_declarator(&b, create_binding_ident(&b, name), init)
}

/// An unbound identifier reference, like SWC's `Ident` with an empty context.
fn ident(name: &str) -> IdentifierReference<'static> {
  create_ident(&builder(), name)
}

fn template(source: &str) -> TemplateLiteral<'static> {
  match parse_expr(source) {
    Expression::TemplateLiteral(tpl) => tpl.unbox(),
    other => panic!(
      "expected `{}` to parse as a template, got {:?}",
      source, other
    ),
  }
}

fn unary_of(source: &str) -> UnaryExpression<'static> {
  match parse_expr(source) {
    Expression::UnaryExpression(unary) => unary.unbox(),
    other => panic!(
      "expected `{}` to parse as a unary expression, got {:?}",
      source, other
    ),
  }
}

fn binary_of(source: &str) -> BinaryExpression<'static> {
  match parse_expr(source) {
    Expression::BinaryExpression(bin) => bin.unbox(),
    other => panic!(
      "expected `{}` to parse as a binary expression, got {:?}",
      source, other
    ),
  }
}

#[test]
fn test_convert_concat_to_tpl_expr_multiple_args() {
  let expr = parse_expr("'prefix'.concat(var1, var2, var3)");
  let result = convert_concat_to_tpl_expr(&builder(), expr);

  match result {
    Expression::TemplateLiteral(tpl) => {
      assert_eq!(tpl.quasis.len(), 4, "Should have 4 quasis");
      assert_eq!(tpl.expressions.len(), 3, "Should have 3 expressions");
      assert_eq!(
        tpl.quasis[0]
          .value
          .cooked
          .as_ref()
          .and_then(|cooked| cooked.as_str())
          .expect("Failed to get cooked value"),
        "prefix",
        "First quasi should be 'prefix'"
      );
      assert!(tpl.quasis[3].tail, "Last quasi should have tail=true");
    },
    _ => panic!("Expected Expression::TemplateLiteral"),
  }
}

#[test]
fn test_convert_concat_to_tpl_expr_with_spread() {
  let expr = parse_expr("'prefix'.concat(...args)");
  let result = convert_concat_to_tpl_expr(&builder(), expr);

  match result {
    Expression::TemplateLiteral(tpl) => {
      assert_eq!(
        tpl.quasis.len(),
        1,
        "Should have 1 quasi (spread args are skipped)"
      );
      assert_eq!(
        tpl.expressions.len(),
        0,
        "Should have 0 expressions (spread args are skipped)"
      );
    },
    _ => panic!("Expected Expression::TemplateLiteral"),
  }
}

mod convert_unary_to_num_tests {
  use super::*;
  use crate::convertors::convert_unary_to_num;

  #[test]
  fn plus_preserves_value() {
    let unary = unary_of("+7");
    let (mut state, mut traversal_state, fns) = states();
    let result = convert_unary_to_num(&unary, &mut state, &mut traversal_state, &fns);
    assert_eq!(result, 7.0);
  }

  #[test]
  #[should_panic(expected = "Union operation 'UnaryExpression' is invalid")]
  fn unsupported_op_panics() {
    let unary = unary_of("typeof 5");
    let (mut state, mut traversal_state, fns) = states();
    convert_unary_to_num(&unary, &mut state, &mut traversal_state, &fns);
  }
}

mod convert_key_value_to_str_tests {}

mod expr_tpl_to_string_tests {
  use super::*;
  use crate::convertors::expr_tpl_to_string;
  use stylex_ast::ast::convertors::create_bool_expr;

  #[test]
  fn template_with_ident_expression() {
    let (mut state, mut traversal_state, fns) = states();

    let decl = make_var_declarator("size", create_string_expr(&builder(), "16px"));
    fill_state_declarations(&mut traversal_state, &decl);

    let tpl = template("`font-size: ${size}`");

    let result = expr_tpl_to_string(&tpl, &mut state, &mut traversal_state, &fns);
    assert_eq!(result, "font-size: 16px");
  }

  #[test]
  #[should_panic(expected = "A style value can only contain an array, string or number.")]
  fn panics_for_an_ident_bound_to_a_literal_with_no_string_form() {
    let (mut state, mut traversal_state, fns) = states();

    let decl = make_var_declarator("flag", create_bool_expr(&builder(), true));

    fill_state_declarations(&mut traversal_state, &decl);

    let tpl = template("`is ${flag}`");

    expr_tpl_to_string(&tpl, &mut state, &mut traversal_state, &fns);
  }
}

mod ident_to_number_tests {}

mod expr_to_num_tests {
  use super::*;
  use crate::convertors::expr_to_num;

  #[test]
  fn ident_resolves_to_number() {
    let (mut state, mut traversal_state, fns) = states();

    let decl = make_var_declarator("val", create_number_expr(&builder(), 99.0));
    fill_state_declarations(&mut traversal_state, &decl);

    let expr = parse_expr("val");
    let result = expr_to_num(&expr, &mut state, &mut traversal_state, &fns).unwrap();
    assert_eq!(result, 99.0);
  }

  #[test]
  fn unary_minus_number() {
    let (mut state, mut traversal_state, fns) = states();
    let expr = parse_expr("-5");
    let result = expr_to_num(&expr, &mut state, &mut traversal_state, &fns).unwrap();
    assert_eq!(result, -5.0);
  }

  #[test]
  fn bin_expr_addition() {
    let (mut state, mut traversal_state, fns) = states();
    let expr = parse_expr("3 + 4");
    let result = expr_to_num(&expr, &mut state, &mut traversal_state, &fns).unwrap();
    assert_eq!(result, 7.0);
  }
}

mod convert_key_value_to_str_bigint_tests {}

mod ident_to_number_extended_tests {
  use super::*;
  use crate::convertors::ident_to_number;

  #[test]
  fn resolves_ident_declared_as_a_comparison() {
    for (source, expected) in [("1 < 2", 1.0), ("1 >= 2", 0.0)] {
      let (mut state, mut traversal_state, fns) = states();
      let decl = make_var_declarator("flag", parse_expr(source));
      fill_state_declarations(&mut traversal_state, &decl);

      assert_eq!(
        ident_to_number(&ident("flag"), &mut state, &mut traversal_state, &fns),
        expected,
        "a binding declared as `{source}` reads as {expected}"
      );
    }
  }

  #[test]
  fn resolves_ident_with_unary_expr_decl() {
    let (mut state, mut traversal_state, fns) = states();
    let decl = make_var_declarator("neg", parse_expr("-5"));
    fill_state_declarations(&mut traversal_state, &decl);
    let result = ident_to_number(&ident("neg"), &mut state, &mut traversal_state, &fns);
    assert_eq!(result, -5.0);
  }

  #[test]
  #[should_panic(expected = "is not declared")]
  fn panics_for_undeclared_ident() {
    let (mut state, mut traversal_state, fns) = states();
    ident_to_number(&ident("missing"), &mut state, &mut traversal_state, &fns);
  }

  #[test]
  #[should_panic(expected = "Value is not a number: hello")]
  fn panics_for_non_number_decl() {
    let (mut state, mut traversal_state, fns) = states();
    let decl = make_var_declarator("s", create_string_expr(&builder(), "hello"));
    fill_state_declarations(&mut traversal_state, &decl);
    ident_to_number(&ident("s"), &mut state, &mut traversal_state, &fns);
  }
}

mod expr_tpl_to_string_extended_tests {
  use super::*;
  use crate::convertors::expr_tpl_to_string;

  #[test]
  fn template_with_bin_expr() {
    let (mut state, mut traversal_state, fns) = states();
    let tpl = template("`result: ${3 + 4}px`");
    let result = expr_tpl_to_string(&tpl, &mut state, &mut traversal_state, &fns);
    assert_eq!(result, "result: 7px");
  }

  #[test]
  fn template_with_number_literal() {
    let (mut state, mut traversal_state, fns) = states();
    let tpl = template("`${42}px`");
    let result = expr_tpl_to_string(&tpl, &mut state, &mut traversal_state, &fns);
    assert_eq!(result, "42px");
  }
}

mod transform_bin_expr_to_number_tests {}

mod expr_to_num_unsupported_tests {}

mod convert_key_value_to_str_panic_tests {
  use super::*;
  use stylex_oxc_ast::ast::ObjectPropertyKind;

  #[test]
  #[should_panic(expected = "Computed key is not a literal")]
  fn panics_for_computed_non_literal_key() {
    let object = match parse_expr("({ [dynamic]: 0 })") {
      Expression::ParenthesizedExpression(paren) => paren.unbox().expression,
      other => other,
    };
    let Expression::ObjectExpression(object) = object else {
      panic!("expected an object literal");
    };
    let Some(ObjectPropertyKind::ObjectProperty(kv)) = object.properties.first() else {
      panic!("expected a key-value property");
    };
    convert_key_value_to_str(kv);
  }
}

mod ident_to_number_edge_tests {
  use super::*;
  use crate::convertors::ident_to_number;

  #[test]
  #[should_panic(expected = "Variable ObjectExpression is not a number")]
  fn panics_for_object_expr_decl() {
    let (mut state, mut traversal_state, fns) = states();
    let obj_expr = create_object_expression(&builder(), vec![]);
    let decl = make_var_declarator("obj", obj_expr);
    fill_state_declarations(&mut traversal_state, &decl);
    ident_to_number(&ident("obj"), &mut state, &mut traversal_state, &fns);
  }
}

mod convert_unary_to_num_error_tests {}

mod refusals {
  use super::*;
  use crate::convertors::{
    convert_unary_to_num, expr_tpl_to_string, ident_to_number, transform_bin_expr_to_number,
  };
  use stylex_oxc_ast::syntax::operator::UnaryOperator;

  /// `` `a${expr}b` ``.
  fn interpolating(source: &str) -> TemplateLiteral<'static> {
    template(&format!("`a${{{}}}b`", source))
  }

  /// A unary expression over `arg` with no parentheses between them, as SWC built it.
  fn unary(op: UnaryOperator, arg: Expression<'static>) -> UnaryExpression<'static> {
    UnaryExpression::new(stylex_oxc_ast::DUMMY_SP, op, arg, &builder())
  }

  fn a_concatenation() -> Expression<'static> {
    parse_expr("'a' + 'b'")
  }

  #[test]
  #[should_panic(expected = "is not a number")]
  fn a_negation_of_something_that_is_not_a_number_stops_the_build() {
    let (mut state, mut traversal_state, fns) = states();

    convert_unary_to_num(
      &unary(UnaryOperator::UnaryNegation, a_concatenation()),
      &mut state,
      &mut traversal_state,
      &fns,
    );
  }

  #[test]
  #[should_panic(expected = "is not a number")]
  fn a_plus_of_something_that_is_not_a_number_stops_the_build() {
    let (mut state, mut traversal_state, fns) = states();

    convert_unary_to_num(
      &unary(UnaryOperator::UnaryPlus, a_concatenation()),
      &mut state,
      &mut traversal_state,
      &fns,
    );
  }

  #[test]
  #[should_panic(expected = "Binary expression is not a number")]
  fn a_name_declared_as_a_concatenation_stops_the_build() {
    let (mut state, mut traversal_state, fns) = states();

    fill_state_declarations(
      &mut traversal_state,
      &make_var_declarator("joined", a_concatenation()),
    );

    ident_to_number(&ident("joined"), &mut state, &mut traversal_state, &fns);
  }

  #[test]
  #[should_panic(expected = "expr_tpl_to_string")]
  fn an_interpolated_name_that_is_not_declared_stops_the_build() {
    let (mut state, mut traversal_state, fns) = states();

    expr_tpl_to_string(
      &interpolating("missing"),
      &mut state,
      &mut traversal_state,
      &fns,
    );
  }

  #[test]
  #[should_panic(expected = "A style value can only contain")]
  fn an_interpolated_name_with_no_string_form_stops_the_build() {
    let (mut state, mut traversal_state, fns) = states();

    fill_state_declarations(
      &mut traversal_state,
      &make_var_declarator("shape", parse_expr("{}")),
    );

    expr_tpl_to_string(
      &interpolating("shape"),
      &mut state,
      &mut traversal_state,
      &fns,
    );
  }

  #[test]
  #[should_panic(expected = "TPL expression")]
  fn an_interpolation_of_an_unread_kind_stops_the_build() {
    let (mut state, mut traversal_state, fns) = states();

    expr_tpl_to_string(&interpolating("{}"), &mut state, &mut traversal_state, &fns);
  }

  #[test]
  #[should_panic(expected = "A style value can only contain")]
  fn an_interpolated_literal_with_no_string_stops_the_build() {
    let (mut state, mut traversal_state, fns) = states();

    expr_tpl_to_string(
      &interpolating("true"),
      &mut state,
      &mut traversal_state,
      &fns,
    );
  }

  #[test]
  #[should_panic(expected = "Left expression is not a number: Identifier")]
  fn a_left_side_that_folds_to_nothing_stops_the_build() {
    let (mut state, mut traversal_state, fns) = states();

    transform_bin_expr_to_number(
      &binary_of("missing + 1"),
      &mut state,
      &mut traversal_state,
      &fns,
    );
  }

  #[test]
  #[should_panic(expected = "Right expression is not a number: Identifier")]
  fn a_right_side_that_folds_to_nothing_stops_the_build() {
    let (mut state, mut traversal_state, fns) = states();

    transform_bin_expr_to_number(
      &binary_of("1 + missing"),
      &mut state,
      &mut traversal_state,
      &fns,
    );
  }
}
