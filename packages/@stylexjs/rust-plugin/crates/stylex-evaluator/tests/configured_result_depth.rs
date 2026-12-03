use stylex_evaluator::{evaluate, evaluate_result::EvaluateResult};
use stylex_oxc_ast::{
  ast::Expression,
  testing::{es_jsx, parse_expr_in, test_allocator},
};
use stylex_state::{functions::FunctionMap, state_manager::StateManager};
use stylex_structures::stylex_options::StyleXOptions;
fn fold(source: &str, depth: usize) -> Box<EvaluateResult<'static>> {
  let allocator = test_allocator();
  let expression = parse_expr_in(allocator, source, es_jsx());
  let mut options = StyleXOptions::default();
  options.core.max_evaluation_depth = depth;
  evaluate::evaluate(
    &expression,
    &mut StateManager::new(allocator, options),
    &FunctionMap::default(),
  )
}
fn nest(levels: usize) -> String {
  format!("'x'.repeat({levels}).split('').reduce((a,c)=>[a],[])")
}
#[test]
fn generated_result_depth_honours_the_configured_ceiling_and_absolute_cap() {
  let deep_join = format!("{}'x'{}.join('')", "[".repeat(40), "]".repeat(40));
  let joined = fold(&deep_join, 200);
  assert!(
    joined.confident,
    "configured data renderer must fold40 levels: {:?}",
    joined.reason
  );
  assert!(
    matches!(joined.value.as_ref().and_then(|value|value.as_expr()),Some(Expression::StringLiteral(value)) if value.value.as_str()==Some("x"))
  );
  let raised = fold(&nest(40), 200);
  assert!(
    raised.confident,
    "raised data depth must fold: {:?}",
    raised.reason
  );
  let Some(stylex_state::evaluate_result_value::EvaluateResultValue::NativeArray(values)) =
    raised.value.as_ref()
  else {
    panic!("unexpected nested result {:?}", raised.value);
  };
  let mut depth = 1usize;
  let mut current = values.as_ref();
  while !current.is_empty() {
    assert_eq!(current.len(), 1);
    let stylex_js::native::Value::Array(next) = &current[0] else {
      panic!("nested array was flattened")
    };
    depth += 1;
    current = next.as_ref();
  }
  assert_eq!(depth, 41, "forty reduce wraps must retain all nesting");

  let shallow = fold(&nest(40), 32);
  assert!(!shallow.confident);
  assert!(
    shallow
      .reason
      .as_deref()
      .is_some_and(|reason| reason.contains("At most 32 levels")),
    "{:?}",
    shallow.reason
  );
  let too_deep = fold(&nest(400), 200);
  assert!(!too_deep.confident);
  assert!(
    too_deep
      .reason
      .as_deref()
      .is_some_and(|reason| reason.contains("At most 200 levels")),
    "{:?}",
    too_deep.reason
  );
  let capped = fold(&nest(300), 512);
  assert!(!capped.confident);
  assert!(
    capped
      .reason
      .as_deref()
      .is_some_and(|reason| reason.contains("At most 256 levels")),
    "{:?}",
    capped.reason
  );
}
