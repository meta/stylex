//! The indexed initializer is retained, not deep-cloned for every reference.
use super::get_var_decl_parts_by_ident;
use crate::{functions::FunctionMap, state_manager::StateManager};
use stylex_ast::ast::convertors::create_ident_expr;
use stylex_ast::ast::factories::{
  create_binding_ident, create_ident, create_object_expression, create_var_declarator,
};
use stylex_oxc_ast::CloneKeep;

/// A state that declares `value = {}`, and a reference to `value`.
fn declared_value() -> (
  StateManager<'static>,
  stylex_oxc_ast::ast::IdentifierReference<'static>,
) {
  let mut state = StateManager::leaked_default();
  let b = state.builder();
  let declarator = create_var_declarator(
    b,
    create_binding_ident(b, "value"),
    create_object_expression(b, vec![]),
  );
  let id = create_ident(b, "value");
  state.push_declaration(&declarator);
  (state, id)
}

fn replacement(state: &StateManager<'static>) -> stylex_oxc_ast::ast::Expression<'static> {
  create_ident_expr(state.builder(), "replacement")
}

#[test]
fn initializer_snapshot_reuses_the_same_immutable_ast_handle() {
  let (mut state, id) = declared_value();
  let first = get_var_decl_parts_by_ident(&id, &mut state, &FunctionMap::default()).unwrap();
  let second = get_var_decl_parts_by_ident(&id, &mut state, &FunctionMap::default()).unwrap();
  assert_eq!(first.0, second.0, "declaration span is TDZ metadata");
  assert!(
    std::ptr::eq(first.1.unwrap(), second.1.unwrap()),
    "each reference must borrow one retained initializer, not clone its subtree"
  );
}
#[test]
fn retained_initializer_identity_rejects_temporary_and_rewritten_roots() {
  let (mut state, id) = declared_value();
  let first = get_var_decl_parts_by_ident(&id, &mut state, &FunctionMap::default()).unwrap();
  let owner = first.1.unwrap();
  assert!(state.retained_initializer_site(owner).is_some());
  let temporary = owner.clone_keep(state.allocator());
  assert!(state.retained_initializer_site(&temporary).is_none());
  let revision = state.evaluation_input_revision();
  let replacement = replacement(&state);
  state.set_declaration_init(0, replacement);
  assert_ne!(state.evaluation_input_revision(), revision);
  assert!(state.retained_initializer_site(owner).is_none());
  let second = get_var_decl_parts_by_ident(&id, &mut state, &FunctionMap::default()).unwrap();
  assert!(state.retained_initializer_site(second.1.unwrap()).is_some());
}

#[test]
fn initializer_snapshot_changes_after_the_declaration_writer() {
  let (mut state, id) = declared_value();
  let first = get_var_decl_parts_by_ident(&id, &mut state, &FunctionMap::default()).unwrap();
  let replacement = replacement(&state);
  state.set_declaration_init(0, replacement);
  let second = get_var_decl_parts_by_ident(&id, &mut state, &FunctionMap::default()).unwrap();
  assert_eq!(
    first.0, second.0,
    "rewriting the value must not rewrite its declaration span"
  );
  assert!(!std::ptr::eq(first.1.unwrap(), second.1.unwrap()));
  assert!(
    matches!(
      first.1.unwrap(),
      stylex_oxc_ast::ast::Expression::ObjectExpression(_)
    ),
    "an outstanding immutable owner survives the rewrite"
  );
  assert!(matches!(
    second.1.unwrap(),
    stylex_oxc_ast::ast::Expression::Identifier(_)
  ));
}
