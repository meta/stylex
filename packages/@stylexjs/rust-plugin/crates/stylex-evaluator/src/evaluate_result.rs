use stylex_oxc_ast::ast::Expression as Expr;

use stylex_state::{
  evaluate_result_value::EvaluateResultValue,
  types::{DynamicFns, TInlineStyles},
};
use stylex_utils::hash::expr_eq;

#[derive(Debug, Clone)]
pub struct EvaluateResult<'a> {
  pub confident: bool,
  pub value: Option<EvaluateResultValue<'a>>,
  /// The expression the refusal is about, an arena clone owned by no tree.
  pub deopt: Option<&'a Expr<'a>>,
  pub reason: Option<String>,
  pub inline_styles: Option<TInlineStyles<'a>>,
  pub fns: Option<DynamicFns<'a>>,
}

/// SWC's derived `PartialEq`. The refusal path compares as a node, spans and contexts included.
impl PartialEq for EvaluateResult<'_> {
  fn eq(&self, other: &Self) -> bool {
    self.confident == other.confident
      && self.value == other.value
      && match (self.deopt, other.deopt) {
        (Some(left), Some(right)) => expr_eq(left, right),
        (None, None) => true,
        _ => false,
      }
      && self.reason == other.reason
      && self.inline_styles == other.inline_styles
      && self.fns == other.fns
  }
}

impl<'a> EvaluateResult<'a> {
  /// An evaluation that refused to fold, carrying the path and reason a caller turns into a diagnostic where a static value was required.
  pub fn refused(deopt: Option<&'a Expr<'a>>, reason: Option<String>) -> Self {
    Self {
      confident: false,
      value: None,
      deopt,
      reason,
      inline_styles: None,
      fns: None,
    }
  }
}

/// The expression a refusal is reported against, for a caller about to build a code frame.
pub fn refusal_site<'b, 'a>(deopt: Option<&'b Expr<'a>>, argument: &'b Expr<'a>) -> &'b Expr<'a> {
  match deopt {
    Some(deopt) => deopt,
    None => argument,
  }
}
