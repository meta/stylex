use std::rc::Rc;
use stylex_constants::constants::messages::expected_call_expression;

use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_ast::ast::convertors::create_string_expr;
use stylex_macros::stylex_panic;
use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression as Expr, VariableDeclarator as VarDeclarator},
  span::GetSpan,
};

use crate::{
  StyleXTransform,
  shared::{
    transformers::stylex_position_try::stylex_position_try,
    utils::style_validators::{assert_valid_position_try, assert_valid_properties},
    utils::validators::{
      argument_at, folded_producer_object, is_position_try_call, reported_at,
      validate_stylex_position_try_indent,
    },
  },
  transform::stylex::visitor_utils::rule_call_eval_config,
  transform::value_host::{AstHost, folded_object},
};
use stylex_ast::ast::convertors::init_call;
use stylex_constants::constants::{
  api_names::STYLEX_POSITION_TRY, common::VALID_POSITION_TRY_PROPERTIES,
  messages::POSITION_TRY_INVALID_PROPERTY,
};
use stylex_evaluator::evaluate::evaluate_with_functions;
use stylex_state::functions::RuleCallHelpers;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn transform_stylex_position_try_call(
    &mut self,
    var_decl: &VarDeclarator<'a>,
  ) -> Option<Expr<'a>> {
    let is_position_try_call = is_position_try_call(var_decl, &self.state);

    if is_position_try_call {
      validate_stylex_position_try_indent(var_decl, &mut self.state);

      let call = match init_call(var_decl) {
        Some(call) => call,
        None => stylex_panic!("{}", expected_call_expression(STYLEX_POSITION_TRY)),
      };

      let first_arg = argument_at(call, 0, STYLEX_POSITION_TRY);

      let function_map = rule_call_eval_config(&mut self.state, RuleCallHelpers::FirstThatWorks);

      let evaluated_arg = evaluate_with_functions(first_arg, &mut self.state, function_map);

      let plain_object = folded_producer_object(
        evaluated_arg,
        call,
        first_arg,
        STYLEX_POSITION_TRY,
        &mut self.state,
      );

      let mut host = AstHost::without_functions(&mut self.state);
      let plain_node = folded_object(&plain_object, &mut host);

      // Matches Babel: the folded value is refused at the argument.
      let argument = first_arg.span();
      reported_at(argument, || {
        assert_valid_position_try(Some(&plain_node), &mut host)
      });
      reported_at(argument, || {
        assert_valid_properties(
          Some(&plain_node),
          &*VALID_POSITION_TRY_PROPERTIES,
          POSITION_TRY_INVALID_PROPERTY,
          &mut host,
        )
      });

      let (position_try_name, injectable_style) = stylex_position_try(&plain_node, &mut host);
      drop(host);

      let mut injected_styles = IndexMap::default();

      injected_styles.insert(position_try_name.clone().into(), Rc::new(injectable_style));

      let result_ast = create_string_expr(
        &AstBuilder::new(self.state.allocator()),
        position_try_name.as_str(),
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
