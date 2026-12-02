//! Inline atomic-style transform for `@stylexjs/atoms`:
//!
//! - `css.display.flex` → `{ $$css: true, display: "x..." }` (static)
//! - `css.color(value)` → a hoisted dynamic-style function call (dynamic)

use rustc_hash::FxHashMap;
use stylex_ast::ast::{
  convertors::{
    convert_member_prop_to_string, create_bool_expr, create_ident_expr, create_null_expr,
    create_string_expr,
  },
  factories::{
    arena_box, create_array_element, create_array_expression, create_arrow_expression_with_params,
    create_bin_expr, create_binding_ident, create_cond_expr, create_expr_or_spread,
    create_key_value_prop, create_member_call_expr, create_member_expr_from_key,
    create_object_expression, create_str_key_value_prop,
  },
  views::member_prop,
};
use stylex_constants::constants::common::COMPILED_KEY;
use stylex_oxc_ast::{
  AstBuilder, Id,
  allocator::Allocator,
  ast::{
    Argument, BinaryOperator, CallExpression as CallExpr, Expression as Expr,
    IdentifierReference as Ident, MemberExpression as MemberExpr,
  },
  clone_keep, reference_id,
  span::{GetSpan, Span},
  visit::{VisitMut, walk_mut},
};

/// The npm package name that marks an import as an atoms source.
pub const ATOMS_SOURCE: &str = "@stylexjs/atoms";

/// A flat compiled value: a class name string, the `$$css` marker, or `null`.
#[derive(Debug, Clone, PartialEq)]
pub enum AtomFlatValue {
  String(String),
  Bool(bool),
  Null,
}

/// A single injected CSS rule produced while compiling an atom.
#[derive(Debug, Clone, PartialEq)]
pub struct InjectedAtomStyle {
  pub class_name: String,
  pub priority: f64,
  pub ltr: String,
  pub rtl: Option<String>,
}

/// The result of compiling one `{ [property]: value }` atom via [`Compile::style_x_create_set`].
#[derive(Debug)]
pub struct AtomCompileResult<'a> {
  /// The compiled `__inline__` namespace, e.g. `{ display: "x78zum5", $$css: true }`.
  pub compiled_ast: Expr<'a>,
  /// Flat view of the same namespace, used to find the property hash and class name.
  pub compiled_flat: Vec<(String, AtomFlatValue)>,
  pub injected: Vec<InjectedAtomStyle>,
}

/// A detected static style, e.g. `{ property: "display", value: "flex" }`.
#[derive(Debug, Clone, PartialEq)]
pub struct StaticStyle {
  pub property: String,
  pub value: String,
}

/// A detected dynamic style, e.g. `css.color(value)` → `{ property: "color", value }`.
#[derive(Debug)]
pub struct DynamicStyle<'a> {
  pub property: String,
  /// An arena clone of the argument, contexts kept.
  pub value: Expr<'a>,
}

/// Compilation utilities injected by the consumer (JS `compile` plus `StateManager` access).
pub trait Compile<'a> {
  /// The builder of the program being transformed.
  fn builder(&self) -> &AstBuilder<'a>;

  /// Local identifier → imported name; namespace/default imports map to `"*"`.
  fn atom_imports(&self) -> &FxHashMap<Id<'a>, String>;

  /// `compile.styleXCreateSet` (plus dev class names) on `{ __inline__: { [property]: value } }`.
  /// `None` leaves the authored expression for the runtime.
  fn style_x_create_set(&mut self, property: &str, value: &str) -> Option<AtomCompileResult<'a>>;

  /// Registers injected CSS rules (`state.registerStyles`).
  fn register_styles(&mut self, injected: &[InjectedAtomStyle]);

  /// Hoists an expression to module scope, returning a reference (`compile.hoistExpression`).
  fn hoist_expression(&mut self, expr: Expr<'a>) -> Expr<'a>;

  /// Called after the visitor replaced the authored expression at `span` with `new` (for the
  /// emitter's record of rewrites).
  fn replaced(&mut self, _span: Span, _new: &Expr<'a>) {}
}

/// Strips one leading underscore, for values that clash with JS reserved words or start with a
/// digit (`css.display._flex`, `css.zIndex._1`).
pub fn normalize_value(value: &str) -> String {
  match value.strip_prefix('_') {
    Some(stripped) => stripped.to_string(),
    None => value.to_string(),
  }
}

/// Whether `ident` refers to an atoms import (keyed by full `Id`, so shadowed locals don't match).
pub fn is_utility_styles_identifier<'a>(
  ident: &Ident<'a>,
  atom_imports: &FxHashMap<Id<'a>, String>,
) -> bool {
  atom_imports.contains_key(&reference_id(ident))
}

/// Detects a static atom: `css.display.flex`, `css.width['calc(...)']`, or default-import
/// `css.flex`.
pub fn get_static_style_from_path<'a>(
  member: &MemberExpr<'a>,
  atom_imports: &FxHashMap<Id<'a>, String>,
) -> Option<StaticStyle> {
  let value_key = convert_member_prop_to_string(member_prop(member))?;

  match member.object() {
    parent if parent.is_member_expression() => {
      let parent = parent.to_member_expression();
      let prop_name = convert_member_prop_to_string(member_prop(parent))?;
      if let Expr::Identifier(base) = parent.object()
        && is_utility_styles_identifier(base, atom_imports)
      {
        return Some(StaticStyle {
          property: prop_name,
          value: normalize_value(&value_key),
        });
      }
      None
    },
    Expr::Identifier(base) => match atom_imports.get(&reference_id(base)) {
      Some(imported_name) => {
        let property = if imported_name == "*" {
          value_key.clone()
        } else {
          imported_name.clone()
        };
        Some(StaticStyle {
          property,
          value: normalize_value(&value_key),
        })
      },
      None => None,
    },
    _ => None,
  }
}

/// Detects a dynamic atom: `css.color(value)` or `css.a.b(value)` (single argument).
pub fn get_dynamic_style_from_path<'a>(
  allocator: &'a Allocator,
  call: &CallExpr<'a>,
  atom_imports: &FxHashMap<Id<'a>, String>,
) -> Option<DynamicStyle<'a>> {
  let callee_member = call.callee.as_member_expression()?;

  let value_key = convert_member_prop_to_string(member_prop(callee_member))?;

  if call.arguments.len() != 1 {
    return None;
  }

  let value = match &call.arguments[0] {
    Argument::SpreadElement(_) => return None,
    arg => clone_keep(arg.to_expression(), allocator),
  };

  match callee_member.object() {
    Expr::Identifier(base) if is_utility_styles_identifier(base, atom_imports) => {
      Some(DynamicStyle {
        property: value_key,
        value,
      })
    },
    parent if parent.is_member_expression() => {
      let parent = parent.to_member_expression();
      let prop_name = convert_member_prop_to_string(member_prop(parent))?;
      if let Expr::Identifier(base) = parent.object()
        && is_utility_styles_identifier(base, atom_imports)
      {
        return Some(DynamicStyle {
          property: prop_name,
          value,
        });
      }
      None
    },
    _ => None,
  }
}

/// Compiles `css.display.flex` → `{ $$css: true, display: "x78zum5" }`; `None` leaves the
/// original expression.
pub fn compile_static_style<'a, T: Compile<'a>>(
  compiler: &mut T,
  member: &MemberExpr<'a>,
) -> Option<Expr<'a>> {
  let style = get_static_style_from_path(member, compiler.atom_imports())?;

  let result = compiler.style_x_create_set(&style.property, &style.value)?;

  compiler.register_styles(&result.injected);

  Some(result.compiled_ast)
}

/// Compiles `css.color(value)` → `_temp.color(value)`; `None` leaves the original call.
pub fn compile_dynamic_style<'a, T: Compile<'a>>(
  compiler: &mut T,
  call: &CallExpr<'a>,
) -> Option<Expr<'a>> {
  let allocator = stylex_oxc_ast::allocator::GetAllocator::allocator(compiler.builder());
  let style = get_dynamic_style_from_path(allocator, call, compiler.atom_imports())?;
  let property = style.property;

  if !is_safe_css_property_fragment(&property) {
    return None;
  }

  let var_name = format!("--x-{property}");
  let css_value = format!("var({var_name})");

  let mut result = compiler.style_x_create_set(&property, &css_value)?;

  // Find the prop-hash key: not `$$css`, not the dev class name (where key == value).
  let (prop_key, class_name) = result.compiled_flat.iter().find_map(|(key, value)| {
    if key == COMPILED_KEY {
      return None;
    }
    match value {
      AtomFlatValue::String(class_name) if class_name != key => {
        Some((key.clone(), class_name.clone()))
      },
      _ => None,
    }
  })?;

  result.injected.push(InjectedAtomStyle {
    class_name: var_name.clone(),
    priority: 0.0,
    ltr: format!("@property {var_name} {{ syntax: \"*\"; inherits: false;}}"),
    rtl: None,
  });

  compiler.register_styles(&result.injected);

  let b = compiler.builder();
  let param_expr = || create_ident_expr(b, "_v");
  let null_check = || {
    create_bin_expr(
      b,
      BinaryOperator::Inequality,
      param_expr(),
      create_null_expr(b),
    )
  };

  let compiled_obj = create_object_expression(
    b,
    vec![
      create_str_key_value_prop(
        b,
        &prop_key,
        create_cond_expr(
          b,
          null_check(),
          create_string_expr(b, &class_name),
          param_expr(),
        ),
      ),
      create_str_key_value_prop(b, COMPILED_KEY, create_bool_expr(b, true)),
    ],
  );

  let inline_vars_obj = create_object_expression(
    b,
    vec![create_str_key_value_prop(
      b,
      &var_name,
      create_cond_expr(
        b,
        null_check(),
        param_expr(),
        create_ident_expr(b, "undefined"),
      ),
    )],
  );

  let fn_body = create_array_expression(
    b,
    vec![
      create_array_element(compiled_obj),
      create_array_element(inline_vars_obj),
    ],
  );

  let arrow_fn =
    create_arrow_expression_with_params(b, vec![create_binding_ident(b, "_v")], fn_body);

  let styles_obj = create_object_expression(b, vec![create_key_value_prop(b, &property, arrow_fn)]);

  let hoisted_id = compiler.hoist_expression(styles_obj);

  let b = compiler.builder();
  let callee_member = create_member_expr_from_key(b, hoisted_id, &property);

  Some(Expr::CallExpression(arena_box(
    b,
    create_member_call_expr(b, callee_member, vec![create_expr_or_spread(style.value)]),
  )))
}

/// Rewrites atom member expressions to static objects and atom calls to hoisted calls.
pub struct UtilityStylesVisitor<'c, T> {
  compiler: &'c mut T,
}

/// Creates a [`UtilityStylesVisitor`] borrowing the injected compiler.
pub fn create_utility_styles_visitor<'a, T: Compile<'a>>(
  compiler: &mut T,
) -> UtilityStylesVisitor<'_, T> {
  UtilityStylesVisitor { compiler }
}

impl<'a, T: Compile<'a>> VisitMut<'a> for UtilityStylesVisitor<'_, T> {
  fn visit_expression(&mut self, expr: &mut Expr<'a>) {
    if let Expr::CallExpression(call) = expr {
      if let Some(replacement) = compile_dynamic_style(self.compiler, call) {
        let span = expr.span();
        *expr = replacement;
        self.compiler.replaced(span, expr);
        return;
      }

      // Not a dynamic atom: visit computed callee keys, but never compile the callee chain
      // itself as a static atom.
      self.visit_arguments(&mut call.arguments);
      match call.callee.as_member_expression_mut() {
        Some(member) => visit_member_callee(member, self),
        None => self.visit_expression(&mut call.callee),
      }
      return;
    }

    if expr.is_member_expression()
      && let Some(replacement) = compile_static_style(self.compiler, expr.to_member_expression())
    {
      let span = expr.span();
      *expr = replacement;
      self.compiler.replaced(span, expr);
      return;
    }

    walk_mut::walk_expression(self, expr);
  }
}

fn visit_member_callee<'a, T: Compile<'a>>(
  member: &mut MemberExpr<'a>,
  visitor: &mut UtilityStylesVisitor<'_, T>,
) {
  match member {
    MemberExpr::StaticMemberExpression(member) => match member.object.as_member_expression_mut() {
      Some(parent) => visit_member_callee(parent, visitor),
      None => visitor.visit_expression(&mut member.object),
    },
    MemberExpr::ComputedMemberExpression(member) => {
      match member.object.as_member_expression_mut() {
        Some(parent) => visit_member_callee(parent, visitor),
        None => visitor.visit_expression(&mut member.object),
      }
      visitor.visit_expression(&mut member.expression);
    },
    MemberExpr::PrivateFieldExpression(member) => match member.object.as_member_expression_mut() {
      Some(parent) => visit_member_callee(parent, visitor),
      None => visitor.visit_expression(&mut member.object),
    },
  }
}

fn is_safe_css_property_fragment(value: &str) -> bool {
  !value.is_empty()
    && value
      .chars()
      .all(|c| !c.is_whitespace() && !matches!(c, ';' | '{' | '}'))
}
