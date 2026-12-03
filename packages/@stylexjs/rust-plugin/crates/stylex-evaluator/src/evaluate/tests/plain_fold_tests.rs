//! Plain data read without folding, against the fold it stands for.

use std::num::NonZeroU64;

use super::*;
use crate::tests::scaffolding::parse_expr_in;
use stylex_ast::ast::values::Numbering;
use stylex_oxc_ast::testing::test_allocator;
use stylex_structures::stylex_options::StyleXOptions;
use stylex_utils::hash::stable_hash_spanned;
use stylex_values::KeyValue;

/// What a fold leaves: whether it was confident, its reason, the folded object (spanned
/// hash) and its properties as nodes, and the state's depth refusal afterwards.
type Outcome = (
  bool,
  Option<String>,
  Option<u128>,
  Option<Vec<KeyValue>>,
  bool,
);

fn state_for<'a>(allocator: &'a Allocator, ceiling: Option<usize>) -> StateManager<'a> {
  let mut options = StyleXOptions::default();
  if let Some(ceiling) = ceiling {
    options.core.max_evaluation_depth = ceiling;
  }
  let mut state = StateManager::new(allocator, options);
  state.depth_refused = true;
  state
}

fn source() -> NonZeroU64 {
  NonZeroU64::new(7).expect("non-zero")
}

fn folded(source_text: &str, ceiling: Option<usize>) -> Outcome {
  let allocator = test_allocator();
  let expr = parse_expr_in(allocator, source_text);
  let mut state = state_for(allocator, ceiling);
  plain_fold::PLAIN_LANE.set(false);
  let result = evaluate_with_functions(&expr, &mut state, Rc::new(FunctionMap::default()));
  plain_fold::PLAIN_LANE.set(true);
  let object = match result.value {
    Some(EvaluateResultValue::Expr(object @ Expr::ObjectExpression(_))) => Some(object),
    _ => None,
  };
  let nodes = object.map(|object| match object {
    Expr::ObjectExpression(object) => {
      let mut numbering = Numbering::new(source());
      object
        .properties
        .iter()
        .filter_map(as_key_value)
        .map(|key_value| numbering.key_value(key_value))
        .collect()
    },
    _ => unreachable!(),
  });
  (
    result.confident,
    result.reason.clone(),
    object.map(stable_hash_spanned),
    nodes,
    state.depth_refused,
  )
}

/// `None` when the source is not taken as plain data.
fn read(source_text: &str, ceiling: Option<usize>) -> Option<Outcome> {
  let allocator = test_allocator();
  let expr = parse_expr_in(allocator, source_text);
  let mut state = state_for(allocator, ceiling);
  let Some(object) = fold_plain_object(&expr, &mut state, &Rc::new(FunctionMap::default())) else {
    assert!(
      state.depth_refused,
      "{source_text}: a declined read writes nothing"
    );
    return None;
  };
  let rebuilt = object.rebuild(&AstBuilder::new(allocator));
  let nodes = Numbering::new(source()).plain_key_values(&object);
  Some((
    true,
    None,
    Some(stable_hash_spanned(&rebuilt)),
    Some(nodes),
    state.depth_refused,
  ))
}

const PLAIN: &[&str] = &[
  "{}",
  "{ color: 'red', padding: 4 }",
  "{ color: 'red', padding: 4, color: 'blue' }",
  "{ 'color': 'red', 1: 'a', 0: 'b', '2': 'c', color: 'blue', 1: 'd' }",
  "{ a: { b: { c: null, d: true } }, 10: 1, 9: 2 }",
  "{ ':hover': { color: 'x' }, default: 'y', '@media (min-width: 1px)': { a: 1 } }",
  "{ a: 1e21, 1.5: 'x', 0x10: 'h', 1e21: 'big' }",
  "{ 4294967295: 'x', 4294967294: 'y', '01': 'z', '-0': 1, 0.0: 2 }",
  "{ a: '\\ud800', b: 'caf\\u00e9', c: false }",
  "{ a: { b: 1 }, a: { c: 2 } }",
  "{ x: { y: { z: { w: 'deep' } } } }",
  "{ a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, i: 9, j: 10, k: 11, l: 12, m: 13, n: 14, o: 15, p: 16, q: 17, a: 18, r: 19, 3: 20, b: 21 }",
];

const NOT_PLAIN: &[&str] = &[
  "{ '\\ud800': 1 }",
  "{ __proto__: null, a: 1 }",
  "{ a: { '__proto__': 1 } }",
  "{ a: (1) }",
  "({ a: 1 })",
  "{ a: -1 }",
  "{ a: b }",
  "{ ['a']: 1 }",
  "{ a }",
  "{ a() {} }",
  "{ get a() { return 1; } }",
  "{ ...a }",
  "{ a: `x` }",
  "{ a: 1n }",
  "{ 1n: 1 }",
  "{ a: [1] }",
  "'a'",
];

/// Every plain source is taken, and reads as its fold: the same object and nodes, and the
/// depth refusal cleared.
#[test]
fn plain_data_reads_as_its_fold() {
  for source_text in PLAIN {
    let expected = folded(source_text, None);
    assert!(expected.0, "{source_text} folds");
    assert_eq!(
      read(source_text, None).as_ref(),
      Some(&expected),
      "{source_text}"
    );
  }
}

/// Anything else is left to the evaluator.
#[test]
fn other_data_is_left_to_the_evaluator() {
  for source_text in NOT_PLAIN {
    assert_eq!(read(source_text, None), None, "{source_text}");
  }
}

/// Under a low depth ceiling, a read is taken only where the fold would not refuse.
#[test]
fn a_read_never_hides_a_depth_refusal() {
  for ceiling in 1..=5 {
    for source_text in PLAIN {
      let expected = folded(source_text, Some(ceiling));
      match read(source_text, Some(ceiling)) {
        Some(outcome) => assert_eq!(outcome, expected, "{source_text} at {ceiling}"),
        None => assert!(
          !expected.0,
          "{source_text} at {ceiling} should have been read"
        ),
      }
    }
  }
}

/// Inside another fold, or below the top level, nothing is read.
#[test]
fn only_a_top_level_fold_is_read() {
  let allocator = test_allocator();
  let expr = parse_expr_in(allocator, "{ a: 1 }");
  let mut state = state_for(allocator, None);
  let fns = Rc::new(FunctionMap::default());
  stylex_js::native::with_evaluation_sized(0, || {
    assert!(fold_plain_object(&expr, &mut state, &fns).is_none());
  });
  state.evaluation_depth = 1;
  assert!(fold_plain_object(&expr, &mut state, &fns).is_none());
  state.evaluation_depth = 0;
  assert!(fold_plain_object(&expr, &mut state, &fns).is_some());
}

/// What a fold answers and leaves behind: its result and the budget and state after it.
type LaneOutcome = (
  bool,
  String,
  Option<String>,
  Option<Span>,
  Option<usize>,
  Option<String>,
  bool,
  bool,
);

fn fold_inside(
  source_text: &str,
  ceiling: Option<usize>,
  spare: Option<usize>,
  lane: bool,
) -> LaneOutcome {
  let allocator = test_allocator();
  let expr = parse_expr_in(allocator, source_text);
  let mut state = state_for(allocator, ceiling);
  state.set_input_source_file(stylex_oxc_ast::SourceFile::new(
    stylex_oxc_ast::FileName::Anon,
    source_text.to_owned(),
  ));
  let fns = Rc::new(FunctionMap::default());
  plain_fold::PLAIN_LANE.set(lane);
  let outcome = stylex_js::native::with_evaluation_sized(source_text.len(), || {
    if let Some(spare) = spare {
      let total = stylex_js::native::work_remaining().expect("a budget");
      stylex_js::native::charge_work(total - spare).expect("fuel to burn");
    }
    let result = evaluate_with_functions(&expr, &mut state, Rc::clone(&fns));
    (
      result.confident,
      format!("{:?}", result.value),
      result.reason.clone(),
      result.deopt.map(|deopt| deopt.span()),
      stylex_js::native::work_remaining(),
      stylex_js::native::quota_refusal().map(|refusal| format!("{refusal:?}")),
      stylex_js::native::budget_exhausted(),
      state.depth_refused,
    )
  });
  plain_fold::PLAIN_LANE.set(true);
  outcome
}

const NESTED: &[&str] = &[
  "{ a: { b: 1, c: 'x' }, d: 'y' }",
  "{ a: { b: 1, c: 'x' }, d: f() }",
  "{ a: { b: 1 }, c: `t${1}`, a: { z: null } }",
  "[{ a: 1 }, { b: { c: 2 } }, 3]",
  "{ a: { b: { c: { d: 1 } } }, e: { 1: 'x', 0: 'y' } }",
  "{ a: {}, b: { c: {} } }",
  "{ x: { color: 'a', $$css: true }, y: { color: null, $$css: true } }.x",
  "{ a: { b: 1, c: 2, d: 3, e: 4 }, f: { g: 5 } }",
];

/// Inside a fold, plain objects answer, charge and refuse as their per-property folds do, at
/// every fuel level around what they need and under low depth ceilings.
#[test]
fn the_plain_lane_matches_the_folds_it_skips() {
  for source_text in NESTED {
    for ceiling in [None, Some(1), Some(2), Some(3), Some(4)] {
      for spare in [
        None,
        Some(0),
        Some(1),
        Some(2),
        Some(3),
        Some(4),
        Some(5),
        Some(6),
        Some(8),
      ] {
        assert_eq!(
          fold_inside(source_text, ceiling, spare, true),
          fold_inside(source_text, ceiling, spare, false),
          "{source_text} under {ceiling:?} with {spare:?} spare"
        );
      }
    }
  }
}
