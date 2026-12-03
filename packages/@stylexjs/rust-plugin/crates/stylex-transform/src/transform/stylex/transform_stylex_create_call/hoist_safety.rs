//! A module hoist may move a declaration, never its lexical environment.
use rustc_hash::FxHashSet;
use stylex_oxc_ast::{
  Id, IdentLike,
  ast::{
    AssignmentTarget, AssignmentTargetPropertyIdentifier, BindingIdentifier, Expression as Expr,
    IdentifierReference, ImportMeta, NewTarget, PrivateIdentifier, Super, TSTypeName, TSTypeQuery,
    TSTypeReference, ThisExpression,
  },
  visit::{Visit, walk},
};
use stylex_state::state_manager::StateManager;

pub(super) fn can_hoist_to_module<'a>(expression: &Expr<'a>, state: &StateManager<'a>) -> bool {
  let mut owned = OwnedBindings::default();
  owned.visit_expression(expression);
  let mut proof = HoistProof {
    state,
    owned: owned.0,
    safe: true,
  };
  proof.visit_expression(expression);
  proof.safe
}

/// The bindings the expression itself declares. SWC's walk met function, class, type
/// parameter, alias and interface names (plain `Ident`s there) and binding patterns, which oxc
/// all holds as binding identifiers; SWC also held a name an assignment writes as a binding.
#[derive(Default)]
struct OwnedBindings<'a>(FxHashSet<Id<'a>>);
impl<'a> Visit<'a> for OwnedBindings<'a> {
  fn visit_binding_identifier(&mut self, binding: &BindingIdentifier<'a>) {
    self.0.insert(binding.to_id());
  }
  fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
    if let AssignmentTarget::AssignmentTargetIdentifier(ident) = target {
      self.0.insert(ident.to_id());
    }
    walk::walk_assignment_target(self, target);
  }
  fn visit_assignment_target_property_identifier(
    &mut self,
    property: &AssignmentTargetPropertyIdentifier<'a>,
  ) {
    self.0.insert(property.binding.to_id());
    walk::walk_assignment_target_property_identifier(self, property);
  }
}

struct HoistProof<'s, 'a> {
  state: &'s StateManager<'a>,
  owned: FxHashSet<Id<'a>>,
  safe: bool,
}
impl<'a> HoistProof<'_, 'a> {
  fn type_name(&mut self, name: &TSTypeName<'a>) {
    match name {
      TSTypeName::IdentifierReference(ident) => {
        let id = ident.to_id();
        if !self.owned.contains(&id) && !self.state.is_module_root_binding(&id) {
          self.safe = false;
        }
      },
      TSTypeName::QualifiedName(name) => self.type_name(&name.left),
      TSTypeName::ThisExpression(_) => {},
    }
  }

  /// SWC's `visit_ident`.
  fn ident(&mut self, id: Id<'a>) {
    if self.owned.contains(&id) || self.state.is_module_root_binding(&id) {
      return;
    }
    if id.0 == "arguments" || self.state.declared_bindings.contains(&id) {
      self.safe = false;
    }
  }
}
impl<'a> Visit<'a> for HoistProof<'_, 'a> {
  fn visit_expression(&mut self, expression: &Expr<'a>) {
    if self.safe {
      walk::walk_expression(self, expression);
    }
  }
  fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
    self.ident(ident.to_id());
  }
  fn visit_binding_identifier(&mut self, ident: &BindingIdentifier<'a>) {
    self.ident(ident.to_id());
  }
  fn visit_ts_type_reference(&mut self, reference: &TSTypeReference<'a>) {
    self.type_name(&reference.type_name);
    if let Some(arguments) = &reference.type_arguments {
      self.visit_ts_type_parameter_instantiation(arguments);
    }
  }
  fn visit_ts_type_query(&mut self, query: &TSTypeQuery<'a>) {
    // `typeof` type queries can name runtime bindings from the enclosing scope.
    walk::walk_ts_type_query(self, query);
  }
  fn visit_this_expression(&mut self, _: &ThisExpression) {
    self.safe = false;
  }
  fn visit_super(&mut self, _: &Super) {
    self.safe = false;
  }
  fn visit_private_identifier(&mut self, _: &PrivateIdentifier<'a>) {
    self.safe = false;
  }
  /// SWC's `MetaPropExpr`: `import.meta` and `new.target`.
  fn visit_import_meta(&mut self, _: &ImportMeta) {
    self.safe = false;
  }
  fn visit_new_target(&mut self, _: &NewTarget) {
    self.safe = false;
  }
}
