use std::rc::Rc;
use stylex_constants::constants::messages::expected_call_expression;

use stylex_ast::ast::convertors::create_string_expr;
use stylex_macros::stylex_panic;
use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression as Expr, VariableDeclarator as VarDeclarator},
};
use stylex_utils::collections::FxIndexMap as IndexMap;

use crate::{
  StyleXTransform,
  shared::{
    transformers::stylex_keyframes::stylex_keyframes,
    utils::{
      style_validators::assert_valid_keyframes,
      validators::{
        argument_at, folded_style_object, is_keyframes_call, reported_at,
        validate_stylex_keyframes_indent,
      },
    },
  },
  transform::stylex::visitor_utils::rule_call_eval_config,
  transform::value_host::{AstHost, folded_object},
};
use stylex_ast::ast::convertors::init_call;
use stylex_constants::constants::api_names::STYLEX_KEYFRAMES;
use stylex_evaluator::evaluate::evaluate_with_functions;
use stylex_state::functions::RuleCallHelpers;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn transform_stylex_keyframes_call(
    &mut self,
    var_decl: &VarDeclarator<'a>,
  ) -> Option<Expr<'a>> {
    let is_keyframes_call = is_keyframes_call(var_decl, &self.state);

    if is_keyframes_call {
      validate_stylex_keyframes_indent(var_decl, &mut self.state);

      let call = match init_call(var_decl) {
        Some(call) => call,
        None => stylex_panic!("{}", expected_call_expression(STYLEX_KEYFRAMES)),
      };

      let first_arg = argument_at(call, 0, STYLEX_KEYFRAMES);

      let function_map = rule_call_eval_config(&mut self.state, RuleCallHelpers::FirstThatWorks);

      let evaluated_arg = evaluate_with_functions(first_arg, &mut self.state, function_map);

      // Matches Babel: unreadable arguments and non-object frames are refused at the declarator.
      let value = reported_at(var_decl.span, || {
        folded_style_object(
          evaluated_arg,
          call,
          first_arg,
          STYLEX_KEYFRAMES,
          &mut self.state,
        )
      });

      let mut host = AstHost::without_functions(&mut self.state);
      let frames = folded_object(&value, &mut host);

      reported_at(var_decl.span, || {
        assert_valid_keyframes(Some(&frames), &mut host)
      });

      let (animation_name, injectable_style) = stylex_keyframes(&frames, &mut host);
      drop(host);

      let mut injected_styles = IndexMap::default();

      injected_styles.insert(animation_name.clone().into(), Rc::new(injectable_style));

      let result_ast = create_string_expr(
        &AstBuilder::new(self.state.allocator()),
        animation_name.as_str(),
      );

      self
        .state
        .register_styles(call, &injected_styles, &result_ast, None);

      Some(result_ast)
    } else {
      None
    }
  }
}
