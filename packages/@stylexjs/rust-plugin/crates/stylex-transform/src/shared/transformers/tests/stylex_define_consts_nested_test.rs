#[cfg(test)]
mod stylex_define_consts_nested {
  use crate::tests::support::{allocator, expr};
  use stylex_structures::stylex_options::StyleXOptions;

  use crate::{
    shared::transformers::stylex_define_consts_nested::stylex_define_consts_nested,
    shared::utils::core::stylex_nested_utils::UnflattenedCompiledStylesValue,
    transform::value_host::{AstHost, folded_object},
  };
  use stylex_state::{evaluate_result_value::EvaluateResultValue, state_manager::StateManager};

  fn create_test_state_manager() -> StateManager<'static> {
    let options = StyleXOptions::default()
      .with_class_name_prefix("x")
      .with_debug(false);
    let mut state = StateManager::new(allocator(), options);
    state.export_id = Some("test/tokens.stylex.js//tokens".to_string());
    state
  }

  fn deeply_nested_consts_fixture() -> EvaluateResultValue<'static> {
    EvaluateResultValue::Expr(expr(
      "{ colors: { slate: { light: '#f1f5f9', dark: '#1e293b' }, brand: { primary: '#3b82f6' } } }",
    ))
  }

  #[test]
  fn handles_deeply_nested_constants() {
    let mut state = create_test_state_manager();
    let fixture = deeply_nested_consts_fixture();
    let mut host = AstHost::without_functions(&mut state);
    let constants = folded_object(&fixture, &mut host);
    let (js_output, _) = stylex_define_consts_nested(&constants, host.state());

    let Some(UnflattenedCompiledStylesValue::Object(colors)) = js_output.get("colors") else {
      panic!("expected colors namespace")
    };
    let Some(UnflattenedCompiledStylesValue::Object(slate)) = colors.get("slate") else {
      panic!("expected slate namespace")
    };
    assert!(matches!(
      slate["light"],
      UnflattenedCompiledStylesValue::Leaf(_)
    ));
    assert!(matches!(
      slate["dark"],
      UnflattenedCompiledStylesValue::Leaf(_)
    ));
    let Some(UnflattenedCompiledStylesValue::Object(brand)) = colors.get("brand") else {
      panic!("expected brand namespace")
    };
    assert!(matches!(
      brand["primary"],
      UnflattenedCompiledStylesValue::Leaf(_)
    ));
  }
}
