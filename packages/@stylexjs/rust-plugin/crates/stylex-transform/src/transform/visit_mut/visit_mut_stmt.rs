use stylex_oxc_ast::{
  ast::{Declaration, ExportDefaultDeclarationKind, Statement},
  span::GetSpan,
  visit::walk_mut,
};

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
      if self.unsited(stmt.span()) && !decorators_before(stmt) {
        return;
      }
      walk_mut::walk_statement(self, stmt);
    }
  }
}

/// Whether `stmt` is an export of a decorated class: its decorators may come
/// before `export`, outside the statement's span.
fn decorators_before(stmt: &Statement<'_>) -> bool {
  match stmt {
    Statement::ExportDeclaration(export) => matches!(
      &export.declaration,
      Declaration::ClassDeclaration(class) if !class.decorators.is_empty()
    ),
    Statement::ExportDefaultDeclaration(export) => matches!(
      &export.declaration,
      ExportDefaultDeclarationKind::ClassDeclaration(class) if !class.decorators.is_empty()
    ),
    _ => false,
  }
}
