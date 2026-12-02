use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_macros::stylex_panic;
use stylex_oxc_ast::{
  AstBuilder,
  ast::{CallExpression as CallExpr, Expression as Expr},
};

use crate::{
  StyleXTransform,
  shared::utils::style_validators::validate_theme_variables,
  shared::{
    transformers::stylex_create_theme::stylex_create_theme_from_group,
    utils::{
      core::{
        dev_class_name::{convert_theme_to_dev_styles, convert_theme_to_test_styles},
        js_to_ast::convert_values_to_ast,
      },
      validators::{
        argument_at, is_create_theme_call, reported_at, validate_stylex_create_theme_indent,
      },
    },
  },
  transform::stylex::style_fns::{get_keyframes_fn, get_position_try_fn, get_types_fn},
  transform::stylex::visitor_utils::{
    apply_unstable_conditional, insert_stylex_identifier_entry, register_env_in_namespace_fold,
    register_stylex_helper, register_stylex_identifier,
  },
  transform::value_host::{AstHost, folded_object, theme_vars_input},
};
use stylex_constants::constants::{
  api_names::{STYLEX_CREATE_THEME, STYLEX_KEYFRAMES, STYLEX_TYPES},
  messages::{non_static_value, non_style_object},
};
use stylex_diagnostics::code_frame::build_code_frame_error;
use stylex_evaluator::evaluate::evaluate;
use stylex_state::{
  functions::{FunctionConfigType, FunctionMap},
  state_manager::ImportKind,
};

impl<'a> StyleXTransform<'a> {
  pub(crate) fn transform_stylex_create_theme_call(
    &mut self,
    call: &CallExpr<'a>,
  ) -> Option<Expr<'a>> {
    let is_create_theme_call = is_create_theme_call(call, &self.state);

    if is_create_theme_call {
      let (_, parent_var_decl) = self.get_call_var_name(call);

      validate_stylex_create_theme_indent(parent_var_decl, call, &mut self.state);

      let first_arg = argument_at(call, 0, STYLEX_CREATE_THEME);

      let second_arg = argument_at(call, 1, STYLEX_CREATE_THEME);

      let mut function_map = FunctionMap::default();

      let types_fn = FunctionConfigType::Regular(get_types_fn());

      register_stylex_helper(
        &self.state,
        &mut function_map,
        ImportKind::Keyframes,
        STYLEX_KEYFRAMES,
        &FunctionConfigType::Regular(get_keyframes_fn()),
      );

      // `positionTry` and `types` are read by name only, not as namespace members.
      register_stylex_identifier(
        &self.state,
        &mut function_map,
        ImportKind::PositionTry,
        &FunctionConfigType::Regular(get_position_try_fn()),
      );

      register_stylex_identifier(&self.state, &mut function_map, ImportKind::Types, &types_fn);

      // `types` is in the namespace fold because a theme reads `stylex.types` off a spread
      // namespace.
      for name in self.state.stylex_imports() {
        insert_stylex_identifier_entry(
          &mut function_map.identifiers,
          name,
          STYLEX_TYPES.into(),
          types_fn.clone(),
        );
      }

      apply_unstable_conditional(&self.state, &mut function_map);

      self.state.apply_stylex_env(&mut function_map);

      // `env` is in the fold for the same reason as `types`.
      register_env_in_namespace_fold(&self.state, &mut function_map);

      let function_map: Box<FunctionMap<'a>> = Box::new(function_map);

      let evaluated_arg1 = evaluate(first_arg, &mut self.state, &function_map);

      // A refusal keeps its own message and position; a confident fold with no value (only the
      // evaluator's memo produces one, unreachable here) uses this message.
      let Some(variables) = evaluated_arg1.value.filter(|_| evaluated_arg1.confident) else {
        stylex_panic!(
          "{}",
          build_code_frame_error(
            &self.call_as_expr(call),
            &self.call_as_expr(call),
            &non_static_value(STYLEX_CREATE_THEME),
            &mut self.state,
          )
        )
      };

      let evaluated_arg2 = evaluate(second_arg, &mut self.state, &function_map);

      assert!(
        evaluated_arg2.confident,
        "{}",
        build_code_frame_error(
          &self.call_as_expr(call),
          &self.call_as_expr(call),
          &non_static_value(STYLEX_CREATE_THEME),
          &mut self.state,
        )
      );

      let overrides = match evaluated_arg2.value {
        Some(value) => {
          let expression = match stylex_evaluator::evaluate::materialize_result(&value, &self.state)
          {
            Ok(Some(expression)) => expression,
            Ok(None) => stylex_panic!(
              "{}",
              build_code_frame_error(
                &self.call_as_expr(call),
                &self.call_as_expr(call),
                &non_style_object(STYLEX_CREATE_THEME),
                &mut self.state,
              )
            ),
            Err(error) => stylex_panic!("{}", error),
          };
          if !matches!(expression, Expr::ObjectExpression(_)) {
            stylex_panic!(
              "{}",
              build_code_frame_error(
                &self.call_as_expr(call),
                &self.call_as_expr(call),
                &non_style_object(STYLEX_CREATE_THEME),
                &mut self.state,
              )
            );
          }
          stylex_state::evaluate_result_value::EvaluateResultValue::Expr(
            self.state.allocator().alloc(expression),
          )
        },
        None => stylex_panic!(
          "{}",
          build_code_frame_error(
            &self.call_as_expr(call),
            &self.call_as_expr(call),
            &non_style_object(STYLEX_CREATE_THEME),
            &mut self.state,
          )
        ),
      };

      // Matches Babel: the override shape is checked before the theme group, framed at the call.
      let mut host = AstHost::without_functions(&mut self.state);
      let theme_group = reported_at(call.span, || {
        let variables = theme_vars_input(&variables, &mut host);
        validate_theme_variables(variables)
      });

      let overrides = folded_object(&overrides, &mut host);
      let (mut overrides_obj, inject_styles) = stylex_create_theme_from_group(
        theme_group,
        &overrides,
        &mut host,
        &mut IndexMap::default(),
      );
      drop(host);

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

      let injected_styles = self.state.take_nested_rules_before(inject_styles);

      self
        .state
        .register_styles(call, &injected_styles, &result_ast, None);

      Some(result_ast)
    } else {
      None
    }
  }
}
