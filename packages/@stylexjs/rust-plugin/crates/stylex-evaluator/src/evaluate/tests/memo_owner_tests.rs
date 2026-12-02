//! Memo entries require retained immutable owners and never merge allocations.
use super::{
  AstBuilder, EvaluationState, Expr, FunctionMap, GetAllocator, IdentLike, Memoized, StateManager,
  expr_value, memoized_fold,
};
use stylex_ast::ast::{
  convertors::{create_number_expr, create_string_expr},
  factories::{
    create_bin_expr, create_binding_ident, create_call_expr, create_expr_or_spread, create_ident,
    create_ident_call_expr, create_object_expression, create_static_member_expr,
    create_var_declarator,
  },
};
use stylex_oxc_ast::{
  allocator::Allocator,
  ast::{Argument, BinaryOperator, CallExpression},
  ctxt::{Ctxt, CtxtCarrier},
  testing::test_allocator,
};
use stylex_state::evaluate_result_value::EvaluateResultValue;
use stylex_structures::stylex_options::StyleXOptions;

fn object(b: &AstBuilder<'static>) -> Expr<'static> {
  create_object_expression(b, Vec::new())
}
fn math(b: &AstBuilder<'static>) -> Expr<'static> {
  create_bin_expr(
    b,
    BinaryOperator::Addition,
    create_number_expr(b, 1.0),
    create_number_expr(b, 2.0),
  )
}
fn number(b: &AstBuilder<'static>, value: f64) -> EvaluateResultValue<'static> {
  expr_value(b.allocator(), create_number_expr(b, value))
}
fn arena() -> (&'static Allocator, AstBuilder<'static>) {
  let allocator = test_allocator();
  (allocator, AstBuilder::new(allocator))
}
fn traversal(allocator: &'static Allocator) -> StateManager<'static> {
  StateManager::new(allocator, StyleXOptions::default())
}
fn ident_expr(b: &AstBuilder<'static>, name: &str) -> Expr<'static> {
  Expr::Identifier(super::arena_box(b, create_ident(b, name)))
}

#[test]
fn memo_structural_witness_preserves_identifier_scope_identity() {
  let (_, b) = arena();
  let first = create_ident(&b, "value");
  let shadowed = create_ident(&b, "value");
  shadowed.set_ctxt(Ctxt::from_u32(1));
  assert!(!super::eq_ignore_span(
    &Expr::Identifier(super::arena_box(&b, first)),
    &Expr::Identifier(super::arena_box(&b, shadowed))
  ));
}

#[test]
fn memo_call_time_context_bypasses_even_parameter_independent_ancestors() {
  use stylex_state::functions::{FunctionConfig, FunctionConfigType, FunctionType};
  let (allocator, b) = arena();
  let mut functions = FunctionMap::default();
  functions.bindings.insert(
    create_ident(&b, "unused").to_id(),
    Box::new(FunctionConfigType::Regular(FunctionConfig {
      fn_ptr: FunctionType::ValueMapper(std::rc::Rc::new(move || {
        number(&AstBuilder::new(allocator), 7.0)
      })),
      takes_path: false,
    })),
  );
  let mut state = EvaluationState::with_functions(std::rc::Rc::new(functions), allocator);
  let mut traversal = traversal(allocator);
  let mut calls = 0;
  for _ in 0..2 {
    memoized_fold(&math(&b), &mut state, &mut traversal, |_, _| {
      calls += 1;
      Some(number(&b, 3.0))
    })
    .unwrap();
  }
  assert_eq!(calls, 2);
  assert!(traversal.seen.is_empty());
  assert!(state.memo_inventory.is_none());
}

#[test]
fn memo_matching_subtree_witness_reuses_only_its_exact_answer() {
  let (allocator, b) = arena();
  let mut traversal = traversal(allocator);
  let path = math(&b);
  let mut calls = 0;
  for _ in 0..2 {
    let result = memoized_fold(
      &path,
      &mut EvaluationState::new(allocator),
      &mut traversal,
      |_, _| {
        calls += 1;
        Some(number(&b, 3.0))
      },
    );
    assert_eq!(result, Some(number(&b, 3.0)));
  }
  assert_eq!(calls, 1);
  assert_eq!(traversal.seen.len(), 1);
}

#[test]
fn memo_hash_bucket_requires_a_matching_subtree_witness() {
  use stylex_state::seen_value::ExprRef;
  for (missing, resolved) in [(false, true), (true, true), (false, false), (true, false)] {
    let (allocator, b) = arena();
    let mut traversal = traversal(allocator);
    let path = math(&b);
    memoized_fold(
      &path,
      &mut EvaluationState::new(allocator),
      &mut traversal,
      |_, _| Some(number(&b, 3.0)),
    )
    .unwrap();
    let entry = traversal.seen.values_mut().next().unwrap();
    let entry = std::rc::Rc::make_mut(entry);
    entry.resolved = resolved;
    entry.expression = if missing {
      None
    } else {
      Some(ExprRef(allocator.alloc(object(&b))))
    };
    let mut calls = 0;
    let result = memoized_fold(
      &path,
      &mut EvaluationState::new(allocator),
      &mut traversal,
      |_, _| {
        calls += 1;
        Some(number(&b, 5.0))
      },
    );
    assert_eq!(
      calls, 1,
      "a mismatched/missing hash witness must execute the fold"
    );
    assert_eq!(result, Some(number(&b, 5.0)));
  }
}

#[test]
fn memo_static_inventory_is_validated_and_order_sensitive() {
  use stylex_state::functions::{FunctionConfig, FunctionConfigType, FunctionType};
  use stylex_state::seen_value::StaticMemoInventory;
  use stylex_state::types::FunctionConfigMap;
  let (_, b) = arena();
  let entry = || {
    FunctionConfigType::Regular(FunctionConfig {
      fn_ptr: FunctionType::StylexExprFn(|expr, _| expr),
      takes_path: false,
    })
  };
  let mut first = FunctionMap::default();
  let mut entries = FunctionConfigMap::default();
  entries.insert("a".into(), entry());
  entries.insert("b".into(), entry());
  first
    .identifiers
    .insert("ns".into(), Box::new(FunctionConfigType::Map(entries)));
  let mut second = FunctionMap::default();
  let mut entries = FunctionConfigMap::default();
  entries.insert("b".into(), entry());
  entries.insert("a".into(), entry());
  second
    .identifiers
    .insert("ns".into(), Box::new(FunctionConfigType::Map(entries)));
  let first = StaticMemoInventory::new(std::rc::Rc::new(first)).unwrap();
  let second = StaticMemoInventory::new(std::rc::Rc::new(second)).unwrap();
  assert_eq!(
    first,
    first.clone(),
    "every constructible inventory is reflexive"
  );
  assert_ne!(
    first, second,
    "nested JS-visible own-key ordering is semantic"
  );
  let mut dynamic = FunctionMap::default();
  dynamic
    .bindings
    .insert(create_ident(&b, "x").to_id(), Box::new(entry()));
  assert!(StaticMemoInventory::new(std::rc::Rc::new(dynamic)).is_none());
}

#[test]
fn memo_owned_key_is_not_written_after_its_initializer_is_rewritten() {
  let (allocator, b) = arena();
  let mut traversal = traversal(allocator);
  traversal.push_declaration(&create_var_declarator(
    &b,
    create_binding_ident(&b, "value"),
    math(&b),
  ));
  let (_, owner) = traversal
    .declaration_parts(&create_ident(&b, "value"))
    .unwrap();
  let owner = owner.unwrap();
  let value = memoized_fold(
    owner,
    &mut EvaluationState::new(allocator),
    &mut traversal,
    |_, traversal| {
      traversal.set_declaration_init(0, create_number_expr(&b, 4.0));
      Some(number(&b, 3.0))
    },
  );
  assert!(value.is_some());
  assert!(
    traversal.seen.is_empty(),
    "a revision change must leave no dangling-owner memo entry"
  );
}
#[test]
fn memo_allocations_are_not_stored_as_one_shared_instance() {
  let (allocator, b) = arena();
  let mut traversal = traversal(allocator);
  let path = math(&b);
  let value = memoized_fold(
    &path,
    &mut EvaluationState::new(allocator),
    &mut traversal,
    |_, _| Some(expr_value(allocator, object(&b))),
  );
  assert!(value.is_some());
  assert!(traversal.seen.is_empty());
  assert!(!EvaluateResultValue::Vec(vec![number(&b, 1.0)]).can_memoize());
}
#[test]
fn memo_effect_nodes_leave_function_fingerprinting_lazy() {
  let (allocator, b) = arena();
  let mut traversal = traversal(allocator);
  let mut state = EvaluationState::new(allocator);
  assert!(state.memo_inventory.is_none());
  super::evaluate_cached(
    &create_number_expr(&b, 1.0),
    &mut state,
    &mut traversal,
    &FunctionMap::default(),
  )
  .unwrap();
  assert!(
    state.memo_inventory.is_none(),
    "one-shot literal must not hash the function inventory"
  );
  let call = Expr::CallExpression(super::arena_box(
    &b,
    create_ident_call_expr(&b, "unknown", Vec::new()),
  ));
  let mut call_state = EvaluationState::new(allocator);
  super::evaluate_cached(
    &call,
    &mut call_state,
    &mut traversal,
    &FunctionMap::default(),
  );
  assert!(
    call_state.memo_inventory.is_none(),
    "effect-capable call/get/identifier path must not fingerprint"
  );
  let mut pure_state = EvaluationState::new(allocator);
  memoized_fold(&math(&b), &mut pure_state, &mut traversal, |_, _| {
    Some(number(&b, 3.0))
  })
  .unwrap();
  assert!(
    pure_state.memo_inventory.is_some(),
    "pure AST memo still retains its exact inventory and stays enabled"
  );
}

#[test]
fn memo_current_host_epoch_invalidates_a_warmed_primitive() {
  stylex_js::native::with_evaluation(|| {
    let (allocator, b) = arena();
    let mut traversal = traversal(allocator);
    let path = math(&b);
    let mut folds = 0;
    for changed in [false, true] {
      if changed {
        stylex_js::native::observe_host_operation();
      }
      memoized_fold(
        &path,
        &mut EvaluationState::new(allocator),
        &mut traversal,
        |_, _| {
          folds += 1;
          Some(number(&b, f64::from(folds)))
        },
      )
      .unwrap();
    }
    assert_eq!(
      folds, 2,
      "a memo saved before a live host mutation cannot serve a later read"
    );
  });
}

#[test]
fn memo_actual_host_revision_survives_separate_budget_scopes() {
  stylex_js::native::with_isolated_evaluation(|| {
    let (allocator, b) = arena();
    let mut traversal = traversal(allocator);
    let path = math(&b);
    let mut folds = 0;
    for changed in [false, true] {
      if changed {
        assert!(!stylex_js::native::has_active_evaluation());
        stylex_js::native::observe_host_operation();
        assert_eq!(stylex_js::native::host_epoch(), 0);
      }
      stylex_js::native::with_evaluation(|| {
        memoized_fold(
          &path,
          &mut EvaluationState::new(allocator),
          &mut traversal,
          |_, _| {
            folds += 1;
            Some(number(&b, f64::from(folds)))
          },
        )
        .unwrap();
      });
    }
    assert_eq!(
      folds, 2,
      "host effects outside ACTIVE must invalidate a prior budget's memo"
    );
  });
}

/// `<receiver>.repeat(...args)`.
fn repeat_call(
  b: &AstBuilder<'static>,
  receiver: Expr<'static>,
  args: Vec<Expr<'static>>,
) -> CallExpression<'static> {
  create_call_expr(
    b,
    Expr::from(create_static_member_expr(b, receiver, "repeat")),
    args
      .into_iter()
      .map(create_expr_or_spread)
      .collect::<Vec<Argument<'static>>>(),
  )
}

#[test]
fn memo_literal_repeat_admits_only_inert_receiver_and_count() {
  let (_, b) = arena();
  let call = repeat_call(
    &b,
    create_string_expr(&b, "x"),
    vec![create_number_expr(&b, 250000.0)],
  );
  assert!(super::inert_literal_repeat(&call));
  let call = repeat_call(
    &b,
    create_string_expr(&b, "x"),
    vec![ident_expr(&b, "count")],
  );
  assert!(
    !super::inert_literal_repeat(&call),
    "a binding must evaluate before any hit"
  );
  let call = repeat_call(
    &b,
    create_string_expr(&b, "x"),
    vec![create_number_expr(&b, 1.0), ident_expr(&b, "extra")],
  );
  assert!(
    !super::inert_literal_repeat(&call),
    "additional arguments cannot hide reads"
  );
  let call = repeat_call(
    &b,
    ident_expr(&b, "receiver"),
    vec![create_number_expr(&b, 1.0)],
  );
  assert!(
    !super::inert_literal_repeat(&call),
    "alias/live receiver must stay uncached"
  );
}

#[test]
fn memo_primitive_results_remain_enabled() {
  let (allocator, b) = arena();
  let mut traversal = traversal(allocator);
  let path = math(&b);
  let mut folds = 0;
  for _ in 0..2 {
    memoized_fold(
      &path,
      &mut EvaluationState::with_functions(std::rc::Rc::new(FunctionMap::default()), allocator),
      &mut traversal,
      |_, _| {
        folds += 1;
        Some(number(&b, 3.0))
      },
    )
    .unwrap();
  }
  assert_eq!(folds, 1);
  assert_eq!(traversal.seen.len(), 1);
}
