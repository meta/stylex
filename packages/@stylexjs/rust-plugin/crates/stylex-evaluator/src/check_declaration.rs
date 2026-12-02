use stylex_ast::ast::factories::create_invalid_expr;
use stylex_enums::declaration_type::DeclarationType;
use stylex_oxc_ast::ast::{Expression as Expr, IdentifierReference as Ident};

use crate::state::EvaluationState;
use stylex_constants::constants::evaluation_errors::{UNDEFINED_CONST, unsupported_expression};
use stylex_state::{evaluate_result_value::EvaluateResultValue, state_manager::StateManager};

use super::evaluate::{deopt, deopt_at_declaration};

/// The tail of the reference chain (`evaluate-path.js:685-690`, 0.19.0): a name whose binding holds no initializer to fold is refused for the kind of declaration it names, or for naming nothing this compiler can resolve.
pub(crate) fn check_ident_declaration<'a>(
  ident: &Ident<'a>,
  declared_as: Option<DeclarationType>,
  state: &mut EvaluationState<'a>,
  traversal_state: &mut StateManager<'a>,
  path: &Expr<'a>,
) -> Option<EvaluateResultValue<'a>> {
  match declared_as {
    Some(decl_type) => deopt_at_declaration(
      path,
      ident.name.as_str(),
      state,
      traversal_state,
      &match decl_type {
        DeclarationType::Class => unsupported_expression("ClassDeclaration"),
        DeclarationType::Function => unsupported_expression("FunctionDeclaration"),
      },
    ),
    None => {
      if let Some(fault) = traversal_state.opaque_declaration_fault(ident) {
        let declaration = create_invalid_expr(traversal_state.builder(), fault.span);
        return deopt(
          &declaration,
          state,
          &unsupported_expression(fault.kind.babel_node_kind()),
        );
      }
      deopt(path, state, UNDEFINED_CONST)
    },
  }
}
