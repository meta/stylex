use stylex_oxc_ast::{allocator::Vec as ArenaVec, ast::Statement, visit::walk_mut};

use crate::StyleXTransform;
use stylex_enums::core::TransformationCycle;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_stmts_impl(&mut self, stmts: &mut ArenaVec<'a, Statement<'a>>) {
    if self.state.cycle == TransformationCycle::Finalize {
      stmts.retain(|stmt| !matches!(stmt, Statement::EmptyStatement(..)));
    } else {
      walk_mut::walk_statements(self, stmts);
    }
  }
}
