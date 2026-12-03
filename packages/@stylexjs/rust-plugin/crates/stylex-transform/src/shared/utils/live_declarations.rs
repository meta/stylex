//! Which top-level declarations a module still needs: the reference graph, its live set, and
//! the style variables surviving member expressions read. The finalize phase sweeps the rest.

use rustc_hash::FxHashSet;
use stylex_ast::ast::factories::{create_jsx_attr_or_spread, create_jsx_spread_attr};
use stylex_enums::style_vars_to_keep::{NonNullProp, NonNullProps};
use stylex_oxc_ast::{
  IdentLike,
  allocator::Vec as ArenaVec,
  ast::{
    BindingIdentifier, BindingPattern, CallExpression as CallExpr, Declaration, Expression as Expr,
    IdentifierReference, JSXAttributeItem, JSXOpeningElement, MemberExpression as MemberExpr,
    Program, Statement, VariableDeclarator as VarDeclarator,
  },
  clone_keep,
  span::{GetSpan, Span},
  visit::{Visit, VisitMut, walk_mut},
};
use stylex_structures::style_vars_to_keep::StyleVarsToKeep;

use stylex_ast::ast::{
  keys::namespace_name_from_member_prop,
  views::{MemberProp, member_prop},
};

use crate::shared::utils::validators::{is_attrs_call, is_props_call};
use crate::transform::sites::Sites;
use stylex_state::state_manager::{DeclId, StateManager};

/// Collects variable references (by binding identity) in a top-level item, ignoring property
/// keys. SWC's walk met every `Ident`: references and bindings alike (oxc holds property and
/// member names as identifier names, which it never collected).
#[derive(Default)]
struct CollectIdentsVisitor<'a> {
  idents: FxHashSet<DeclId<'a>>,
}

impl<'a> Visit<'a> for CollectIdentsVisitor<'a> {
  fn visit_identifier_reference(&mut self, ident: &IdentifierReference<'a>) {
    self.idents.insert(ident.to_id());
  }

  fn visit_binding_identifier(&mut self, ident: &BindingIdentifier<'a>) {
    self.idents.insert(ident.to_id());
  }
}

/// Builds the top-level reference graph. Simple binding-identifier declarators get edges; every
/// other item's references become roots.
pub(crate) fn build_decl_use_graph<'a>(module: &Program<'a>, state: &mut StateManager<'a>) {
  for item in &module.body {
    match item {
      // SWC's `Decl::Var`; a `using` declaration was its own node and fell to the last arm.
      Statement::VariableDeclaration(var_decl) if !var_decl.kind.is_using() => {
        for decl in &var_decl.declarations {
          collect_decl_uses(state, decl);
        }
      },
      Statement::ExportDeclaration(export_decl) => match &export_decl.declaration {
        Declaration::VariableDeclaration(var_decl) if !var_decl.kind.is_using() => {
          for decl in &var_decl.declarations {
            collect_decl_uses(state, decl);
          }
        },
        other_decl => {
          let mut visitor = CollectIdentsVisitor::default();
          visitor.visit_declaration(other_decl);
          state.roots.extend(visitor.idents);
        },
      },
      _ => {
        let mut visitor = CollectIdentsVisitor::default();
        visitor.visit_statement(item);
        state.roots.extend(visitor.idents);
      },
    }
  }
}

/// The transitive closure of `state.roots` over `state.decl_uses`.
/// The sweep also keeps declarators absent from the graph.
pub(crate) fn compute_live_set<'a>(state: &StateManager<'a>) -> FxHashSet<DeclId<'a>> {
  let mut live: FxHashSet<DeclId<'a>> = FxHashSet::default();
  let mut worklist: Vec<DeclId<'a>> = state.roots.iter().copied().collect();

  while let Some(node) = worklist.pop() {
    if !live.insert(node) {
      continue;
    }
    if let Some(targets) = state.decl_uses.get(&node) {
      for target in targets {
        worklist.push(*target);
      }
    }
  }

  live
}

fn collect_decl_uses<'a>(state: &mut StateManager<'a>, decl: &VarDeclarator<'a>) {
  let mut visitor = CollectIdentsVisitor::default();
  if let Some(init) = &decl.init {
    visitor.visit_expression(init);
  }

  if let BindingPattern::BindingIdentifier(bind_ident) = &decl.id {
    let decl_id: DeclId<'a> = bind_ident.to_id();
    // Non-StyleX declarations survive, so their initializer stays an observation point.
    if !state.is_style_var_ident(&**bind_ident) {
      state.roots.insert(decl_id);
    }
    state
      .decl_uses
      .entry(decl_id)
      .or_default()
      .extend(visitor.idents);
  } else {
    // Untracked (e.g. destructuring) declarators are kept, so their references are roots.
    state.roots.extend(visitor.idents);
  }
}

/// Fills `state.style_vars_to_keep` from surviving style member accesses and applies recorded
/// JSX-spread replacements.
struct MarkStyleVarsVisitor<'s, 'a> {
  state: &'s mut StateManager<'a>,
  /// Where the walk has work, if it may skip the rest (`transform::sites`).
  sites: Option<Sites>,
  /// Opening elements whose attributes a spread replacement rewrote.
  rewritten_openings: Vec<Span>,
}

impl<'a> VisitMut<'a> for MarkStyleVarsVisitor<'_, 'a> {
  fn visit_statement(&mut self, statement: &mut Statement<'a>) {
    if self
      .sites
      .as_ref()
      .is_some_and(|sites| sites.skips_statement(statement, statement.span()))
    {
      return;
    }
    walk_mut::walk_statement(self, statement);
  }

  fn visit_expression(&mut self, expr: &mut Expr<'a>) {
    if self
      .sites
      .as_ref()
      .is_some_and(|sites| sites.skips(expr.span()))
    {
      return;
    }
    walk_mut::walk_expression(self, expr);
  }

  fn visit_call_expression(&mut self, call: &mut CallExpr<'a>) {
    if is_stylex_consumer_call(call, self.state) {
      return;
    }

    walk_mut::walk_call_expression(self, call);
  }

  /// SWC's `visit_mut_member_expr`, which `super.x` (SWC's `SuperPropExpr`) did not reach.
  fn visit_member_expression(&mut self, member_expression: &mut MemberExpr<'a>) {
    if let Expr::Identifier(ident) = member_expression.object()
      && self.state.is_style_var_ident(&**ident)
      && let Some(namespace_name) = member_namespace_name(member_prop(member_expression))
    {
      let decl_id = ident.to_id();
      self.state.roots.insert(decl_id);
      self.state.style_vars_to_keep.insert(StyleVarsToKeep(
        decl_id,
        namespace_name,
        NonNullProps::True,
      ));
    }

    walk_mut::walk_member_expression(self, member_expression);
  }

  fn visit_jsx_opening_element(&mut self, opening: &mut JSXOpeningElement<'a>) {
    let rewritten = opening.attributes.iter().any(|attr| match attr {
      JSXAttributeItem::SpreadAttribute(spread) => self
        .state
        .jsx_spread_replacement(&spread.argument)
        .is_some_and(|updated_exprs| !updated_exprs.is_empty()),
      JSXAttributeItem::Attribute(_) => false,
    });
    if rewritten {
      self.rewritten_openings.push(opening.span);
      walk_mut::walk_jsx_opening_element(self, opening);
    } else {
      // No spread is replaced: the attributes stay as written (each is walked, the list is not
      // rebuilt).
      self.visit_jsx_element_name(&mut opening.name);
      for attribute in opening.attributes.iter_mut() {
        self.visit_jsx_attribute_item(attribute);
      }
      if let Some(type_arguments) = &mut opening.type_arguments {
        self.visit_ts_type_parameter_instantiation(type_arguments);
      }
    }
  }

  fn visit_jsx_attribute_items(&mut self, jsx_attrs: &mut ArenaVec<'a, JSXAttributeItem<'a>>) {
    let allocator = self.state.allocator();
    let b = &stylex_oxc_ast::AstBuilder::new(allocator);
    let mut result: ArenaVec<'a, JSXAttributeItem<'a>> = ArenaVec::new_in(&allocator);
    for jsx_attr in jsx_attrs.iter() {
      match jsx_attr {
        JSXAttributeItem::SpreadAttribute(spread) => {
          match self.state.jsx_spread_replacement(&spread.argument) {
            Some(updated_exprs) if !updated_exprs.is_empty() => result.extend(
              updated_exprs
                .iter()
                .map(|attr| clone_keep(*attr, allocator)),
            ),
            Some(_) => result.push(clone_keep(jsx_attr, allocator)),
            // SWC rebuilt the spread, giving it a fresh (dummy) span.
            None => result.push(create_jsx_spread_attr(
              b,
              clone_keep(&spread.argument, allocator),
            )),
          }
        },
        JSXAttributeItem::Attribute(attr) => {
          result.push(create_jsx_attr_or_spread(b, clone_keep(&**attr, allocator)))
        },
      }
    }

    walk_mut::walk_jsx_attribute_items(self, &mut result);
    *jsx_attrs = result;
  }
}

fn is_stylex_consumer_call<'a>(call: &CallExpr<'a>, state: &StateManager<'a>) -> bool {
  is_props_call(call, state)
    || is_attrs_call(call, state)
    || matches!(&call.callee, Expr::Identifier(ident) if state.matches_namespace(&**ident))
}

fn member_namespace_name(member_prop: MemberProp<'_, '_>) -> Option<NonNullProp> {
  if let Some(namespace_name) = namespace_name_from_member_prop(member_prop) {
    Some(NonNullProp::Atom(namespace_name))
  } else if member_prop.is_computed() {
    Some(NonNullProp::True)
  } else {
    None
  }
}

/// The mark step of the finalize phase; the sweep that deletes unused declarations runs after.
/// Returns the opening elements whose attributes it rewrote.
pub(crate) fn mark_style_vars_to_keep<'a>(
  module: &mut Program<'a>,
  state: &mut StateManager<'a>,
  sites: Option<Sites>,
) -> Vec<Span> {
  let mut visitor = MarkStyleVarsVisitor {
    state,
    sites,
    rewritten_openings: Vec::new(),
  };
  visitor.visit_program(module);
  visitor.rewritten_openings
}
