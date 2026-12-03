//! Which declaration binds a name.

#[cfg(test)]
#[path = "initializer_snapshot_tests.rs"]
mod initializer_snapshot_tests;

use stylex_ast::ast::factories::create_var_declarator;
use stylex_macros::{stylex_panic, stylex_unimplemented};
use stylex_oxc_ast::{
  IdentLike,
  ast::{Expression as Expr, VariableDeclarator as VarDeclarator},
  binding_of_id,
  span::Span,
};

use crate::{
  functions::{FunctionConfigType, FunctionMap, FunctionType},
  state_manager::StateManager,
};

/// Where the declaration `ident` reads is, and its initializer: one retained arena node per
/// declaration, so every reference borrows the same initializer.
pub fn get_var_decl_parts_by_ident<'a>(
  ident: &impl IdentLike<'a>,
  traversal_state: &mut StateManager<'a>,
  functions: &FunctionMap<'a>,
) -> Option<(Span, Option<&'a Expr<'a>>)> {
  if let Some(parts) = traversal_state.declaration_parts(ident) {
    return Some(parts);
  }

  get_var_decl_by_ident(ident, traversal_state, functions)
    .map(|declarator| (declarator.span, declarator.init.as_ref()))
}

/// The declarator `ident` reads, an arena node the state holds (or one built for a mapper).
pub fn get_var_decl_by_ident<'a>(
  ident: &impl IdentLike<'a>,
  traversal_state: &mut StateManager<'a>,
  functions: &FunctionMap<'a>,
) -> Option<&'a VarDeclarator<'a>> {
  if let Some(var_decl) = traversal_state.declaration_of(ident) {
    return Some(var_decl);
  }

  if let Some(func) = functions.identifiers.get(ident.sym().as_str()) {
    match func.as_ref() {
      FunctionConfigType::Regular(func) => match &func.fn_ptr {
        FunctionType::Mapper(func) => {
          let result = func();

          let b = traversal_state.builder();
          let var_decl = create_var_declarator(b, binding_of_id(b, ident.to_id()), result);

          return Some(traversal_state.allocator().alloc(var_decl));
        },
        _ => stylex_panic!("Function type not supported: {:?}", func),
      },
      FunctionConfigType::Map(_) => {
        stylex_unimplemented!("Map values are not supported in this context.")
      },
      FunctionConfigType::IndexMap(_) => {
        stylex_unimplemented!("IndexMap values are not supported in this context.")
      },
      FunctionConfigType::EnvObject(_) => return None,
    }
  }

  None
}
