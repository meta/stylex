use stylex_utils::collections::FxIndexMap as IndexMap;
use std::rc::Rc;
use stylex_constants::constants::{
  api_names::STYLEX_UNSTABLE_CREATE_THEME_NESTED,
  messages::{ONLY_OVERRIDE_DEFINE_VARS_NESTED, non_static_value},
};
use stylex_macros::stylex_panic;
use stylex_oxc_ast::{
  AstBuilder,
  ast::{CallExpression as CallExpr, Expression as Expr},
};

use crate::{
  StyleXTransform,
  shared::utils::style_validators::validate_nested_theme_variables,
  shared::{
    transformers::stylex_create_theme_nested::stylex_create_theme_nested,
    utils::{
      core::{
        dev_class_name::{convert_theme_to_dev_styles, convert_theme_to_test_styles},
        js_to_ast::convert_values_to_ast,
      },
      validators::{argument_at, folded_style_object, reported_at, validate_define_call},
    },
  },
  transform::stylex::visitor_utils::{build_eval_config, is_call_to},
  transform::value_host::{AstHost, folded_object, nested_theme_vars_input},
};
use stylex_diagnostics::code_frame::build_code_frame_error;
use stylex_evaluator::{
  evaluate::{evaluate, evaluate_with_functions},
  evaluate_result::refusal_site,
};
use stylex_state::{
  evaluate_result_value::EvaluateResultValue, functions::FunctionMap, state_manager::ImportKind,
};

impl<'a> StyleXTransform<'a> {
  pub(crate) fn transform_stylex_create_theme_nested_call(
    &mut self,
    call: &CallExpr<'a>,
  ) -> Option<Expr<'a>> {
    if !is_call_to(
      call,
      &self.state,
      ImportKind::CreateThemeNested,
      STYLEX_UNSTABLE_CREATE_THEME_NESTED,
    ) {
      return None;
    }

    validate_define_call(
      call,
      STYLEX_UNSTABLE_CREATE_THEME_NESTED,
      2,
      &mut self.state,
    );

    let first_arg = argument_at(call, 0, STYLEX_UNSTABLE_CREATE_THEME_NESTED);

    let second_arg = argument_at(call, 1, STYLEX_UNSTABLE_CREATE_THEME_NESTED);

    let evaluated_arg1 = evaluate(first_arg, &mut self.state, &FunctionMap::default());

    // A refusal keeps its own message and position; a confident fold with no value (only the
    // evaluator's memo produces one, unreachable here) uses this message.
    let Some(variables) = evaluated_arg1.value.filter(|_| evaluated_arg1.confident) else {
      stylex_panic!(
        "{}",
        build_code_frame_error(
          &self.call_as_expr(call),
          refusal_site(evaluated_arg1.deopt, first_arg),
          &non_static_value(STYLEX_UNSTABLE_CREATE_THEME_NESTED),
          &mut self.state,
        )
      )
    };

    let variables = if matches!(variables, EvaluateResultValue::ThemeRef(_)) {
      variables
    } else {
      match stylex_evaluator::evaluate::materialize_result(&variables, &self.state) {
        Ok(Some(expression)) => EvaluateResultValue::Expr(self.state.allocator().alloc(expression)),
        Ok(None) => stylex_panic!(
          "{}",
          build_code_frame_error(
            &self.call_as_expr(call),
            &self.call_as_expr(call),
            ONLY_OVERRIDE_DEFINE_VARS_NESTED,
            &mut self.state,
          )
        ),
        Err(error) => stylex_panic!("{}", error),
      }
    };
    {
      let mut host = AstHost::without_functions(&mut self.state);
      let variables = nested_theme_vars_input(&variables, &mut host);
      reported_at(call.span, || validate_nested_theme_variables(&variables));
    }

    let function_map = Rc::new(build_eval_config(&mut self.state));
    let evaluated_arg2 = evaluate_with_functions(second_arg, &mut self.state, function_map);

    // The shared one-object reader reports refused, empty and non-object folds.
    let overrides = folded_style_object(
      evaluated_arg2,
      call,
      second_arg,
      STYLEX_UNSTABLE_CREATE_THEME_NESTED,
      &mut self.state,
    );

    let (mut overrides_obj, injected_styles) = {
      // The arguments' nodes come from the host that answers for them.
      let mut host = AstHost::without_functions(&mut self.state);
      let variables = nested_theme_vars_input(&variables, &mut host);
      let overrides = folded_object(&overrides, &mut host);
      stylex_create_theme_nested(variables, &overrides, &mut host, &mut IndexMap::default())
    };

    let var_name = self.call_var_name(call);

    if self.state.is_test() {
      overrides_obj =
        convert_theme_to_test_styles(&var_name, &overrides_obj, self.state.get_filename());
    } else if self.state.is_dev() {
      overrides_obj =
        convert_theme_to_dev_styles(&var_name, &overrides_obj, self.state.get_filename());
    }

    let result_ast =
      convert_values_to_ast(&AstBuilder::new(self.state.allocator()), &overrides_obj);

    let injected_styles = self.state.take_nested_rules_before(injected_styles);

    self
      .state
      .register_styles(call, &injected_styles, &result_ast, None);

    Some(result_ast)
  }
}
