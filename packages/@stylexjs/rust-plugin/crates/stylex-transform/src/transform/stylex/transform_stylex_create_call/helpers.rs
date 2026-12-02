use std::borrow::Cow;

use super::*;
use stylex_ast::ast::convertors::normalize_expr;
use stylex_oxc_ast::AstBuilder;
use stylex_oxc_ast::{
  ast::{
    BinaryOperator, IdentifierReference, LogicalOperator, Statement, UnaryOperator,
    VariableDeclaration, VariableDeclarationKind,
  },
  binding_from,
};

/// Placeholder value shorthands are expanded with; only which declarations result matters.
/// Matches `legacy-expand-shorthands.js` (`'p' + i`) only because no expansion reads the index.
const SHORTHAND_MARKER: &str = "p0";

pub(super) fn legacy_expand_shorthands<'a>(
  dynamic_styles: Vec<DynamicStyle<'a>>,
) -> Vec<DynamicStyle<'a>> {
  // Same options for every style, so build them once.
  let options =
    StyleXStateOptions::default().with_style_resolution(StyleResolution::LegacyExpandShorthands);

  let expanded_keys_to_key_paths: Vec<DynamicStyle<'a>> = dynamic_styles
    .iter()
    .flat_map(|dynamic_style| {
      let obj_entry = (
        Cow::Borrowed(dynamic_style.key.as_str()),
        PreRuleValue::string(SHORTHAND_MARKER),
      );

      flat_map_expanded_shorthands(obj_entry, &options)
        .into_iter()
        .map(move |pair| (dynamic_style, pair))
    })
    .filter_map(|(that_dyn_style, OrderPair(key, value))| {
      // Skip properties the expansion nulled out (e.g. `marginInline` unsets `marginLeft`).
      value?;

      let key = key.into_owned();
      Some(DynamicStyle {
        key: key.clone(),
        // A key is a non-empty prefix of its path (see `dynamic_styles_of_namespace`).
        path: if that_dyn_style.path == that_dyn_style.key {
          key
        } else {
          that_dyn_style
            .path
            .replace(&(that_dyn_style.key.clone() + "_"), &(key + "_"))
        },
        ..that_dyn_style.clone()
      })
    })
    .collect();

  expanded_keys_to_key_paths
}

pub(super) fn create_property_rule(variable_name: &str, is_pseudo_element: bool) -> String {
  let inherits = if is_pseudo_element { "true" } else { "false" };
  let mut rule = String::with_capacity(variable_name.len() + inherits.len() + 40);
  rule.push_str("@property ");
  rule.push_str(variable_name);
  rule.push_str(" { syntax: \"*\"; inherits: ");
  rule.push_str(inherits);
  rule.push_str(";}");
  rule
}

pub(super) fn is_safe_to_skip_null_check(expr: &Expr<'_>) -> bool {
  let expr = normalize_expr(expr);

  match expr {
    Expr::TemplateLiteral(_) => true,
    Expr::StringLiteral(_) | Expr::NumericLiteral(_) | Expr::BooleanLiteral(_) => true,
    Expr::BinaryExpression(bin_expr) => matches!(
      bin_expr.operator,
      BinaryOperator::Addition
        | BinaryOperator::Subtraction
        | BinaryOperator::Multiplication
        | BinaryOperator::Division
        | BinaryOperator::Remainder
        | BinaryOperator::Exponential
    ),
    Expr::LogicalExpression(logical) => match logical.operator {
      LogicalOperator::Coalesce | LogicalOperator::Or => {
        is_safe_to_skip_null_check(&logical.left) || is_safe_to_skip_null_check(&logical.right)
      },
      LogicalOperator::And => {
        is_safe_to_skip_null_check(&logical.left) && is_safe_to_skip_null_check(&logical.right)
      },
    },
    Expr::UnaryExpression(unary_expr) => matches!(
      unary_expr.operator,
      UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus
    ),
    Expr::ConditionalExpression(cond_expr) => {
      is_safe_to_skip_null_check(&cond_expr.consequent)
        && is_safe_to_skip_null_check(&cond_expr.alternate)
    },
    _ => false,
  }
}

pub(super) fn has_explicit_nullish_fallback(expr: &Expr<'_>) -> bool {
  let expr = normalize_expr(expr);
  match expr {
    Expr::NullLiteral(_) => true,
    Expr::Identifier(ident) if ident.name == "undefined" => true,
    Expr::UnaryExpression(unary) if matches!(unary.operator, UnaryOperator::Void) => true,
    Expr::ConditionalExpression(cond) => {
      has_explicit_nullish_fallback(&cond.consequent)
        || has_explicit_nullish_fallback(&cond.alternate)
    },
    Expr::LogicalExpression(logical) => {
      has_explicit_nullish_fallback(&logical.left) || has_explicit_nullish_fallback(&logical.right)
    },
    _ => false,
  }
}

/// The nullish fallback of the first variable `rule` names that has one.
pub(super) fn extract_expr_from_rule<'a>(
  rule: &str,
  nullish_var_expressions: &FxHashMap<String, &'a Expr<'a>>,
) -> Option<&'a Expr<'a>> {
  VAR_EXTRACTION_REGEX
    .captures_iter(rule)
    .flatten()
    .filter_map(|cap| cap.get(1))
    .find_map(|var_match| nullish_var_expressions.get(var_match.as_str()).copied())
}

/// Hoist an expression to a module-level `const` queued before the current statement.
/// `stem` seeds the generated name; returns the identifier.
fn hoist_to_module_level<'a>(
  stem: &'static str,
  ast_expression: Expr<'a>,
  state: &mut stylex_state::state_manager::StateManager<'a>,
) -> IdentifierReference<'a> {
  let hoisted_ident = state.next_hoisted_ident(stem);
  let b = &AstBuilder::new(state.allocator());

  let var_decl = VariableDeclaration::new(
    DUMMY_SP,
    VariableDeclarationKind::Const,
    b.vec1(create_var_declarator(
      b,
      binding_from(b, &hoisted_ident),
      ast_expression,
    )),
    false,
    b,
  );

  let module_item = state
    .allocator()
    .alloc(Statement::VariableDeclaration(b.alloc(var_decl)));
  state.queue_at_current_statement(module_item);

  hoisted_ident
}

/// Hoist a static fragment of a style value to a `_temp` constant.
pub(crate) fn hoist_expression<'a>(
  ast_expression: Expr<'a>,
  state: &mut stylex_state::state_manager::StateManager<'a>,
) -> IdentifierReference<'a> {
  hoist_to_module_level("temp", ast_expression, state)
}

/// Hoist a non-module-level `stylex.create` styles object to a `_styles` constant.
/// A dynamic entry may reference an enclosing-scope binding that is undeclared at module level:
/// ```js
/// export function render() {
///   const gap = compute();
///   const styles = stylex.create({ box: (v) => ({ width: v, margin: gap }) });
///   return stylex.props(styles.box(1));
/// }
/// ```
///
/// The module loads but the call fails; recorded by
/// `a_nested_dynamic_entry_keeps_a_reference_to_the_scope_it_left`.
pub(crate) fn hoist_styles_object<'a>(
  ast_expression: Expr<'a>,
  state: &mut stylex_state::state_manager::StateManager<'a>,
) -> Expr<'a> {
  let ident = hoist_to_module_level("styles", ast_expression, state);
  Expr::Identifier(stylex_oxc_ast::allocator::Box::new_in(
    ident,
    &state.allocator(),
  ))
}
