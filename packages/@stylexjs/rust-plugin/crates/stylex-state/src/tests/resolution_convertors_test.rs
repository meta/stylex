use crate::functions::FunctionMap;
use crate::state_writers::fill_state_declarations;
use crate::tests::prelude::{
  builder, expr, ident, make_var_declarator, make_var_declarator_no_init, object_expr, test_state,
};
use stylex_ast::ast::convertors::{create_ident_expr, create_number_expr, create_string_expr};
use stylex_oxc_ast::ast::{Expression, TemplateLiteral};

/// The template literal `code` spells.
fn tpl(code: &str) -> TemplateLiteral<'static> {
  match expr(code) {
    Expression::TemplateLiteral(tpl) => tpl.unbox(),
    other => panic!("the fixture is not a template: {other:?}"),
  }
}

mod convert_ident_to_expr_tests {
  use super::*;
  use crate::resolution::convertors::convert_ident_to_expr;

  #[test]
  fn resolves_ident_to_number_expr() {
    let mut state = test_state();
    let fns = FunctionMap::default();

    let decl = make_var_declarator("myNum", create_number_expr(builder(), 42.0));
    fill_state_declarations(&mut state, &decl);

    let ident = ident("myNum");

    let result = convert_ident_to_expr(&ident, &mut state, &fns);
    match result {
      Expression::NumericLiteral(n) => assert_eq!(n.value, 42.0),
      _ => panic!("Expected number literal"),
    }
  }
}

mod handle_tpl_to_expression_tests {
  use super::*;
  use crate::resolution::convertors::handle_tpl_to_expression;

  #[test]
  fn non_ident_expressions_unchanged() {
    let mut state = test_state();
    let fns = FunctionMap::default();

    let tpl = tpl("`val: ${42}`");

    let result = handle_tpl_to_expression(&tpl, &mut state, &fns);
    match result {
      Expression::TemplateLiteral(result_tpl) => match &result_tpl.expressions[0] {
        Expression::NumericLiteral(n) => assert_eq!(n.value, 42.0),
        _ => panic!("Expected numeric literal unchanged"),
      },
      _ => panic!("Expected Tpl expression"),
    }
  }
}

mod convert_expr_to_str_tests {
  use super::*;
  use crate::resolution::convertors::convert_expr_to_str;

  #[test]
  fn unbound_ident_returns_none() {
    let mut state = test_state();
    let fns = FunctionMap::default();
    let expr = create_ident_expr(builder(), "undefined");
    assert_eq!(convert_expr_to_str(&expr, &mut state, &fns), None);
  }

  #[test]
  fn ident_bound_to_a_non_string_returns_none() {
    let mut state = test_state();
    let fns = FunctionMap::default();
    let decl = make_var_declarator("shape", object_expr());
    fill_state_declarations(&mut state, &decl);
    let expr = create_ident_expr(builder(), "shape");
    assert_eq!(convert_expr_to_str(&expr, &mut state, &fns), None);
  }
}

mod handle_tpl_to_expression_extended_tests {
  use super::*;
  use crate::resolution::convertors::handle_tpl_to_expression;

  #[test]
  fn replaces_ident_with_var_decl_init_extended() {
    let mut state = test_state();
    let fns = FunctionMap::default();
    let decl = make_var_declarator("val", create_number_expr(builder(), 42.0));
    fill_state_declarations(&mut state, &decl);

    let tpl = tpl("`prefix ${val} suffix`");
    let result = handle_tpl_to_expression(&tpl, &mut state, &fns);
    assert!(matches!(result, Expression::TemplateLiteral(_)));
  }
}

mod convert_ident_to_expr_extended_tests {
  use super::*;
  use crate::resolution::convertors::convert_ident_to_expr;

  #[test]
  #[should_panic]
  fn panics_for_undeclared_ident_convert() {
    let mut state = test_state();
    let fns = FunctionMap::default();
    let ident = ident("missing");
    convert_ident_to_expr(&ident, &mut state, &fns);
  }
}

mod convert_expr_to_str_non_string_tests {}

mod convert_expr_to_str_ident_chain_tests {
  use super::*;
  use crate::resolution::convertors::convert_expr_to_str;

  #[test]
  fn ident_resolves_through_chain_to_string() {
    let mut state = test_state();
    let fns = FunctionMap::default();

    let inner_decl = make_var_declarator("inner", create_string_expr(builder(), "red"));
    fill_state_declarations(&mut state, &inner_decl);

    let outer_decl = make_var_declarator("outer", create_ident_expr(builder(), "inner"));
    fill_state_declarations(&mut state, &outer_decl);

    let expr = create_ident_expr(builder(), "outer");
    let result = convert_expr_to_str(&expr, &mut state, &fns);
    assert_eq!(result, Some("red".to_string()));
  }
}

mod handle_tpl_to_expression_no_init_tests {
  use super::*;
  use crate::resolution::convertors::handle_tpl_to_expression;

  fn tpl_of(ident: &str) -> TemplateLiteral<'static> {
    tpl(&format!("`pre ${{{ident}}} post`"))
  }

  #[test]
  #[should_panic]
  fn refuses_a_declaration_without_an_initializer() {
    let mut state = test_state();
    let fns = FunctionMap::default();

    fill_state_declarations(&mut state, &make_var_declarator_no_init("bare"));

    handle_tpl_to_expression(&tpl_of("bare"), &mut state, &fns);
  }

  #[test]
  fn leaves_an_identifier_no_declaration_binds_in_place() {
    let mut state = test_state();
    let fns = FunctionMap::default();

    let result = handle_tpl_to_expression(&tpl_of("unbound"), &mut state, &fns);

    match result {
      Expression::TemplateLiteral(result_tpl) => match &result_tpl.expressions[0] {
        Expression::Identifier(ident) => assert_eq!(ident.name.as_str(), "unbound"),
        _ => panic!("Expected the identifier to stay in place"),
      },
      _ => panic!("Expected Tpl expression"),
    }
  }
}

mod convert_lit_to_raw_value_tests {}
