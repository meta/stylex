use std::hash::{Hash, Hasher};

use stylex_oxc_ast::{Atom, ast::Expression};
use stylex_utils::hash::{expr_eq, stable_hash_spanned};

use stylex_enums::top_level_expression::TopLevelExpressionKind;

/// A top-level expression the transform found, its node an arena clone owned by no tree.
#[derive(Debug, Clone)]
pub struct TopLevelExpression<'a>(
  pub TopLevelExpressionKind,
  pub &'a Expression<'a>,
  pub Option<Atom>,
);

/// SWC's derived `PartialEq`: the expression compares as a node, spans and contexts included.
impl PartialEq for TopLevelExpression<'_> {
  fn eq(&self, other: &Self) -> bool {
    self.0 == other.0 && self.2 == other.2 && expr_eq(self.1, other.1)
  }
}

impl Eq for TopLevelExpression<'_> {}

impl Hash for TopLevelExpression<'_> {
  fn hash<H: Hasher>(&self, state: &mut H) {
    self.0.hash(state);
    stable_hash_spanned(self.1).hash(state);
    self.2.hash(state);
  }
}
