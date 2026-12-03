use stylex_oxc_ast::{ast::Statement, span::GetSpan, visit::walk_mut};

use crate::StyleXTransform;
use stylex_enums::core::TransformationCycle;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_stmt_impl(&mut self, stmt: &mut Statement<'a>) {
    if self.state.cycle == TransformationCycle::Finalize {
      walk_mut::walk_statement(self, stmt);

      if let Statement::VariableDeclaration(var) = stmt
        && var.declarations.is_empty()
      {
        // A variable declaration without declarators is invalid; replace it with an empty
        // statement.
        *stmt = Statement::new_empty_statement(stylex_oxc_ast::DUMMY_SP, self.state.builder());
      }
    } else {
      if self.unsited_statement(stmt, stmt.span()) {
        return;
      }
      walk_mut::walk_statement(self, stmt);
    }
  }
}
