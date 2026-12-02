//! The evaluator's callbacks for `keyframes`, `positionTry` and `types`: the
//! evaluator folds a call to them with an oxc value, and these adapters hand
//! the style transformers a folded value and give the evaluator back an
//! expression.

use std::rc::Rc;

use stylex_ast::ast::convertors::create_string_expr;
use stylex_enums::value_with_default::ValueWithDefault;
use stylex_macros::stylex_panic;
use stylex_oxc_ast::{AstBuilder, allocator::GetAllocator, ast::Expression as Expr};
use stylex_state::{
  functions::{FunctionConfig, FunctionType},
  state_manager::StateManager,
};

use crate::{
  shared::transformers::{
    named_rule::NamedRuleTransformer, stylex_keyframes::stylex_keyframes,
    stylex_position_try::stylex_position_try, stylex_types::FN_MAP,
  },
  transform::value_host::AstHost,
};

/// Runs the transformer, keeps its rule, and folds the call to the rule name.
pub(crate) fn fold_to_rule_name<'a>(
  expr: Expr<'a>,
  state: &mut StateManager<'a>,
  transformer: NamedRuleTransformer,
) -> Expr<'a> {
  let allocator = state.allocator();
  let (name, rule) = {
    let mut host = AstHost::without_functions(state);
    let node = host.owned_node(allocator.alloc(expr));
    transformer(&node, &mut host)
  };

  let folded = create_string_expr(&AstBuilder::new(allocator), &name);

  state.file_evaluation_rule(name.into(), Rc::new(rule));

  // Tells the evaluator memo this fold had a side effect it cannot replay.
  state.note_evaluation_rule_filed();

  folded
}

pub(crate) fn get_keyframes_fn<'a>() -> FunctionConfig<'a> {
  FunctionConfig {
    fn_ptr: FunctionType::StylexExprFn(|expr, state| {
      fold_to_rule_name(expr, state, stylex_keyframes)
    }),
    takes_path: false,
  }
}

pub(crate) fn get_position_try_fn<'a>() -> FunctionConfig<'a> {
  FunctionConfig {
    fn_ptr: FunctionType::StylexExprFn(|expr, state| {
      fold_to_rule_name(expr, state, stylex_position_try)
    }),
    takes_path: false,
  }
}

pub(crate) fn get_types_fn<'a>() -> FunctionConfig<'a> {
  FunctionConfig {
    fn_ptr: FunctionType::StylexFnsFactory(
      |prop_name, builder| -> Rc<dyn Fn(ValueWithDefault) -> Expr<'a> + 'a> {
        let css_type = *FN_MAP
          .get(prop_name.as_str())
          .unwrap_or_else(|| stylex_panic!(r#"Function "{}" not found"#, prop_name));
        let builder = AstBuilder::new(builder.allocator());

        Rc::new(move |value| css_type(value).to_expr(&builder))
      },
    ),
    takes_path: false,
  }
}
