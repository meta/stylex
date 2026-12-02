//! Parses test expressions and provides fold, refusal and module-binding assertions.

use super::*;
#[allow(unused_imports)]
pub(crate) use crate::tests::scaffolding::{
  LARGE_THREAD, SMALL_THREAD, nested_literal, on_a_thread_of, parse_expr, parse_ts_expr,
};
use crate::tests::scaffolding::{parse_expr_in, parse_module_in, parse_ts_expr_in};
use stylex_ast::ast::convertors::convert_atom_to_string;
use stylex_ast::ast::factories::{create_binding_ident, create_var_declarator};
pub(crate) use stylex_oxc_ast::testing::test_allocator;
use stylex_oxc_ast::{
  ast::{ArrayExpressionElement as ArrayElement, VariableDeclarator as VarDeclarator},
  visit::{Visit, walk},
};
use stylex_state::{
  functions::{FunctionConfig, FunctionConfigType, FunctionType},
  types::FunctionConfigMap,
};
use stylex_structures::stylex_options::StyleXOptions;
use stylex_utils::front_end::{PrintStyle, print_expression};

/// A builder over a fresh leaked arena.
pub(crate) fn test_builder() -> AstBuilder<'static> {
  AstBuilder::new(test_allocator())
}

/// Parses and evaluates one expression. Panics propagate instead of becoming deopts.
pub(crate) fn evaluate_source(source: &str) -> Box<EvaluateResult<'static>> {
  evaluate_source_under_ceiling(source, None)
}

pub(crate) fn evaluate_source_with_ceiling(
  source: &str,
  max_evaluation_depth: usize,
) -> Box<EvaluateResult<'static>> {
  evaluate_source_under_ceiling(source, Some(max_evaluation_depth))
}

fn evaluate_source_under_ceiling(
  source: &str,
  max_evaluation_depth: Option<usize>,
) -> Box<EvaluateResult<'static>> {
  let allocator = test_allocator();
  let expression = parse_expr_in(allocator, source);
  evaluate_parsed_in(allocator, &expression, max_evaluation_depth)
}

/// Evaluates an expression against a fresh state.
pub(crate) fn evaluate_expr(expr: &Expr<'static>) -> Box<EvaluateResult<'static>> {
  evaluate_parsed_in(test_allocator(), expr, None)
}

fn evaluate_parsed_in(
  allocator: &'static Allocator,
  expr: &Expr<'static>,
  max_evaluation_depth: Option<usize>,
) -> Box<EvaluateResult<'static>> {
  let mut options = StyleXOptions::default();

  if let Some(depth) = max_evaluation_depth {
    options.core.max_evaluation_depth = depth;
  }

  let mut traversal_state = StateManager::new(allocator, options);
  let fns = FunctionMap::default();

  evaluate(expr, &mut traversal_state, &fns)
}

/// Collects every call expression in a module in source order.
pub(crate) fn call_expressions(source: &str) -> Vec<Expr<'static>> {
  struct Calls(&'static Allocator, Vec<Expr<'static>>);

  impl<'a> Visit<'a> for Calls {
    fn visit_call_expression(&mut self, call: &CallExpr<'a>) {
      let expr = Expr::CallExpression(arena_box(
        &AstBuilder::new(self.0),
        clone_keep(call, self.0),
      ));
      self.1.push(expr);
      walk::walk_call_expression(self, call);
    }
  }

  let allocator = test_allocator();
  let program = parse_module_in(allocator, source);
  let mut calls = Calls(allocator, Vec::new());
  calls.visit_program(&program);

  calls.1
}

/// Requires a deopt with a reason. Panics are not accepted as refusals.
#[track_caller]
pub(crate) fn assert_deopts(source: &str) {
  assert_deopt_result(&evaluate_source(source), source);
}

#[track_caller]
pub(crate) fn assert_deopts_with_ceiling(source: &str, max_evaluation_depth: usize) {
  assert_deopt_result(
    &evaluate_source_with_ceiling(source, max_evaluation_depth),
    source,
  );
}

#[track_caller]
fn assert_deopt_result(result: &EvaluateResult<'_>, source: &str) {
  assert!(
    !result.confident,
    "expected `{}` to refuse to fold, got {:?}",
    source, result.value
  );

  assert!(
    result.reason.is_some(),
    "expected `{}` to record a deopt reason",
    source
  );
}

#[track_caller]
pub(crate) fn assert_deopt_reason_contains(source: &str, expected: &str) {
  assert_deopt_reason(*evaluate_source(source), source, expected);
}

#[track_caller]
pub(crate) fn assert_deopt_reason_contains_with_ceiling(
  source: &str,
  expected: &str,
  max_evaluation_depth: usize,
) {
  assert_deopt_reason(
    *evaluate_source_with_ceiling(source, max_evaluation_depth),
    source,
    expected,
  );
}

#[track_caller]
fn assert_deopt_reason(result: EvaluateResult<'_>, source: &str, expected: &str) {
  assert_deopt_result(&result, source);

  match result.reason {
    Some(reason) => assert!(
      reason.contains(expected),
      "expected the refusal of `{}` to say `{}`, got {:?}",
      source,
      expected,
      reason
    ),
    None => panic!("expected `{}` to record a deopt reason", source),
  }
}

#[track_caller]
pub(crate) fn assert_folds_to_object_keys(source: &str, expected: &[&str]) {
  match assert_folds(source) {
    Expr::ObjectExpression(object) => {
      let keys: Vec<String> = object
        .properties
        .iter()
        .map(|prop| match prop {
          PropOrSpread::SpreadProperty(_) => {
            panic!("expected `{}` to fold to an object with no spread", source)
          },
          prop => match as_key_value(prop) {
            Some(key_value) => key_value_name(key_value).into_owned(),
            None => panic!(
              "expected `{}` to fold to key-value props, got {:?}",
              source, prop
            ),
          },
        })
        .collect();

      assert_eq!(keys, expected, "wrong own-key order for `{}`", source);
    },
    other => panic!(
      "expected `{}` to fold to an object, got {:?}",
      source, other
    ),
  }
}

#[track_caller]
pub(crate) fn assert_ts_folds_to_string(source: &str, expected: &str) {
  let allocator = test_allocator();
  assert_string(
    assert_folds_result(
      *evaluate_parsed_in(allocator, &parse_ts_expr_in(allocator, source), None),
      source,
    ),
    source,
    expected,
  );
}

#[track_caller]
pub(crate) fn assert_ts_deopt_reason_contains(source: &str, expected: &str) {
  let allocator = test_allocator();
  assert_deopt_reason(
    *evaluate_parsed_in(allocator, &parse_ts_expr_in(allocator, source), None),
    source,
    expected,
  );
}

#[track_caller]
pub(crate) fn assert_folds(source: &str) -> Expr<'static> {
  assert_folds_result(*evaluate_source(source), source)
}

#[track_caller]
pub(crate) fn assert_folds_to_a_value(source: &str) -> EvaluateResultValue<'static> {
  assert_folds_to_a_value_result(*evaluate_source(source), source)
}

#[track_caller]
pub(crate) fn assert_folds_to_a_value_with_ceiling(
  source: &str,
  max_evaluation_depth: usize,
) -> EvaluateResultValue<'static> {
  assert_folds_to_a_value_result(
    *evaluate_source_with_ceiling(source, max_evaluation_depth),
    source,
  )
}

#[track_caller]
fn assert_folds_to_a_value_result<'a>(
  result: EvaluateResult<'a>,
  source: &str,
) -> EvaluateResultValue<'a> {
  assert!(
    result.confident,
    "expected `{}` to fold, got a deopt: {:?}",
    source, result.reason
  );

  match result.value {
    Some(value) => value,
    None => panic!("expected `{}` to fold to a value, got none", source),
  }
}

/// Reads the evaluator's list representation, rather than requiring an array literal.
#[track_caller]
pub(crate) fn folds_to_a_list(source: &str) -> Vec<EvaluateResultValue<'static>> {
  let allocator = test_allocator();
  let expression = parse_expr_in(allocator, source);
  // A native callback element is read back through the state that kept it.
  let mut traversal = StateManager::new(allocator, StyleXOptions::default());
  let result = evaluate(&expression, &mut traversal, &FunctionMap::default());
  match assert_folds_to_a_value_result(*result, source) {
    EvaluateResultValue::Vec(items) => items,
    EvaluateResultValue::SharedArray(items) => items.iter().cloned().collect(),
    EvaluateResultValue::NativeArray(items) => items
      .iter()
      .cloned()
      .map(|value| {
        super::native_call::native_result(value, &traversal)
          .unwrap_or_else(|| panic!("unreadable native array element in {source}"))
      })
      .collect(),
    EvaluateResultValue::Expr(Expr::ArrayExpression(items)) => items
      .elements
      .iter()
      .map(|item| match item {
        ArrayElement::Elision(_) => super::js_undefined(allocator),
        ArrayElement::SpreadElement(_) => panic!("unexpanded array spread"),
        item => EvaluateResultValue::Expr(item.to_expression()),
      })
      .collect(),
    other => panic!("expected `{}` to fold to a list, got {:?}", source, other),
  }
}

#[track_caller]
pub(crate) fn assert_folds_with_ceiling(
  source: &str,
  max_evaluation_depth: usize,
) -> Expr<'static> {
  assert_folds_result(
    *evaluate_source_with_ceiling(source, max_evaluation_depth),
    source,
  )
}

#[track_caller]
fn assert_folds_result(result: EvaluateResult<'static>, source: &str) -> Expr<'static> {
  assert!(
    result.confident,
    "expected `{}` to fold, got a deopt: {:?}",
    source, result.reason
  );

  match result.value {
    Some(value) => super::evaluate_result_as_expr(&test_builder(), &value).unwrap_or_else(|| {
      panic!("expected `{source}` to have a data expression form, got {value:?}")
    }),
    None => panic!("expected `{source}` to fold to an expression, got none"),
  }
}

#[track_caller]
pub(crate) fn assert_folds_to_string(source: &str, expected: &str) {
  assert_string(assert_folds(source), source, expected);
}

#[track_caller]
fn assert_string(folded: Expr<'_>, source: &str, expected: &str) {
  match folded {
    Expr::StringLiteral(strng) => assert_eq!(
      convert_atom_to_string(&strng.value),
      expected,
      "wrong folded string for `{}`",
      source
    ),
    other => panic!("expected `{}` to fold to a string, got {:?}", source, other),
  }
}

#[track_caller]
pub(crate) fn folded_string(source: &str) -> String {
  match assert_folds(source) {
    Expr::StringLiteral(strng) => convert_atom_to_string(&strng.value),
    other => panic!("expected `{}` to fold to a string, got {:?}", source, other),
  }
}

#[track_caller]
pub(crate) fn folded_number(source: &str) -> f64 {
  match assert_folds(source) {
    Expr::NumericLiteral(number) => number.value,
    other => panic!("expected `{}` to fold to a number, got {:?}", source, other),
  }
}

#[track_caller]
pub(crate) fn assert_folds_to_null(source: &str) {
  match assert_folds(source) {
    Expr::NullLiteral(_) => {},
    other => panic!("expected `{}` to fold to null, got {:?}", source, other),
  }
}

#[track_caller]
pub(crate) fn assert_folds_to_strings(source: &str, expected: &[&str]) {
  let folded = folds_to_a_list(source)
    .iter()
    .map(|value| match value {
      EvaluateResultValue::Expr(Expr::StringLiteral(text)) => convert_atom_to_string(&text.value),
      value => panic!("expected string element in {source}, got {value:?}"),
    })
    .collect::<Vec<_>>();
  assert_eq!(folded, expected, "wrong folded array for `{source}`");
}

#[track_caller]
pub(crate) fn assert_folds_to_boolean(source: &str, expected: bool) {
  match assert_folds(source) {
    Expr::BooleanLiteral(truth) => assert_eq!(
      truth.value, expected,
      "wrong folded boolean for `{}`",
      source
    ),
    other => panic!(
      "expected `{}` to fold to a boolean, got {:?}",
      source, other
    ),
  }
}

#[track_caller]
pub(crate) fn assert_folds_to_string_with_ceiling(
  source: &str,
  expected: &str,
  max_evaluation_depth: usize,
) {
  match assert_folds_with_ceiling(source, max_evaluation_depth) {
    Expr::StringLiteral(strng) => assert_eq!(
      convert_atom_to_string(&strng.value),
      expected,
      "wrong folded string for `{}`",
      source
    ),
    other => panic!("expected `{}` to fold to a string, got {:?}", source, other),
  }
}

#[track_caller]
pub(crate) fn assert_folds_to_number(source: &str, expected: f64) {
  match assert_folds(source) {
    Expr::NumericLiteral(num) => {
      assert_eq!(num.value, expected, "wrong folded number for `{}`", source)
    },
    other => panic!("expected `{}` to fold to a number, got {:?}", source, other),
  }
}

/// Requires a numeric NaN result without an equality comparison.
#[track_caller]
pub(crate) fn assert_folds_to_nan(source: &str) {
  assert_nan(&assert_folds(source), source);
}

#[track_caller]
pub(crate) fn assert_result_folds_to_nan(result: Box<EvaluateResult<'_>>, source: &str) {
  match folded_value_of(result, source) {
    EvaluateResultValue::Expr(expr) => assert_nan(expr, source),
    other => panic!("expected `{}` to fold to a number, got {:?}", source, other),
  }
}

#[track_caller]
fn assert_nan(folded: &Expr<'_>, source: &str) {
  match folded {
    Expr::NumericLiteral(num) => {
      assert!(
        num.value.is_nan(),
        "expected `{}` to fold to NaN, got {}",
        source,
        num.value
      )
    },
    other => panic!("expected `{}` to fold to a number, got {:?}", source, other),
  }
}

#[track_caller]
pub(crate) fn assert_folds_to_number_with_ceiling(
  source: &str,
  expected: f64,
  max_evaluation_depth: usize,
) {
  match assert_folds_with_ceiling(source, max_evaluation_depth) {
    Expr::NumericLiteral(num) => {
      assert_eq!(num.value, expected, "wrong folded number for `{}`", source)
    },
    other => panic!("expected `{}` to fold to a number, got {:?}", source, other),
  }
}

#[track_caller]
pub(crate) fn assert_folds_to_undefined(source: &str) {
  match assert_folds(source) {
    Expr::Identifier(ident) => assert_eq!(
      ident.name.as_str(),
      "undefined",
      "wrong folded identifier for `{}`",
      source
    ),
    other => panic!(
      "expected `{}` to fold to undefined, got {:?}",
      source, other
    ),
  }
}

#[track_caller]
pub(crate) fn folded_text(value: &EvaluateResultValue<'_>) -> String {
  match value {
    EvaluateResultValue::Expr(Expr::StringLiteral(text)) => convert_atom_to_string(&text.value),
    other => panic!("expected a folded string, got {other:?}"),
  }
}

pub(crate) const FOLD_NAMESPACE: &str = "sx";

pub(crate) const FOLD_ENTRY: &str = "create";

pub(crate) const FOLD_FUNCTION: &str = "own";

/// Evaluates against the compiler-held function map bound under the namespace and bare names.
pub(crate) fn a_function_fold() -> FunctionMap<'static> {
  let mut entries = FunctionConfigMap::default();

  entries.insert(FOLD_ENTRY.into(), a_folded_function());

  let mut fns = FunctionMap::default();

  fns.identifiers.insert(
    FOLD_NAMESPACE.into(),
    Box::new(FunctionConfigType::Map(entries)),
  );
  fns
    .identifiers
    .insert(FOLD_FUNCTION.into(), Box::new(a_folded_function()));

  fns
}

pub(crate) fn evaluated_against_a_function_fold(source: &str) -> Box<EvaluateResult<'static>> {
  evaluated_against(&a_function_fold(), source)
}

pub(crate) fn a_folded_function() -> FunctionConfigType<'static> {
  folded_entry(FunctionType::StylexExprFn(|expr, _| expr), false)
}

/// Builds a regular function entry. `takes_path` selects written versus evaluated arguments.
pub(crate) fn folded_entry<'a>(
  fn_ptr: FunctionType<'a>,
  takes_path: bool,
) -> FunctionConfigType<'a> {
  FunctionConfigType::Regular(FunctionConfig { fn_ptr, takes_path })
}

#[track_caller]
pub(crate) fn folded_value_of<'a>(
  result: Box<EvaluateResult<'a>>,
  source: &str,
) -> EvaluateResultValue<'a> {
  assert!(
    result.confident,
    "expected `{}` to fold, got a deopt: {:?}",
    source, result.reason
  );

  match result.value {
    Some(value) => value,
    None => panic!("expected `{}` to fold to a value, got none", source),
  }
}

#[track_caller]
pub(crate) fn folded_text_of(result: Box<EvaluateResult<'_>>, source: &str) -> String {
  folded_text(&folded_value_of(result, source))
}

#[track_caller]
pub(crate) fn assert_refused_with(result: &EvaluateResult<'_>, source: &str, expected: &str) {
  assert_refused(result, source);

  assert_eq!(
    result.reason.as_deref(),
    Some(expected),
    "wrong refusal for `{}`",
    source
  );
}

#[track_caller]
pub(crate) fn assert_refused(result: &EvaluateResult<'_>, source: &str) {
  assert!(
    !result.confident,
    "expected `{}` to refuse, got {:?}",
    source, result.value
  );

  assert!(
    result.reason.is_some(),
    "expected `{}` to record a deopt reason",
    source
  );
}

pub(crate) fn evaluated_against(
  fns: &FunctionMap<'static>,
  source: &str,
) -> Box<EvaluateResult<'static>> {
  evaluated_in_a_state(|_| {}, fns, source)
}

/// Warms a confident no-value memo entry for `(() => 1) + 1`.
pub(crate) const UNRESOLVED_MEMO_WARM: &str = "(() => 1) + 1 + 2";

/// Evaluates `warm` then `source` against the same persistent memo.
pub(crate) fn evaluated_after(warm: &str, source: &str) -> Box<EvaluateResult<'static>> {
  evaluated_after_against(warm, &FunctionMap::default(), source)
}

pub(crate) fn evaluated_after_against(
  warm: &str,
  fns: &FunctionMap<'static>,
  source: &str,
) -> Box<EvaluateResult<'static>> {
  let allocator = test_allocator();
  let mut traversal_state = StateManager::new(allocator, StyleXOptions::default());

  evaluate(&parse_expr_in(allocator, warm), &mut traversal_state, fns);

  evaluate(&parse_expr_in(allocator, source), &mut traversal_state, fns)
}

pub(crate) fn a_character_ceiling_of(limit: usize) -> StyleXOptions {
  let mut options = StyleXOptions::default();

  options.core.max_folded_characters = limit;

  options
}

pub(crate) fn evaluated_at_a_character_ceiling(
  limit: usize,
  fns: &FunctionMap<'static>,
  source: &str,
) -> Box<EvaluateResult<'static>> {
  evaluated_in_a_state(
    |state| state.options.core.max_folded_characters = limit,
    fns,
    source,
  )
}

pub(crate) fn evaluated_at_an_entry_ceiling(
  limit: usize,
  fns: &FunctionMap<'static>,
  source: &str,
) -> Box<EvaluateResult<'static>> {
  evaluated_in_a_state(
    |state| state.options.core.max_folded_entries = limit,
    fns,
    source,
  )
}

#[track_caller]
pub(crate) fn assert_refused_at_the_character_ceiling(
  limit: usize,
  fns: &FunctionMap<'static>,
  grown: &str,
  source: &str,
) {
  assert_refused_with(
    &evaluated_at_a_character_ceiling(limit, fns, source),
    source,
    &grown_string_too_large(grown, limit as u64),
  );
}

pub(crate) fn evaluated_in_a_state(
  prepare: impl FnOnce(&mut StateManager<'static>),
  fns: &FunctionMap<'static>,
  source: &str,
) -> Box<EvaluateResult<'static>> {
  let allocator = test_allocator();
  let mut traversal_state = StateManager::new(allocator, StyleXOptions::default());

  prepare(&mut traversal_state);

  evaluate(&parse_expr_in(allocator, source), &mut traversal_state, fns)
}

/// Registers a source declaration alongside the supplied function map.
pub(crate) fn a_declaration_of(name: &str, init: &str) -> VarDeclarator<'static> {
  declarator_of(name, parse_expr(init))
}

/// `name = init` with a dummy span and a binding with no context, the shape SWC tests built.
pub(crate) fn declarator_of<'a>(name: &str, init: Expr<'a>) -> VarDeclarator<'a> {
  let b: AstBuilder<'a> = AstBuilder::new(test_allocator());
  create_var_declarator(&b, create_binding_ident(&b, name), init)
}

pub(crate) fn folded_in_a_module_binding(name: &str, init: &str, source: &str) -> String {
  folded_text_of(
    evaluated_in_a_module_binding(name, init, source),
    &binding_case(name, init, source),
  )
}

fn binding_case(name: &str, init: &str, source: &str) -> String {
  format!("{source}` against `const {name} = {init}")
}

#[track_caller]
pub(crate) fn assert_refused_in_a_module_binding(
  name: &str,
  init: &str,
  source: &str,
  expected: &str,
) {
  assert_refused_with(
    &evaluated_in_a_module_binding(name, init, source),
    &binding_case(name, init, source),
    expected,
  );
}

pub(crate) fn evaluated_in_a_module_binding(
  name: &str,
  init: &str,
  source: &str,
) -> Box<EvaluateResult<'static>> {
  evaluated_in_a_module_binding_under(StyleXOptions::default(), name, init, source)
}

pub(crate) fn evaluated_in_a_module_binding_under(
  options: StyleXOptions,
  name: &str,
  init: &str,
  source: &str,
) -> Box<EvaluateResult<'static>> {
  let allocator = test_allocator();
  let mut traversal_state = StateManager::new(allocator, options);

  traversal_state.push_declaration(&declarator_of(name, parse_expr_in(allocator, init)));

  evaluate(
    &parse_expr_in(allocator, source),
    &mut traversal_state,
    &FunctionMap::default(),
  )
}

/// Requires present array slots, no spreads and key-value object properties at every level.
#[track_caller]
pub(crate) fn assert_written_form(expr: &Expr<'_>, source: &str) {
  match expr {
    Expr::ArrayExpression(array) => {
      for elem in &array.elements {
        match elem {
          ArrayElement::Elision(_) => panic!("`{}` wrote a hole", source),
          ArrayElement::SpreadElement(_) => panic!("`{}` wrote a spread", source),
          elem => assert_written_form(elem.to_expression(), source),
        }
      }
    },
    Expr::ObjectExpression(object) => {
      for prop in &object.properties {
        match as_key_value(prop) {
          Some(prop) => {
            assert!(
              matches!(prop_name(prop), PropName::Ident(_)),
              "`{}` wrote a key that is not a name: {:?}",
              source,
              prop.key
            );

            assert_written_form(&prop.value, source);
          },
          None => panic!(
            "`{}` wrote a property that is not a pair: {:?}",
            source, prop
          ),
        }
      }
    },
    _ => {},
  }
}

/// Prints an expression on one line without spaces.
///
/// SWC printed a module of one statement. oxc's printer guards a statement that starts with a
/// string or an object with parentheses, so the expression is printed on its own.
pub(crate) fn printed(expr: &Expr<'_>) -> String {
  print_expression(expr, PrintStyle::Default)
    .unwrap_or_else(|message| panic!("could not print {expr:?}: {message}"))
    .chars()
    .filter(|character| !character.is_whitespace())
    .collect::<String>()
}

/// Moves `value` to the heap for the rest of the process, for values that hold `&'a` nodes.
pub(crate) fn leak<T>(value: T) -> &'static T {
  Box::leak(Box::new(value))
}
