use stylex_oxc_ast::{
  AstBuilder, IdentLike,
  allocator::Vec as ArenaVec,
  ast::{
    Argument, CallExpression as CallExpr, Expression as Expr, JSXAttributeItem, JSXAttributeName,
    JSXAttributeValue, JSXElementName, JSXOpeningElement, ObjectPropertyKind,
  },
  clone_keep,
  ctxt::is_dummy,
  reference_of_id,
  span::{GetSpan, Span},
  visit::walk_mut,
};

use crate::{StyleXTransform, ast_ext::BuilderExt};
use stylex_ast::ast::convertors::{normalize_expr, normalize_expr_mut};
use stylex_ast::ast::factories::{
  create_arrow_expression, create_expr_or_spread, create_ident, create_ident_call_expr,
  create_import_namespace_decl, create_jsx_spread_attr, create_member_call_expr,
  create_spread_prop, create_static_member_expr,
};
use stylex_ast::ast::{
  keys::try_namespace_name_from_prop_key,
  views::{MemberProp, Prop, member_prop, prop_of},
};
use stylex_constants::constants::{api_names::STYLEX_PROPS, common::RUNTIME_JSX_CALL_NAMES};
use stylex_enums::{core::TransformationCycle, counter_mode::CounterMode};
use stylex_state::state_manager::InsertionSlot;
use stylex_structures::{named_import_source::ImportSources, uid_generator::UidGenerator};

/// Whether a JSX element name names a host element: SWC's `JSXElementName::Ident` starting
/// with a lowercase letter. oxc splits identifier names by case (`JSXIdentifier` for `div`,
/// a reference for `Foo`), so both forms are read.
fn host_element_name(name: &JSXElementName<'_>) -> bool {
  let name = match name {
    JSXElementName::Identifier(ident) => ident.name.as_str(),
    JSXElementName::IdentifierReference(ident) => ident.name.as_str(),
    _ => return false,
  };
  name
    .chars()
    .next()
    .map(|c| c.is_lowercase())
    .unwrap_or(false)
}

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_jsx_opening_element_impl(
    &mut self,
    jsx_opening_element: &mut JSXOpeningElement<'a>,
  ) {
    if self.state.cycle != TransformationCycle::Discover {
      walk_mut::walk_jsx_opening_element(self, jsx_opening_element);
      return;
    }

    // Used to detect local bindings shadowing the imported `stylex` name at this site.
    let element_span = jsx_opening_element.span;

    let sx_prop_name = match self.state.options.sx_prop_name.clone() {
      Some(name) => name,
      None => {
        walk_mut::walk_jsx_opening_element(self, jsx_opening_element);
        return;
      },
    };

    // Only transform lowercase (host) element names, not components.
    if !host_element_name(&jsx_opening_element.name) {
      walk_mut::walk_jsx_opening_element(self, jsx_opening_element);
      return;
    }

    // The first attribute naming the prop; borrowed to avoid copying its subtree.
    let sx_attr = jsx_opening_element
      .attributes
      .iter()
      .enumerate()
      .find_map(|(idx, attr)| match attr {
        JSXAttributeItem::Attribute(jsx_attr) => match &jsx_attr.name {
          JSXAttributeName::Identifier(name) if name.name.as_str() == sx_prop_name.as_str() => {
            Some((idx, jsx_attr.value.as_ref()))
          },
          _ => None,
        },
        JSXAttributeItem::SpreadAttribute(_) => None,
      });

    // Only an expression container is compiled; text, valueless or unreadable values are left
    // as written. Only the first matching attribute is read.
    if let Some((idx, Some(JSXAttributeValue::ExpressionContainer(container)))) = sx_attr
      && let Some(value_expr) = container.expression.as_expression()
    {
      let b = &self.ast();
      let value_expr = clone_keep(value_expr, self.state.allocator());
      let args = sx_value_to_props_args(value_expr);
      let stylex_local_name = self.get_stylex_runtime_binding(element_span);
      let call = Expr::CallExpression(b.alloc(build_stylex_props_call(b, stylex_local_name, args)));

      jsx_opening_element.attributes[idx] = create_jsx_spread_attr(b, call);
      self.emit_log.modified_jsx_openings.push(element_span);
    }

    walk_mut::walk_jsx_opening_element(self, jsx_opening_element);
  }

  /// Rewrites the `sx` prop of a compiled JSX/VDOM call (React `_jsx`/`_jsxs`,
  /// `React.createElement`, Vue `_createElementBlock`/`_createElementVNode`) to
  /// `...stylex.props(expr)` in place, during `Discover`. Returns whether it matched.
  pub(crate) fn transform_sx_in_compiled_jsx(&mut self, expr: &mut Expr<'a>) -> bool {
    let Some(sx_prop_name) = self.state.options.sx_prop_name.clone() else {
      return false;
    };

    let Expr::CallExpression(call) = expr else {
      return false;
    };

    if !is_jsx_runtime_call(call) {
      return false;
    }

    let span = call.span;

    // The first arg must be a lowercase string literal (a host element), ignoring parens.
    let Some(Expr::StringLiteral(element)) = call
      .arguments
      .first()
      .and_then(|arg| arg.as_expression())
      .map(normalize_expr)
    else {
      return false;
    };

    if !element
      .value
      .as_str()
      .and_then(|name| name.chars().next())
      .is_some_and(char::is_lowercase)
    {
      return false;
    }

    let Some(Expr::ObjectExpression(obj_lit)) = call
      .arguments
      .get(1)
      .and_then(|arg| arg.as_expression())
      .map(normalize_expr)
    else {
      return false;
    };

    let Some((sx_prop_idx, sx_value)) =
      find_sx_prop(&obj_lit.properties, &sx_prop_name, self.state.allocator())
    else {
      return false;
    };

    // Resolve the binding only now: it injects an import a call without `sx` must not get.
    let stylex_local_name = self.get_stylex_runtime_binding(span);

    let b = &self.ast();
    let Expr::CallExpression(call) = expr else {
      unreachable!("checked above");
    };
    let Some(Expr::ObjectExpression(obj_lit)) = call
      .arguments
      .get_mut(1)
      .and_then(|arg| arg.as_expression_mut())
      .map(normalize_expr_mut)
    else {
      unreachable!("checked above");
    };
    obj_lit.properties[sx_prop_idx] = create_spread_prop(
      b,
      Expr::CallExpression(b.alloc(build_stylex_props_call(
        b,
        stylex_local_name,
        sx_value_to_props_args(sx_value),
      ))),
    );

    true
  }

  /// Rewrites Solid's compiled `_$setAttribute(_el$, "sx", v)` to
  /// `_$spread(_el$, _$mergeProps(() => stylex.props(v)), false, true)`, during `Discover`.
  pub(crate) fn transform_sx_in_solid_set_attribute(
    &mut self,
    expr: &Expr<'a>,
  ) -> Option<Expr<'a>> {
    let sx_prop_name = self.state.options.sx_prop_name.as_deref()?;

    let Expr::CallExpression(call) = expr else {
      return None;
    };

    // Check callee is _$setAttribute, ignoring parentheses.
    let is_set_attribute = match normalize_expr(&call.callee) {
      Expr::Identifier(ident) => ident.name.as_str() == "_$setAttribute",
      _ => false,
    };
    if !is_set_attribute {
      return None;
    }

    // Need at least 3 args: (el, "sx", value)
    if call.arguments.len() < 3 {
      return None;
    }

    // Args[1] must be the string matching sx_prop_name, ignoring parentheses.
    let attr_name = match call.arguments[1].as_expression().map(normalize_expr) {
      Some(Expr::StringLiteral(s)) => s.value.as_str().unwrap_or(""),
      _ => return None,
    };
    if attr_name != sx_prop_name {
      return None;
    }

    let allocator = self.state.allocator();
    let el_arg = clone_keep(&call.arguments[0], allocator);
    let value_expr = match call.arguments[2].as_expression() {
      Some(value) => clone_keep(value, allocator),
      // SWC read a spread's argument the same way (`args[2].expr`).
      None => match &call.arguments[2] {
        Argument::SpreadElement(spread) => clone_keep(&spread.argument, allocator),
        _ => return None,
      },
    };

    let stylex_local_name = self.get_stylex_runtime_binding(call.span);
    let b = &self.ast();
    let args = sx_value_to_props_args(value_expr);

    let props_call =
      Expr::CallExpression(b.alloc(build_stylex_props_call(b, stylex_local_name, args)));
    let arrow_fn = create_arrow_expression(b, props_call);

    let merge_props_call = Expr::CallExpression(b.alloc(create_ident_call_expr(
      b,
      "_$mergeProps",
      vec![create_expr_or_spread(arrow_fn)],
    )));

    Some(Expr::CallExpression(b.alloc(create_ident_call_expr(
      b,
      "_$spread",
      vec![
        el_arg,
        create_expr_or_spread(merge_props_call),
        create_expr_or_spread(Expr::new_boolean_literal(
          stylex_oxc_ast::DUMMY_SP,
          false,
          b,
        )),
        create_expr_or_spread(Expr::new_boolean_literal(stylex_oxc_ast::DUMMY_SP, true, b)),
      ],
    ))))
  }

  /// Local name of the value-level `stylex` binding for an `sx` runtime call, injecting
  /// `import * as <name> from '<source>'` when none is usable at `site`.
  fn get_stylex_runtime_binding(
    &mut self,
    site: Span,
  ) -> stylex_oxc_ast::ast::IdentifierReference<'a> {
    let local_rebinding_shadows_site = |name: &str| {
      if is_dummy(site) {
        // DUMMY spans give no position: avoid any name with a local re-binding; over-injecting a
        // uid import is safer than targeting a shadowed binding.
        self.state.local_rebinding_scopes.contains_key(name)
      } else {
        self.state.is_locally_rebound_at(name, site)
      }
    };

    // 1. Reuse a value-level namespace/default import not shadowed at the `sx` site.
    if let Some(binding) = self
      .state
      .namespace_bindings()
      .iter()
      .find(|id| !local_rebinding_shadows_site(id.0.as_str()))
      .copied()
    {
      return reference_of_id(&self.ast(), binding);
    }

    // 2. First existing import (incl. type-only) from a configured source.
    let existing_import_source = self
      .state
      .existing_import_sources
      .iter()
      .find(|source| self.state.is_import_source(source))
      .cloned();

    // 3. importSource = existing ?? third configured source ?? first source.
    let import_source = existing_import_source.clone().unwrap_or_else(|| {
      self
        .state
        .import_source_names()
        .nth(2)
        .or_else(|| self.state.import_source_names().next())
        .map(str::to_string)
        .unwrap_or_else(|| "@stylexjs/stylex".to_string())
    });

    // 4. localName = uid (`_stylex`, `_stylex2`, …) if an import source exists or `stylex` is
    //    already bound, else `stylex`.
    let stylex_local_name = if existing_import_source.is_some() || self.state.has_binding("stylex")
    {
      let uid_generator = UidGenerator::new("stylex", CounterMode::Local);
      let mut candidate = uid_generator.generate();
      while self.state.has_binding(&candidate) {
        candidate = uid_generator.generate();
      }
      candidate
    } else {
      "stylex".to_string()
    };

    // 5. Prepend the import and register it so the pipeline runs and later `sx` sites reuse it.
    let b = &self.ast();
    let import_item = self.state.allocator().alloc(create_import_namespace_decl(
      b,
      &stylex_local_name,
      &import_source,
    ));
    self
      .state
      .queue_insertion(InsertionSlot::PrependImport, import_item);
    self.state.insert_import_path(import_source);
    self
      .state
      .insert_stylex_import(ImportSources::Regular(stylex_local_name.clone()));

    // Reserve the name: `bound_names` doesn't see injected imports, so a later uid could collide.
    self.state.bound_names.insert(stylex_local_name.clone());

    let binding = create_ident(b, &stylex_local_name);
    self.state.insert_stylex_namespace_binding(binding.to_id());
    binding
  }
}

/// Convert an `sx` value into `stylex.props(...)` args: `expr` → `[expr]`.
fn sx_value_to_props_args(value_expr: Expr<'_>) -> Vec<Argument<'_>> {
  vec![create_expr_or_spread(value_expr)]
}

/// Build `<stylex_local_name>.props(args...)`, with the binding from
/// [`StyleXTransform::get_stylex_runtime_binding`].
fn build_stylex_props_call<'a>(
  b: &AstBuilder<'a>,
  stylex_local_name: stylex_oxc_ast::ast::IdentifierReference<'a>,
  args: Vec<Argument<'a>>,
) -> CallExpr<'a> {
  let member = create_static_member_expr(
    b,
    Expr::Identifier(b.alloc(stylex_local_name)),
    STYLEX_PROPS,
  );
  create_member_call_expr(b, member, args)
}

/// First prop named `sx_prop_name` (key-value with a static key, or shorthand) and its value.
/// Getters, setters, methods, spreads and unreadable keys are skipped; first match wins.
fn find_sx_prop<'a>(
  props: &ArenaVec<'a, ObjectPropertyKind<'a>>,
  sx_prop_name: &str,
  allocator: &'a stylex_oxc_ast::allocator::Allocator,
) -> Option<(usize, Expr<'a>)> {
  props.iter().enumerate().find_map(|(idx, prop)| {
    let ObjectPropertyKind::ObjectProperty(prop) = prop else {
      return None;
    };

    let value = match prop_of(prop) {
      Prop::KeyValue(key_value) => {
        (try_namespace_name_from_prop_key(stylex_ast::ast::views::prop_name(key_value))?
          == sx_prop_name)
          .then(|| clone_keep(&key_value.value, allocator))
      },
      Prop::Shorthand(ident) => {
        (ident.name.as_str() == sx_prop_name).then(|| clone_keep(&prop.value, allocator))
      },
      _ => None,
    }?;

    Some((idx, value))
  })
}

/// Whether `call` is a JSX/VDOM runtime call `(elementName, props, ...)`, ignoring parentheses
/// around the callee and receiver.
fn is_jsx_runtime_call(call: &CallExpr<'_>) -> bool {
  match normalize_expr(&call.callee) {
    Expr::Identifier(ident) => {
      let name = ident.name.as_str();

      let name = name.strip_suffix("DEV").unwrap_or(name);
      let name = name.strip_prefix('_').unwrap_or(name);

      RUNTIME_JSX_CALL_NAMES.contains(&name)
    },
    callee => match callee.as_member_expression() {
      Some(member) if !matches!(member.object(), Expr::Super(_)) => {
        if let (Expr::Identifier(obj), MemberProp::Ident(prop)) =
          (normalize_expr(member.object()), member_prop(member))
        {
          obj.name.as_str() == "React" && prop.name.as_str() == "createElement"
        } else {
          false
        }
      },
      _ => false,
    },
  }
}

#[cfg(test)]
#[path = "tests/sx_runtime_binding_test.rs"]
mod tests;
