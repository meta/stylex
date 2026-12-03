//! What each `stylex` producer refuses before it writes anything, collected to share one fixture.

#[cfg(test)]
mod transformer_refusals {
  use stylex_utils::collections::FxIndexMap as IndexMap;

  use crate::shared::transformers as plain;
  use crate::shared::utils::core::stylex_nested_utils::UnflattenedCompiledStylesValue;
  use crate::tests::support::expr;
  use crate::transform::value_host::{
    AstHost, folded_object, nested_theme_vars_input, testing::create_set, theme_vars_input,
  };
  use stylex_state::{
    evaluate_result_value::EvaluateResultValue,
    functions::FunctionMap,
    state_manager::StateManager,
    types::{FlatCompiledStyles, InjectableStylesMap},
  };
  use stylex_types::enums::data_structures::injectable_style::InjectableStyleKind;

  // Each producer is called as the transform calls it: the evaluated value
  // goes through the value boundary first.

  fn stylex_keyframes(
    value: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
  ) -> (String, InjectableStyleKind) {
    let mut host = AstHost::without_functions(state);
    let node = folded_object(value, &mut host);
    plain::stylex_keyframes::stylex_keyframes(&node, &mut host)
  }

  fn stylex_position_try(
    value: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
  ) -> (String, InjectableStyleKind) {
    let mut host = AstHost::without_functions(state);
    let node = folded_object(value, &mut host);
    plain::stylex_position_try::stylex_position_try(&node, &mut host)
  }

  fn stylex_view_transition_class(
    value: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
  ) -> (String, InjectableStyleKind) {
    let mut host = AstHost::without_functions(state);
    let node = folded_object(value, &mut host);
    plain::stylex_view_transition_class::stylex_view_transition_class(&node, host.state())
  }

  fn stylex_define_consts(
    value: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
  ) -> (FlatCompiledStyles, InjectableStylesMap) {
    let mut host = AstHost::without_functions(state);
    let node = folded_object(value, &mut host);
    plain::stylex_define_consts::stylex_define_consts(&node, host.state())
  }

  fn stylex_define_consts_nested(
    value: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
  ) -> (
    IndexMap<String, UnflattenedCompiledStylesValue>,
    InjectableStylesMap,
  ) {
    let mut host = AstHost::without_functions(state);
    let node = folded_object(value, &mut host);
    plain::stylex_define_consts_nested::stylex_define_consts_nested(&node, host.state())
  }

  fn stylex_define_vars(
    value: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
  ) -> (FlatCompiledStyles, InjectableStylesMap) {
    let mut host = AstHost::without_functions(state);
    let node = folded_object(value, &mut host);
    plain::stylex_define_vars::stylex_define_vars(&node, host.state())
  }

  fn stylex_define_vars_nested(
    value: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
  ) -> (
    IndexMap<String, UnflattenedCompiledStylesValue>,
    InjectableStylesMap,
  ) {
    let mut host = AstHost::without_functions(state);
    let node = folded_object(value, &mut host);
    plain::stylex_define_vars_nested::stylex_define_vars_nested(&node, host.state())
  }

  fn stylex_create_theme(
    theme_vars: &EvaluateResultValue<'static>,
    overrides: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
    typed_variables: &mut InjectableStylesMap,
  ) -> (FlatCompiledStyles, InjectableStylesMap) {
    let mut host = AstHost::without_functions(state);
    let theme_vars = theme_vars_input(theme_vars, &mut host);
    let overrides = folded_object(overrides, &mut host);
    plain::stylex_create_theme::stylex_create_theme(
      theme_vars,
      &overrides,
      &mut host,
      typed_variables,
    )
  }

  fn stylex_create_theme_nested(
    theme_vars: &EvaluateResultValue<'static>,
    overrides: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
    typed_variables: &mut InjectableStylesMap,
  ) -> (FlatCompiledStyles, InjectableStylesMap) {
    let mut host = AstHost::without_functions(state);
    let theme_vars = nested_theme_vars_input(theme_vars, &mut host);
    let overrides = folded_object(overrides, &mut host);
    plain::stylex_create_theme_nested::stylex_create_theme_nested(
      theme_vars,
      &overrides,
      &mut host,
      typed_variables,
    )
  }

  fn folded(code: &str) -> EvaluateResultValue<'static> {
    EvaluateResultValue::Expr(expr(code))
  }

  /// No author code folds to this; stands for kinds no producer reads.
  fn a_kind_no_producer_reads() -> EvaluateResultValue<'static> {
    EvaluateResultValue::Vec(vec![])
  }

  fn state_with_an_export_id() -> StateManager<'static> {
    let mut state = StateManager::leaked_default();
    state.export_id = Some("tokens.stylex.js//tokens".to_owned());
    state
  }

  mod a_value_that_is_no_object {
    use super::*;

    #[test]
    #[should_panic(expected = "The values argument must be a plain object.")]
    fn is_refused_by_keyframes() {
      stylex_keyframes(&folded("'from'"), &mut StateManager::leaked_default());
    }

    #[test]
    #[should_panic(expected = "The values argument must be a plain object.")]
    fn is_refused_by_position_try() {
      stylex_position_try(&folded("42"), &mut StateManager::leaked_default());
    }

    #[test]
    #[should_panic(expected = "The values argument must be a plain object.")]
    fn is_refused_by_view_transition_class() {
      stylex_view_transition_class(&folded("null"), &mut StateManager::leaked_default());
    }

    #[test]
    #[should_panic(expected = "The values argument must be a plain object.")]
    fn is_refused_by_define_consts() {
      stylex_define_consts(&folded("['red']"), &mut state_with_an_export_id());
    }

    #[test]
    #[should_panic(expected = "The values argument must be a plain object.")]
    fn is_refused_by_nested_define_consts() {
      stylex_define_consts_nested(&folded("'red'"), &mut state_with_an_export_id());
    }

    #[test]
    #[should_panic(expected = "The values argument must be a plain object.")]
    fn is_refused_by_define_vars() {
      stylex_define_vars(&folded("true"), &mut state_with_an_export_id());
    }

    #[test]
    #[should_panic(expected = "The values argument must be a plain object.")]
    fn is_refused_by_nested_define_vars() {
      stylex_define_vars_nested(&folded("1"), &mut state_with_an_export_id());
    }

    #[test]
    #[should_panic(expected = "The values argument must be a plain object.")]
    fn is_refused_by_create() {
      create_set(
        &folded("{ base: { color: 'red' } }"),
        &mut StateManager::leaked_default(),
        &FunctionMap::default(),
      );
    }

    #[test]
    #[should_panic(expected = "Theme variables must be defined as a plain object.")]
    fn is_refused_as_the_overrides_of_a_theme() {
      stylex_create_theme(
        &folded("{ __varGroupHash__: 'xtokens' }"),
        &folded("'red'"),
        &mut StateManager::leaked_default(),
        &mut IndexMap::default(),
      );
    }

    #[test]
    #[should_panic(expected = "The values argument must be a plain object.")]
    fn is_refused_as_the_overrides_of_a_nested_theme() {
      stylex_create_theme_nested(
        &folded("{ __varGroupHash__: 'xtokens' }"),
        &folded("'red'"),
        &mut StateManager::leaked_default(),
        &mut IndexMap::default(),
      );
    }

    #[test]
    #[should_panic(expected = "Theme variables must be defined as a plain object.")]
    fn is_refused_as_the_variables_of_a_nested_theme() {
      stylex_create_theme_nested(
        &folded("'tokens'"),
        &folded("{ color: 'red' }"),
        &mut StateManager::leaked_default(),
        &mut IndexMap::default(),
      );
    }
  }

  /// The nested theme refuses before the flat producer below it does.
  #[test]
  #[should_panic(expected = "Theme variables must be defined as a plain object.")]
  fn a_kind_that_is_neither_an_object_nor_a_group_is_refused_as_nested_theme_variables() {
    stylex_create_theme_nested(
      &a_kind_no_producer_reads(),
      &folded("{ color: 'red' }"),
      &mut StateManager::leaked_default(),
      &mut IndexMap::default(),
    );
  }

  /// Variable names are derived from the export the group is bound to.
  mod an_unbound_variable_group {
    use super::*;

    #[test]
    #[should_panic(expected = "Export identifier is not set.")]
    fn is_refused_by_define_vars() {
      stylex_define_vars(
        &folded("{ color: 'red' }"),
        &mut StateManager::leaked_default(),
      );
    }

    #[test]
    #[should_panic(expected = "Export identifier is not set.")]
    fn is_refused_by_define_consts() {
      stylex_define_consts(
        &folded("{ color: 'red' }"),
        &mut StateManager::leaked_default(),
      );
    }
  }

  /// Every overridden name has to belong to the overridden group.
  mod a_theme_override {
    use super::*;

    use stylex_state::theme_ref::ThemeRef;

    fn a_variable_group() -> EvaluateResultValue<'static> {
      EvaluateResultValue::ThemeRef(ThemeRef::new("tokens.stylex.js", "tokens", "x"))
    }

    #[test]
    #[should_panic(expected = "The referenced theme variable was not found.")]
    fn is_refused_when_the_group_declares_no_such_variable() {
      stylex_create_theme(
        &folded("{ __varGroupHash__: 'xtokens', colour: 'var(--xcolour)' }"),
        &folded("{ padding: '4px' }"),
        &mut StateManager::leaked_default(),
        &mut IndexMap::default(),
      );
    }

    #[test]
    #[should_panic(expected = "Expected a string value but received a non-string expression.")]
    fn is_refused_when_the_variable_it_names_spells_no_text() {
      stylex_create_theme(
        &folded("{ __varGroupHash__: 'xtokens', colour: { nested: 1 } }"),
        &folded("{ colour: 'red' }"),
        &mut StateManager::leaked_default(),
        &mut IndexMap::default(),
      );
    }

    /// A group answers a variable name for any key but its own two methods.
    #[test]
    #[should_panic(expected = "Expected a CSS custom property (variable) reference.")]
    fn is_refused_when_it_names_a_method_of_the_group() {
      stylex_create_theme(
        &a_variable_group(),
        &folded("{ toString: 'red' }"),
        &mut StateManager::leaked_default(),
        &mut IndexMap::default(),
      );
    }
  }
}
