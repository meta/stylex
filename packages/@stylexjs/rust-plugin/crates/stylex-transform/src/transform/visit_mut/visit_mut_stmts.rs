use stylex_oxc_ast::{allocator::Vec as ArenaVec, ast::Statement, visit::walk_mut};

use crate::StyleXTransform;
use stylex_enums::core::TransformationCycle;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_stmts_impl(&mut self, stmts: &mut ArenaVec<'a, Statement<'a>>) {
    if self.state.cycle == TransformationCycle::Finalize {
      // The emitter must see the statements that lose an empty statement.
      for stmt in stmts.iter() {
        if let Statement::EmptyStatement(empty) = stmt {
          self.emit_log.touch(empty.span);
        }
      }
      stmts.retain(|stmt| !matches!(stmt, Statement::EmptyStatement(..)));
    } else {
      walk_mut::walk_statements(self, stmts);
    }
  }
}
