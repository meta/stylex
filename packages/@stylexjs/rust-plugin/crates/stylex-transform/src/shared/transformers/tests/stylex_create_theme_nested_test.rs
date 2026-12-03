#[cfg(test)]
mod stylex_create_theme_nested {
  use stylex_utils::collections::FxIndexMap as IndexMap;

  use crate::shared::transformers::stylex_create_theme_nested::stylex_create_theme_nested;
  use crate::transform::value_host::{AstHost, folded_object, theme_vars_input};
  use stylex_state::{evaluate_result_value::EvaluateResultValue, state_manager::StateManager};

  /// The group answers a name for any key, so it is handed on as is.
  #[test]
  fn overrides_the_group_a_variable_defining_module_exports() {
    use stylex_state::theme_ref::ThemeRef;

    use crate::tests::support::expr;

    let theme_vars =
      EvaluateResultValue::ThemeRef(ThemeRef::new("tokens.stylex.js", "tokens", "x"));

    let overrides = EvaluateResultValue::Expr(expr("{ button: { bgColor: 'green' } }"));
    let mut state = StateManager::leaked_default();
    let mut host = AstHost::without_functions(&mut state);
    let theme_vars = theme_vars_input(&theme_vars, &mut host);
    let overrides = folded_object(&overrides, &mut host);

    let (class_name_output, css_output) =
      stylex_create_theme_nested(theme_vars, &overrides, &mut host, &mut IndexMap::default());

    assert_eq!(css_output.len(), 1);
    assert_eq!(class_name_output.len(), 2);
  }
}
