#[cfg(test)]
mod stylex_define_vars_nested {
  use crate::tests::support::{allocator, expr};
  use crate::{
    shared::transformers::stylex_define_vars_nested::stylex_define_vars_nested,
    shared::utils::core::stylex_nested_utils::UnflattenedCompiledStylesValue,
    transform::value_host::{AstHost, folded_object},
  };
  use stylex_state::{evaluate_result_value::EvaluateResultValue, state_manager::StateManager};
  use stylex_structures::stylex_options::StyleXOptions;
  use stylex_types::enums::data_structures::injectable_style::InjectableStyleKind;

  /// `stylex_define_vars_nested` on an evaluated object.
  fn define_vars_nested(
    value: &EvaluateResultValue<'static>,
    state: &mut StateManager<'static>,
  ) -> (
    stylex_utils::collections::FxIndexMap<String, UnflattenedCompiledStylesValue>,
    stylex_state::types::InjectableStylesMap,
  ) {
    let mut host = AstHost::without_functions(state);
    let variables = folded_object(value, &mut host);
    stylex_define_vars_nested(&variables, host.state())
  }

  fn create_test_state_manager() -> StateManager<'static> {
    let options = StyleXOptions::default()
      .with_class_name_prefix("x")
      .with_debug(false);
    let mut state = StateManager::new(allocator(), options);
    state.export_id = Some("test/tokens.stylex.js//tokens".to_string());
    state
  }

  fn as_string_leaf(value: &UnflattenedCompiledStylesValue) -> &str {
    let UnflattenedCompiledStylesValue::Leaf(value) = value else {
      panic!("expected leaf")
    };
    let Some(value) = value.as_string() else {
      panic!("expected string leaf")
    };
    value
  }

  fn deeply_nested_fixture() -> EvaluateResultValue<'static> {
    EvaluateResultValue::Expr(expr(
      "{ button: { primary: { background: '#00FF00' }, secondary: { background: '#CCCCCC' } } }",
    ))
  }

  #[test]
  fn handles_deeply_nested_tokens_3_levels() {
    let mut state = create_test_state_manager();
    let (js_output, css_output) = define_vars_nested(&deeply_nested_fixture(), &mut state);

    let Some(UnflattenedCompiledStylesValue::Object(button)) = js_output.get("button") else {
      panic!("expected button namespace")
    };
    let Some(UnflattenedCompiledStylesValue::Object(primary)) = button.get("primary") else {
      panic!("expected primary namespace")
    };
    let Some(UnflattenedCompiledStylesValue::Object(secondary)) = button.get("secondary") else {
      panic!("expected secondary namespace")
    };
    assert!(as_string_leaf(&primary["background"]).starts_with("var(--"));
    assert!(as_string_leaf(&secondary["background"]).starts_with("var(--"));

    let all_css = css_output
      .values()
      .map(|style| match style.as_ref() {
        InjectableStyleKind::Regular(style) => style.ltr.as_str(),
        InjectableStyleKind::Const(_) => "",
      })
      .collect::<String>();
    assert!(all_css.contains("#00FF00"));
    assert!(all_css.contains("#CCCCCC"));
  }
}
