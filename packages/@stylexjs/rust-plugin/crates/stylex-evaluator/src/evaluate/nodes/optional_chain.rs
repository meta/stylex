//! Optional chains.
//!
//! SWC wrapped each optional link (`a?.b`, `a?.()`) in an `OptChainExpr` of its own, and the
//! whole chain in one more where it went on past its last optional link. oxc writes the chain as
//! one `ChainExpression` whose links carry an `optional` flag, so a link with the flag is read
//! here as SWC's `OptChainExpr` over it, and the chain as SWC's outermost one.
use super::super::*;
use stylex_oxc_ast::ast::{ChainElement, ChainExpression as OptChainExpr};

pub(in super::super) fn evaluate<'a>(
  opt_chain: &OptChainExpr<'a>,
  path: &Expr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  match &opt_chain.expression {
    ChainElement::CallExpression(_) => deopt(
      path,
      state,
      &unsupported_expression("OptionalCallExpression"),
    ),
    // A chain that ends on its optional link is that link.
    element => match element.as_member_expression() {
      Some(member) => link(member, state, traversal_state, fns),
      // `a?.b!` keeps its non-null assertion inside the chain, as SWC did.
      None => match element {
        ChainElement::TSNonNullExpression(non_null) => {
          evaluate_cached(&non_null.expression, state, traversal_state, fns)
        },
        _ => deopt(
          path,
          state,
          &unsupported_expression(get_expr_node_kind(path)),
        ),
      },
    },
  }
}

/// An optional member link, which SWC wrapped in an `OptChainExpr`.
pub(in super::super) fn evaluate_link<'a>(
  member: &MemberExpr<'a>,
  _path: &Expr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  link(member, state, traversal_state, fns)
}

fn link<'a>(
  member: &MemberExpr<'a>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  fns: &FunctionMap<'a>,
) -> Option<EvaluateResultValue<'a>> {
  let base_result = evaluate_cached(member.object(), state, traversal_state, fns);

  let should_short_circuit = match &base_result {
    Some(EvaluateResultValue::Expr(base_expr)) => {
      matches!(base_expr, Expr::NullLiteral(_))
        || (matches!(base_expr, Expr::Identifier(ident) if is_js_undefined(ident)))
    },
    None => true,

    _ => false,
  };

  if should_short_circuit {
    None
  } else {
    // The link read as a plain member expression, as SWC read the `MemberExpr` inside its
    // `OptChainExpr`.
    let member_expr = Expr::from(clone_keep(member, state.allocator));
    folded_once(
      &member_expr,
      state,
      traversal_state,
      |state, traversal_state| {
        super::member_expression::evaluate(member, &member_expr, state, traversal_state, fns)
      },
    )
  }
}

#[cfg(test)]
#[path = "tests/optional_chain_tests.rs"]
mod optional_chain_tests;
