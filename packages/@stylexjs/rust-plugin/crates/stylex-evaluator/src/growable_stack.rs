//! Stack guards for recursive evaluation and whole-tree operations. Keep logical depth limits separate from allocated stack overhead.

use stylex_oxc_ast::{
  ast::{BindingPattern, Expression as Expr, Statement},
  visit::{Visit, walk},
};
use stylex_structures::evaluation_depth::MAX_EVALUATION_DEPTH_LIMIT;

/// Room to keep in front of a walk that asks again at the next level.
const HEADROOM_PER_LEVEL: usize = 1024 * 1024;

const SEGMENT: usize = 16 * 1024 * 1024;

const BYTES_PER_LEVEL: usize = 64 * 1024;

/// Stack allocation overhead, not extra permitted nesting.
/// Windows fiber guards and entry frames consume part of the requested allocation.
const STACK_ENTRY_RESERVE: usize = if cfg!(windows) { 64 * 1024 } else { 16 * 1024 };

/// The deepest nesting [`grown_for_depth`] will carry.
pub const DEEPEST_CARRIED: usize = MAX_EVALUATION_DEPTH_LIMIT;

/// The largest logical claim [`grown_for_depth`] will ever make.
const LARGEST_CLAIM: usize = 512 * 1024 * 1024;

const _: () = assert!(DEEPEST_CARRIED * BYTES_PER_LEVEL == LARGEST_CLAIM);

/// Runs `work` with room for a few more levels, for a caller that will ask again at the next one.
pub fn grown_per_level<R>(work: impl FnOnce() -> R) -> R {
  stylex_stack::maybe_grow(HEADROOM_PER_LEVEL, SEGMENT, work)
}

/// Runs `work` with room for a descent `levels` deep, for a caller that will not ask again.
pub fn grown_for_depth<R>(levels: usize, work: impl FnOnce() -> R) -> R {
  let claim = claim_for(levels);
  let with_reserve = claim.saturating_add(STACK_ENTRY_RESERVE);

  stylex_stack::maybe_grow(with_reserve, with_reserve, work)
}

/// Whether a descent `levels` deep is one [`grown_for_depth`] can be asked for.
pub fn carriable(levels: usize) -> bool {
  levels <= DEEPEST_CARRIED
}

/// The stack [`grown_for_depth`] asks for at `levels`.
pub(crate) fn claim_for(levels: usize) -> usize {
  levels * BYTES_PER_LEVEL
}

/// Count recursive expression, statement and pattern levels.
pub fn nesting_of(expr: &Expr<'_>) -> usize {
  let mut nesting = Nesting {
    standing: 0,
    deepest: 0,
  };

  nesting.visit_expression(expr);

  nesting.deepest
}

/// The descent [`nesting_of`] measures with: how deep it currently is, and the deepest it has been.
struct Nesting {
  standing: usize,
  deepest: usize,
}

impl Nesting {
  /// One level of the descent, and the room the level under it will need.
  fn one_level_of(&mut self, walk_children: impl FnOnce(&mut Self)) {
    self.standing += 1;
    self.deepest = self.deepest.max(self.standing);

    if carriable(self.standing) {
      grown_per_level(|| walk_children(self));
    }

    self.standing -= 1;
  }
}

impl<'a> Visit<'a> for Nesting {
  fn visit_expression(&mut self, expr: &Expr<'a>) {
    self.one_level_of(|this| walk::walk_expression(this, expr));
  }

  fn visit_statement(&mut self, stmt: &Statement<'a>) {
    self.one_level_of(|this| walk::walk_statement(this, stmt));
  }

  fn visit_binding_pattern(&mut self, pat: &BindingPattern<'a>) {
    self.one_level_of(|this| walk::walk_binding_pattern(this, pat));
  }
}
