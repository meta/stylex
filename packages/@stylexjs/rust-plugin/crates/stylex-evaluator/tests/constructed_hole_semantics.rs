use stylex_evaluator::{evaluate, evaluate_result::EvaluateResult};
use stylex_oxc_ast::{
  ast::{ArrayExpressionElement, Expression},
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
fn constructed_holes_join_without_becoming_textual_undefined() {
  // Get returns undefined for holes; array join treats absent slots as empty text.
  for (source, expected) in [
    ("Array(3).join(',')", ",,"),
    ("Array(3).toString()", ",,"),
    ("String(Array(3))", ",,"),
    ("Array(3).map(()=>missing).join('-')", "--"),
    ("[...Array(3)].map(()=>1).join(',')", "1,1,1"),
    ("Array(3).concat([1]).join(',')", ",,,1"),
  ] {
    let result = fold(source);
    assert!(result.confident, "{source}: {:?}", result.reason);
    match result.value.as_ref().and_then(|value| value.as_expr()) {
      Some(Expression::StringLiteral(value)) => {
        assert_eq!(value.value.as_str(), Some(expected), "{source}")
      },
      value => panic!("{source}: {value:?}"),
    }
  }
}
#[test]
fn copying_and_iterating_choose_absence_or_get_exactly() {
  // map/slice/concat preserve holes; spread and change-by-copy perform Get and create own undefined entries.
  for (source, expected) in [
    ("Array(3).length", 3.0),
    ("0 in Array(3)?1:0", 0.0),
    ("Array(3).at(0)===undefined?1:0", 1.0),
    ("Object.keys(Array(3)).length", 0.0),
    ("Object.keys(Array(3).map(()=>missing)).length", 0.0),
    ("Object.keys(Array(3).slice()).length", 0.0),
    ("Object.keys(Array(3).concat([1])).length", 1.0),
    ("Object.keys([...Array(3)]).length", 3.0),
    ("Object.keys(Array(3).toReversed()).length", 3.0),
    ("Object.keys(Array(3).toSpliced()).length", 3.0),
    ("Object.keys(Array(3).with(0,1)).length", 3.0),
    ("Object.keys(Array(3).toSorted(()=>missing)).length", 3.0),
    ("[1].flatMap(()=>Array(3)).length", 0.0),
    ("Array(3).flatMap(()=>missing).length", 0.0),
    ("Array(3).flat().length", 0.0),
    ("Array(3).includes(undefined)?1:0", 1.0),
    ("Array(3).indexOf(undefined)", -1.0),
    (
      "typeof Array(3).forEach(()=>missing)==='undefined'?1:0",
      1.0,
    ),
  ] {
    let result = fold(source);
    assert!(result.confident, "{source}: {:?}", result.reason);
    match result.value.as_ref().and_then(|value| value.as_expr()) {
      Some(Expression::NumericLiteral(value)) => assert_eq!(value.value, expected, "{source}"),
      value => panic!("{source}: {value:?}"),
    }
  }
  let result = fold("Array(3).reduce((a,b)=>b)");
  assert!(
    !result.confident,
    "empty reduce without initial value must refuse rather than invent a value"
  );
}

#[test]
fn materialization_keeps_absent_slots_and_effectful_literal_lengths_refuse() {
  let result = fold("Array(3)");
  let value = result
    .value
    .unwrap_or_else(|| panic!("{:?}", result.reason));
  let state = StateManager::new(test_allocator(), StyleXOptions::default());
  let expression = match evaluate::materialize_result(&value, &state) {
    Ok(Some(Expression::ArrayExpression(array))) => array,
    value => panic!("{value:?}"),
  };
  assert_eq!(expression.elements.len(), 3);
  assert!(
    expression
      .elements
      .iter()
      .all(|element| matches!(element, ArrayExpressionElement::Elision(_)))
  );
  for source in [
    "[missing,,].length",
    "[...['x'],,].length",
    "[, ...['x']].length",
  ] {
    let result = fold(source);
    assert!(!result.confident, "{source}: {:?}", result.value);
  }
}
