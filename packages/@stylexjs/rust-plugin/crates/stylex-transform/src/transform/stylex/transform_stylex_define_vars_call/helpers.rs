use rustc_hash::{FxHashMap, FxHashSet};
use stylex_ast::ast::convertors::normalize_expr;
use stylex_ast::ast::views::{MemberProp, member_prop};
use stylex_constants::constants::{
  api_names::STYLEX_DEFINE_VARS,
  messages::{
    cyclic_define_vars_reference, invalid_define_vars_function_value, missing_default_value,
    non_static_value, unknown_define_vars_reference,
  },
};
use stylex_macros::stylex_panic;
use stylex_oxc_ast::allocator::GetAllocator;
use stylex_oxc_ast::{
  AstBuilder, Atom, DUMMY_SP,
  allocator::{Box as ArenaBox, Vec as ArenaVec},
  ast::{
    ArrowFunctionExpression as ArrowExpr, CallExpression as CallExpr, Expression as Expr,
    MemberExpression as MemberExpr, ObjectExpression as ObjectLit, ObjectProperty,
    ObjectPropertyKind as PropOrSpread, PropertyKind,
  },
  clone_keep,
  span::Span,
  visit::{Visit, walk},
};

use stylex_ast::ast::keys::named_key_value;

use crate::shared::utils::{
  ast::helpers::expr_contains_arrow, core::define_vars_utils::any_level_needs_a_default,
};
use stylex_ast::ast::values::Numbering;
use stylex_diagnostics::code_frame::build_code_frame_error;
use stylex_evaluator::{evaluate::evaluate, evaluate_result::refusal_site};
use stylex_state::{
  evaluate_result_value::EvaluateResultValue, functions::FunctionMap, state_manager::StateManager,
};

/// One variable of a `defineVars` group.
pub(super) struct NamedVariable<'b, 'a> {
  /// The name the variable is declared under.
  name: Atom,
  /// The property as folded, so a group written back keeps its key's original spelling.
  key: &'b ObjectProperty<'a>,
  /// The declared value, or a zero-argument function returning one.
  value: &'b Expr<'a>,
}

/// The variables a `defineVars` call declares, in source order, read once from the fold.
pub(super) struct VariableGroup<'b, 'a> {
  /// Span of the source object, kept for groups written back.
  span: Span,
  variables: Vec<NamedVariable<'b, 'a>>,
}

impl<'b, 'a> VariableGroup<'b, 'a> {
  /// The variables the folded argument declares; validates arrow values and refuses unnamed
  /// keys (unreachable: the evaluator always folds named keys).
  pub(super) fn read(_b: &AstBuilder<'a>, object: &'b ObjectLit<'a>) -> Self {
    let variables: Vec<NamedVariable<'b, 'a>> = object
      .properties
      .iter()
      .map(|prop| {
        let (name, key_value) = named_key_value(prop);

        NamedVariable {
          name,
          key: key_value,
          value: &key_value.value,
        }
      })
      .collect();

    let group = Self {
      span: object.span,
      variables,
    };

    // Check every function value before walking any body, so the reported fault doesn't depend
    // on source order.
    for (_, arrow) in group.function_values() {
      if !arrow.params.items.is_empty() || arrow.params.rest.is_some() {
        stylex_panic!("{}", invalid_define_vars_function_value());
      }
    }

    group
  }

  /// The variables whose value is a function, with their names.
  fn function_values(&self) -> impl Iterator<Item = (&Atom, &'b ArrowExpr<'a>)> + '_ {
    self
      .variables
      .iter()
      .filter_map(|variable| match variable.value {
        Expr::ArrowFunctionExpression(arrow) => Some((&variable.name, &**arrow)),
        _ => None,
      })
  }
}

/// Map of each name to the same-group names its function body reads.
/// Refuses undeclared names with `unknown_define_vars_reference`.
pub(super) fn collect_dependencies(
  group: &VariableGroup<'_, '_>,
  export_name: &str,
) -> FxHashMap<Atom, FxHashSet<Atom>> {
  let mut function_values = group.function_values().peekable();

  // Only function bodies can read other variables.
  if function_values.peek().is_none() {
    return FxHashMap::default();
  }

  // Presized: groups can hold hundreds of variables.
  let mut declared: FxHashSet<&Atom> =
    FxHashSet::with_capacity_and_hasher(group.variables.len(), Default::default());

  declared.extend(group.variables.iter().map(|variable| &variable.name));

  let mut dep_map: FxHashMap<Atom, FxHashSet<Atom>> = FxHashMap::default();

  for (name, arrow) in function_values {
    let mut collector = DependencyVisitor {
      export_name,
      deps: FxHashSet::default(),
    };
    collector.visit_expression(arrow_body_expr(arrow));

    if collector.deps.is_empty() {
      continue;
    }

    for dep in collector.deps.iter() {
      if !declared.contains(dep) {
        stylex_panic!("{}", unknown_define_vars_reference(name, dep));
      }
    }

    dep_map.insert(name.clone(), collector.deps);
  }

  dep_map
}

/// The expression body of an arrow value; block bodies are refused earlier by the evaluator.
/// Excluded from coverage: only picks between precomputed answers (`guidelines/stack/RUST.md`).
#[cfg_attr(coverage_nightly, coverage(off))]
fn arrow_body_expr<'b, 'a>(arrow: &'b ArrowExpr<'a>) -> &'b Expr<'a> {
  match arrow.get_expression() {
    Some(body) => body,
    None => stylex_panic!("{}", invalid_define_vars_function_value()),
  }
}

/// Records every `exportName.key` / `exportName["key"]` access in an expression subtree.
struct DependencyVisitor<'a> {
  export_name: &'a str,
  deps: FxHashSet<Atom>,
}

impl<'a> Visit<'a> for DependencyVisitor<'_> {
  /// SWC's `visit_member_expr`, which `super.x` (SWC's `SuperPropExpr`) did not reach.
  fn visit_member_expression(&mut self, member: &MemberExpr<'a>) {
    if let Expr::Identifier(obj_ident) = normalize_expr(member.object())
      && obj_ident.name.as_str() == self.export_name
    {
      match member_prop(member) {
        MemberProp::Ident(prop_ident) => {
          self.deps.insert(Atom::from(prop_ident.name.as_str()));
        },
        MemberProp::Computed(computed) => {
          if let Expr::StringLiteral(s) = normalize_expr(computed)
            && let Some(s) = s.value.as_str()
          {
            self.deps.insert(Atom::from(s));
          }
        },
        MemberProp::PrivateName(_) => {},
      }
    }
    walk::walk_member_expression(self, member);
  }
}

/// Refuses a group whose dependency map holds a cycle; names are walked in sorted order so
/// the reported cycle is deterministic.
pub(super) fn assert_no_define_vars_cycles(dependency_map: &FxHashMap<Atom, FxHashSet<Atom>>) {
  let mut visited: FxHashSet<Atom> = FxHashSet::default();

  let mut keys: Vec<&Atom> = dependency_map.keys().collect();
  keys.sort_unstable_by(|a, b| a.as_ref().cmp(b.as_ref()));

  let mut in_stack: FxHashMap<Atom, usize> = FxHashMap::default();
  let mut stack: Vec<Atom> = Vec::new();

  for key in keys {
    if visited.contains(key) {
      continue;
    }

    if let Some(cycle) = find_cycle(key, dependency_map, &mut visited, &mut in_stack, &mut stack) {
      stylex_panic!("{}", cyclic_define_vars_reference(&cycle));
    }
  }
}

/// The cycle reachable from `node`, as the path it closes. `in_stack` maps names to `stack`
/// positions.
fn find_cycle(
  node: &Atom,
  dependency_map: &FxHashMap<Atom, FxHashSet<Atom>>,
  visited: &mut FxHashSet<Atom>,
  in_stack: &mut FxHashMap<Atom, usize>,
  stack: &mut Vec<Atom>,
) -> Option<String> {
  visited.insert(node.clone());
  in_stack.insert(node.clone(), stack.len());
  stack.push(node.clone());

  if let Some(deps) = dependency_map.get(node) {
    let mut sorted_deps: Vec<&Atom> = deps.iter().collect();
    sorted_deps.sort_unstable_by(|a, b| a.as_ref().cmp(b.as_ref()));

    for dep in sorted_deps {
      if let Some(&cycle_start) = in_stack.get(dep) {
        let mut path: Vec<&str> = stack[cycle_start..].iter().map(Atom::as_ref).collect();
        path.push(dep.as_ref());

        return Some(path.join(" -> "));
      }

      if !visited.contains(dep)
        && let Some(cycle) = find_cycle(dep, dependency_map, visited, in_stack, stack)
      {
        return Some(cycle);
      }
    }
  }

  in_stack.remove(node);
  stack.pop();

  None
}

/// The group with zero-argument function values replaced by their folded bodies, or `None`
/// if it holds no function. Nested functions are refused (`allowCSSType = false` upstream).
pub(super) fn normalize_define_vars_functions<'a>(
  group: &VariableGroup<'_, 'a>,
  state: &mut StateManager<'a>,
  function_map: &FunctionMap<'a>,
  call: &CallExpr<'a>,
  first_arg: &Expr<'a>,
) -> Option<EvaluateResultValue<'a>> {
  let b = &AstBuilder::new(state.allocator());
  // Copy nothing until a rewrite is needed.
  if !group
    .variables
    .iter()
    .any(|variable| expr_contains_arrow(variable.value))
  {
    return None;
  }

  let props: ArenaVec<'a, PropOrSpread<'a>> = ArenaVec::from_iter_in(
    group.variables.iter().map(|variable| {
      let value = match variable.value {
        Expr::ArrowFunctionExpression(arrow) => {
          fold_function_value(arrow, state, function_map, call, first_arg)
        },
        other => {
          // Matches upstream: an object without `default` is refused before its values are checked.
          if any_level_needs_a_default(&Numbering::default().node(other)) {
            stylex_panic!("{}", missing_default_value(&variable.name));
          }

          // Reject nested arrows that appear inside non-arrow top-level values.
          assert_no_nested_arrows(other);
          clone_keep(other, b.allocator())
        },
      };

      // SWC rebuilt a key-value pair from the authored key.
      PropOrSpread::ObjectProperty(ArenaBox::new_in(
        ObjectProperty::new(
          DUMMY_SP,
          PropertyKind::Init,
          clone_keep(&variable.key.key, b.allocator()),
          value,
          false,
          false,
          variable.key.computed,
          b,
        ),
        b,
      ))
    }),
    b,
  );

  Some(EvaluateResultValue::Expr(b.allocator().alloc(
    Expr::ObjectExpression(ArenaBox::new_in(ObjectLit::new(group.span, props, b), b)),
  )))
}

/// The value a zero-argument function value answers.
fn fold_function_value<'a>(
  arrow: &ArrowExpr<'a>,
  state: &mut StateManager<'a>,
  function_map: &FunctionMap<'a>,
  call: &CallExpr<'a>,
  first_arg: &Expr<'a>,
) -> Expr<'a> {
  let result = evaluate(arrow_body_expr(arrow), state, function_map);

  // A refused fold and a non-expression result report the same error.
  let Some(EvaluateResultValue::Expr(expr)) = result.value.filter(|_| result.confident) else {
    let deopt = refusal_site(result.deopt, first_arg);
    let call_expr = Expr::CallExpression(ArenaBox::new_in(
      clone_keep(call, state.allocator()),
      &state.allocator(),
    ));

    stylex_panic!(
      "{}",
      build_code_frame_error(
        &call_expr,
        deopt,
        &non_static_value(STYLEX_DEFINE_VARS),
        state,
      )
    )
  };

  // Reject nested arrows in the evaluated body too.
  assert_no_nested_arrows(expr);

  clone_keep(expr, state.allocator())
}

/// Panics with `invalid_define_vars_function_value` if any arrow appears inside `expr`.
fn assert_no_nested_arrows(expr: &Expr<'_>) {
  if expr_contains_arrow(expr) {
    stylex_panic!("{}", invalid_define_vars_function_value());
  }
}

#[cfg(test)]
#[path = "tests/dependency_visitor_test.rs"]
mod tests;
