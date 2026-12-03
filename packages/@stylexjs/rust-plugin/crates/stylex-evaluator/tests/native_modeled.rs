use std::rc::Rc;
use stylex_evaluator::{evaluate, evaluate_result::EvaluateResult};
use stylex_oxc_ast::{
  ast::Expression,
  testing::{es_jsx, parse_expr_in, test_allocator},
};
use stylex_state::{functions::FunctionMap, state_manager::StateManager};
use stylex_structures::stylex_options::StyleXOptions;
fn fold(source: &str) -> Box<EvaluateResult<'static>> {
  let allocator = test_allocator();
  let expression = parse_expr_in(allocator, source, es_jsx());
  evaluate::evaluate(
    &expression,
    &mut StateManager::new(allocator, StyleXOptions::default()),
    &FunctionMap::default(),
  )
}
#[test]
fn modeled_native_calls_and_utf16_work_without_boa() {
  for (source, expected) in [
    ("'😀'[0].charCodeAt(0)", 55357.0),
    ("({... '😀'})[0].charCodeAt(0)", 55357.0),
    ("'😀'.charCodeAt(0)", 55357.0),
    ("'\\uD800'.charCodeAt(0)", 55296.0),
    ("Math.max(1,2,3)", 3.0),
    ("Number(' 0x10 ')", 16.0),
  ] {
    let result = fold(source);
    assert!(result.confident, "{source}: {:?}", result.reason);
    let Some(value) = result.value else {
      panic!("no value");
    };
    let Some(Expression::NumericLiteral(number)) = value.as_expr() else {
      panic!("{value:?}");
    };
    assert_eq!(number.value, expected, "{source}");
  }
}
#[test]
fn memo_keys_include_the_actual_injected_binding_instance() {
  use stylex_ast::ast::convertors::{create_ident_expr, create_number_expr};
  use stylex_oxc_ast::AstBuilder;
  use stylex_state::functions::{FunctionConfig, FunctionConfigType, FunctionType};
  let allocator = test_allocator();
  let b = AstBuilder::new(allocator);
  let expr = create_ident_expr(&b, "value");
  let mut traversal = StateManager::new(allocator, StyleXOptions::default());
  for expected in [1.0, 2.0] {
    let mut functions = FunctionMap::default();
    functions.identifiers.insert(
      "value".into(),
      Box::new(FunctionConfigType::Regular(FunctionConfig {
        takes_path: false,
        fn_ptr: FunctionType::Mapper(Rc::new(move || {
          create_number_expr(&AstBuilder::new(allocator), expected)
        })),
      })),
    );
    let result = evaluate::evaluate(&expr, &mut traversal, &functions);
    assert!(result.confident);
    let Some(value) = result.value else { panic!() };
    let Some(Expression::NumericLiteral(number)) = value.as_expr() else {
      panic!("{value:?}")
    };
    assert_eq!(
      number.value, expected,
      "an earlier function-map value must not answer this new lexical binding"
    );
  }
}
#[test]
fn callback_parameter_values_do_not_share_stale_results() {
  let result = fold("[1,2,3].map(x=>x*2).join(',')");
  assert!(result.confident, "{:?}", result.reason);
  let Some(value) = result.value else { panic!() };
  let Some(Expression::StringLiteral(text)) = value.as_expr() else {
    panic!("{value:?}")
  };
  assert_eq!(text.value.as_str(), Some("2,4,6"));
}
