use std::rc::Rc;

use stylex_oxc_ast::{
  Atom,
  ast::{CallExpression as CallExpr, Expression as Expr},
};

use crate::shared::{
  transformers::{
    stylex_keyframes::get_keyframes_fn, stylex_position_try::get_position_try_fn,
    stylex_types::get_types_fn,
  },
  utils::validators::is_target_call,
};
use stylex_constants::constants::api_names::{
  STYLEX_ENV, STYLEX_FIRST_THAT_WORKS, STYLEX_KEYFRAMES, STYLEX_POSITION_TRY, STYLEX_TYPES,
  STYLEX_UNSTABLE_CONDITIONAL,
};
use stylex_evaluator::stylex_first_that_works::stylex_first_that_works;
use stylex_state::{
  functions::{FunctionConfig, FunctionConfigType, FunctionMap, FunctionType, RuleCallHelpers},
  state_manager::{ImportKind, StateManager},
  types::{FunctionConfigMap, FunctionMapIdentifiers},
};
use stylex_structures::named_import_source::ImportSources;

pub(crate) fn is_call_to<'a>(
  call: &CallExpr<'a>,
  state: &StateManager<'a>,
  kind: ImportKind,
  name: &str,
) -> bool {
  is_target_call((name, state.get_stylex_api_import(kind)), call, state)
}

/// Register `entry` under `key` on the identifier map a stylex import's name carries,
/// creating the map if needed. A name already bound to a non-map keeps it; the entry is dropped.
pub(crate) fn insert_stylex_identifier_entry<'a>(
  identifiers: &mut FunctionMapIdentifiers<'a>,
  name: &ImportSources,
  key: Atom,
  entry: FunctionConfigType<'a>,
) {
  let identifier = identifiers
    .entry(name.get_import_str().into())
    .or_insert_with(|| Box::new(FunctionConfigType::Map(FunctionConfigMap::default())));

  if let Some(identifier_map) = identifier.as_map_mut() {
    identifier_map.insert(key, entry);
  }
}

/// Registers `env` in the namespace's own fold (its keys, spreads and member reads), always,
/// so an unset option is reported as unset rather than as a missing property.
/// Call only where the namespace is already bound in the map (`create`, `defineVars`,
/// `createTheme`); elsewhere a bare `stylex` must keep refusing rather than fold silently.
pub(crate) fn register_env_in_namespace_fold<'a>(
  state: &StateManager<'a>,
  function_map: &mut FunctionMap<'a>,
) {
  for name in state.stylex_imports() {
    insert_stylex_identifier_entry(
      &mut function_map.identifiers,
      name,
      STYLEX_ENV.into(),
      FunctionConfigType::EnvObject(Rc::clone(&state.options.env)),
    );
  }
}

/// The function map a rule call (`keyframes`, `positionTry`, `viewTransitionClass`) folds its
/// argument with, built once per module for `helpers`. Upstream rebuilds it per call; caching
/// is sound because `Discover` records all imports first and `env` is fixed per file.
pub(crate) fn rule_call_eval_config<'a>(
  state: &mut StateManager<'a>,
  helpers: RuleCallHelpers,
) -> Rc<FunctionMap<'a>> {
  if let Some(function_map) = state.cached_rule_call_function_map(helpers) {
    return Rc::clone(function_map);
  }

  let function_map = Rc::new(build_rule_call_eval_config(state, helpers));

  state.insert_cached_rule_call_function_map(helpers, Rc::clone(&function_map));

  function_map
}

fn build_rule_call_eval_config<'a>(
  state: &StateManager<'a>,
  helpers: RuleCallHelpers,
) -> FunctionMap<'a> {
  let mut function_map = FunctionMap::default();

  register_stylex_helper(
    state,
    &mut function_map,
    ImportKind::FirstThatWorks,
    STYLEX_FIRST_THAT_WORKS,
    &FunctionConfigType::Regular(FunctionConfig {
      fn_ptr: FunctionType::ArrayArgs(stylex_first_that_works),
      takes_path: false,
    }),
  );

  if helpers == RuleCallHelpers::FirstThatWorksAndKeyframes {
    register_stylex_helper(
      state,
      &mut function_map,
      ImportKind::Keyframes,
      STYLEX_KEYFRAMES,
      &FunctionConfigType::Regular(get_keyframes_fn()),
    );
  }

  state.apply_stylex_env(&mut function_map);

  function_map
}

/// Registers one API entry under every local import name and as `member_name` on every
/// imported StyleX namespace. See [`register_env_in_namespace_fold`] for the namespace itself.
pub(crate) fn register_stylex_helper<'a>(
  state: &StateManager<'a>,
  function_map: &mut FunctionMap<'a>,
  kind: ImportKind,
  member_name: &str,
  entry: &FunctionConfigType<'a>,
) {
  register_stylex_identifier(state, function_map, kind, entry);

  for name in state.stylex_imports() {
    function_map
      .member_expressions
      .entry(name.clone())
      .or_default()
      .insert(member_name.into(), Box::new(entry.clone()));
  }
}

/// Registers one API entry under every local import name only, not as a namespace member.
pub(crate) fn register_stylex_identifier<'a>(
  state: &StateManager<'a>,
  function_map: &mut FunctionMap<'a>,
  kind: ImportKind,
  entry: &FunctionConfigType<'a>,
) {
  if let Some(set) = state.get_stylex_api_import(kind) {
    for name in set {
      function_map
        .identifiers
        .insert(name.clone(), Box::new(entry.clone()));
    }
  }
}

pub(crate) fn build_eval_config<'a>(state: &mut StateManager<'a>) -> FunctionMap<'a> {
  let mut function_map = FunctionMap::default();

  let types_fn = get_types_fn();

  register_stylex_helper(
    state,
    &mut function_map,
    ImportKind::Keyframes,
    STYLEX_KEYFRAMES,
    &FunctionConfigType::Regular(get_keyframes_fn()),
  );

  register_stylex_helper(
    state,
    &mut function_map,
    ImportKind::PositionTry,
    STYLEX_POSITION_TRY,
    &FunctionConfigType::Regular(get_position_try_fn()),
  );

  register_stylex_identifier(
    state,
    &mut function_map,
    ImportKind::Types,
    &FunctionConfigType::Regular(types_fn.clone()),
  );

  // `types` is in the namespace fold because `create` reads `stylex.types` off a spread
  // namespace.
  for name in state.stylex_imports() {
    insert_stylex_identifier_entry(
      &mut function_map.identifiers,
      name,
      STYLEX_TYPES.into(),
      FunctionConfigType::Regular(types_fn.clone()),
    );
  }

  apply_unstable_conditional(state, &mut function_map);
  state.apply_stylex_env(&mut function_map);

  // The fold binds the namespace, so `env` belongs in it (see `Object.keys(stylex)`).
  register_env_in_namespace_fold(state, &mut function_map);

  function_map
}

pub(crate) fn apply_unstable_conditional<'a>(
  state: &StateManager<'a>,
  function_map: &mut FunctionMap<'a>,
) {
  register_stylex_helper(
    state,
    function_map,
    ImportKind::Conditional,
    STYLEX_UNSTABLE_CONDITIONAL,
    &FunctionConfigType::Regular(get_conditional_fn()),
  );
}

pub(crate) fn build_env_only_eval_config<'a>(state: &mut StateManager<'a>) -> FunctionMap<'a> {
  let mut function_map = FunctionMap {
    disable_imports: true,
    ..FunctionMap::default()
  };

  state.apply_stylex_env(&mut function_map);

  function_map
}

fn get_conditional_fn<'a>() -> FunctionConfig<'a> {
  FunctionConfig {
    fn_ptr: FunctionType::StylexExprFn(conditional_identity),
    takes_path: false,
  }
}

fn conditional_identity<'a>(expr: Expr<'a>, _: &mut StateManager<'a>) -> Expr<'a> {
  expr
}
