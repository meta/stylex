use stylex_oxc_ast::{allocator::Vec as ArenaVec, ast::Statement, visit::walk_mut};

use crate::StyleXTransform;
use stylex_enums::core::TransformationCycle;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_stmts_impl(&mut self, stmts: &mut ArenaVec<'a, Statement<'a>>) {
    if self.state.cycle == TransformationCycle::Finalize {
      // The emitter removes them from the authored text.
      let kept = &self.kept_empty_statements;
      let removed = |stmt: &Statement<'_>| matches!(stmt, Statement::EmptyStatement(empty) if !kept.contains(&empty.span.start));
      for stmt in stmts.iter() {
        if removed(stmt) {
          self
            .emit_log
            .removed_statement(stylex_oxc_ast::span::GetSpan::span(stmt));
        }
      }
      stmts.retain(|stmt| !removed(stmt));
    } else {
      walk_mut::walk_statements(self, stmts);
    }
  }
}
