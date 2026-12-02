use std::rc::Rc;

use stylex_oxc_ast::{
  Atom, IdentLike,
  allocator::Vec as ArenaVec,
  ast::{Expression as Expr, MemberExpression as MemberExpr, ObjectPropertyKind as PropOrSpread},
  clone_keep,
  visit::Visit,
};

use stylex_enums::style_vars_to_keep::{NonNullProp, NonNullProps};
use stylex_structures::style_vars_to_keep::StyleVarsToKeep;

use stylex_ast::ast::{
  keys::{named_key_value, namespace_name_from_member_prop},
  views::member_prop,
};

use stylex_evaluator::evaluate::evaluate_with_functions;
use stylex_state::{
  functions::FunctionMap,
  state_manager::{DeclId, StateManager},
};

pub(crate) fn member_expression<'a>(
  member: &MemberExpr<'a>,
  index: &mut i32,
  bail_out_index: &mut Option<i32>,
  non_null_props: &mut NonNullProps,
  state: &mut StateManager<'a>,
  fns: &Rc<FunctionMap<'a>>,
) {
  let object = member.object();
  let property = member_prop(member);

  let mut obj_id: Option<DeclId<'a>> = None;
  let mut prop_name: Option<Atom> = None;

  if let Expr::Identifier(ident) = object
    && state.is_style_var_ident(&**ident)
  {
    obj_id = Some(ident.to_id());
    prop_name = namespace_name_from_member_prop(property);
  }

  let style_non_null_props: NonNullProps;

  if let Some(bail_out_index) = bail_out_index
    && index > bail_out_index
  {
    *non_null_props = NonNullProps::True;
  }

  if let NonNullProps::True = non_null_props {
    style_non_null_props = NonNullProps::True;
  } else {
    let member_expr = Expr::from(clone_keep(member, state.allocator()));
    let evaluate_result = evaluate_with_functions(&member_expr, state, Rc::clone(fns));

    let style_value = evaluate_result.value;
    let confident = evaluate_result.confident;

    if !confident {
      *non_null_props = NonNullProps::True;
      style_non_null_props = NonNullProps::True;
    } else {
      // Unknown or non-data results conservatively keep cancellation keys.
      let materialized = match style_value
        .as_ref()
        .map(|value| stylex_evaluator::evaluate::materialize_result(value, state))
      {
        Some(Ok(Some(expression))) => Some(expression),
        Some(Err(error)) => stylex_macros::stylex_panic!("{}", error.message),
        _ => None,
      };
      if !matches!(materialized, Some(Expr::ObjectExpression(_))) {
        *non_null_props = NonNullProps::True;
        style_non_null_props = NonNullProps::True;
      } else {
        style_non_null_props = non_null_props.clone();
        if let NonNullProps::Vec(vec) = non_null_props
          && let Some(Expr::ObjectExpression(object)) = materialized
        {
          vec.extend(declared_namespaces(&object.properties));
        }
      }
    }
  }

  if let Some(obj_id) = obj_id {
    let style_var_to_keep = StyleVarsToKeep(
      obj_id,
      match prop_name {
        Some(prop_name) => NonNullProp::Atom(prop_name),
        None => NonNullProp::True,
      },
      style_non_null_props,
    );

    state.style_vars_to_keep.insert(style_var_to_keep);
  }
}

/// The namespaces an evaluated style object still declares (`null` values give none).
/// Reads quoted keys too; an unnamed property panics rather than dropping a live namespace.
fn declared_namespaces<'b>(
  props: &'b ArenaVec<'_, PropOrSpread<'_>>,
) -> impl Iterator<Item = Atom> + 'b {
  props.iter().filter_map(|prop| {
    let (name, key_value) = named_key_value(prop);

    match &key_value.value {
      Expr::NullLiteral(_) => None,
      _ => Some(name),
    }
  })
}

/// Records which style variables and namespaces a `stylex.props`-family argument still needs.
pub(crate) struct MemberTransform<'s, 'a> {
  pub(crate) index: i32,
  pub(crate) bail_out_index: Option<i32>,
  pub(crate) non_null_props: NonNullProps,
  pub(crate) state: &'s mut StateManager<'a>,
  pub(crate) functions: &'s Rc<FunctionMap<'a>>,
}

impl<'a> Visit<'a> for MemberTransform<'_, 'a> {
  // SWC's `noop_visit_type!()`.
  fn visit_ts_type(&mut self, _: &stylex_oxc_ast::ast::TSType<'a>) {}
  fn visit_ts_type_annotation(&mut self, _: &stylex_oxc_ast::ast::TSTypeAnnotation<'a>) {}
  fn visit_ts_type_parameter_declaration(
    &mut self,
    _: &stylex_oxc_ast::ast::TSTypeParameterDeclaration<'a>,
  ) {
  }
  fn visit_ts_type_parameter_instantiation(
    &mut self,
    _: &stylex_oxc_ast::ast::TSTypeParameterInstantiation<'a>,
  ) {
  }

  // Don't walk children: a nested member expression would count twice. `super.x` was SWC's
  // `SuperPropExpr`, which this hook did not see.
  fn visit_member_expression(&mut self, member: &MemberExpr<'a>) {
    if matches!(member.object(), Expr::Super(_)) {
      stylex_oxc_ast::visit::walk::walk_member_expression(self, member);
      return;
    }
    member_expression(
      member,
      &mut self.index,
      &mut self.bail_out_index,
      &mut self.non_null_props,
      &mut *self.state,
      self.functions,
    );
  }
}
