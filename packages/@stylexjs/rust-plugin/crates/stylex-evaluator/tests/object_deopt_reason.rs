use stylex_evaluator::evaluate;
use stylex_oxc_ast::{
  ast::Expression,
  testing::{es_jsx, parse_expr_in, test_allocator},
};
use stylex_state::{functions::FunctionMap, state_manager::StateManager};
use stylex_structures::stylex_options::StyleXOptions;
#[test]
fn object_property_deopt_preserves_bare_reason_and_original_identifier_span() {
  let source = "({color:missing})";
  let allocator = test_allocator();
  let expr = parse_expr_in(allocator, source, es_jsx());
  let result = evaluate::evaluate(
    &expr,
    &mut StateManager::new(allocator, StyleXOptions::default()),
    &FunctionMap::default(),
  );
  assert!(!result.confident);
  let reason = match result.reason {
    Some(reason) => reason,
    None => panic!("missing reason"),
  };
  assert!(
    reason.starts_with("Referenced constant is not defined."),
    "{reason}"
  );
  assert!(!reason.contains("color >"), "{reason}");
  let fault = match result.deopt {
    Some(Expression::Identifier(id)) => id,
    value => panic!("wrong fault node: {value:?}"),
  };
  assert_eq!(fault.name.as_str(), "missing");
  // Offsets are relative to the start of the source.
  assert_eq!(fault.span.start, 8);
  assert_eq!(fault.span.end, 15);
}
