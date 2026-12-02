//! Node factories. Every node is built in the arena of the builder passed in,
//! with `DUMMY_SP` and no contexts (SWC's `SyntaxContext::empty()`), as the
//! SWC factories built them.

use stylex_macros::stylex_panic;
use stylex_oxc_ast::{
  AstBuilder, DUMMY_SP,
  allocator::{Box as ArenaBox, GetAllocator, Vec as ArenaVec},
  ast::{
    Argument, ArrayExpression, ArrayExpressionElement, ArrowFunctionBody, BigIntLiteral,
    BinaryExpression, BinaryOperator, BindingIdentifier, BindingPattern, BooleanLiteral,
    CallExpression, Expression, FormalParameter, FormalParameterKind, FormalParameters,
    IdentifierName, IdentifierReference, ImportDeclaration, ImportDeclarationSpecifier,
    ImportOrExportKind, JSXAttribute, JSXAttributeItem, JSXAttributeName, JSXAttributeValue,
    LogicalExpression, LogicalOperator, MemberExpression, NullLiteral, NumberBase, NumericLiteral,
    ObjectExpression, ObjectPropertyKind, PropertyKey, PropertyKind, SequenceExpression,
    SpreadElement, Statement, StringLiteral, UnaryExpression, VariableDeclarator,
  },
  span::Span,
  clone_keep,
  str::{Ident, JSStr, Str},
};

use super::convertors::{
  convert_string_to_prop_name, create_bool_expr, create_null_expr, create_number_expr,
  create_string_expr,
};

/// Moves `value` into the arena.
#[inline]
pub fn arena_box<'a, T>(b: &AstBuilder<'a>, value: T) -> ArenaBox<'a, T> {
  ArenaBox::new_in(value, b)
}

/// A name in the arena.
#[inline]
pub fn ident_name<'a>(b: &AstBuilder<'a>, name: &str) -> Ident<'a> {
  Ident::from_str_in(name, b)
}

/// Wraps an owned expression in a parenthesized expression with `DUMMY_SP`.
#[inline]
pub fn wrap_in_paren<'a>(b: &AstBuilder<'a>, expr: Expression<'a>) -> Expression<'a> {
  Expression::new_parenthesized_expression(DUMMY_SP, expr, b)
}

/// Wraps a clone of an expression (contexts kept) in a parenthesized expression.
#[inline]
pub fn wrap_in_paren_ref<'a>(b: &AstBuilder<'a>, expr: &Expression<'a>) -> Expression<'a> {
  wrap_in_paren(b, clone_keep(expr, b.allocator()))
}

/// An object literal of `props`.
#[inline]
pub fn create_object_lit<'a>(
  b: &AstBuilder<'a>,
  props: Vec<ObjectPropertyKind<'a>>,
) -> ObjectExpression<'a> {
  ObjectExpression::new(DUMMY_SP, ArenaVec::from_iter_in(props, b), b)
}

/// An array literal of `elems`; see [`create_array_element`] and [`create_array_hole`].
#[inline]
pub fn create_array_lit<'a>(
  b: &AstBuilder<'a>,
  elems: Vec<ArrayExpressionElement<'a>>,
) -> ArrayExpression<'a> {
  ArrayExpression::new(DUMMY_SP, ArenaVec::from_iter_in(elems, b), b)
}

/// An object literal expression of `props`.
#[inline]
pub fn create_object_expression<'a>(
  b: &AstBuilder<'a>,
  props: Vec<ObjectPropertyKind<'a>>,
) -> Expression<'a> {
  Expression::ObjectExpression(arena_box(b, create_object_lit(b, props)))
}

#[inline]
pub fn create_array_expression<'a>(
  b: &AstBuilder<'a>,
  elems: Vec<ArrayExpressionElement<'a>>,
) -> Expression<'a> {
  Expression::ArrayExpression(arena_box(b, create_array_lit(b, elems)))
}

/// An array element holding `expr` (SWC's `Some(ExprOrSpread { spread: None, .. })`).
#[inline]
pub fn create_array_element<'a>(expr: Expression<'a>) -> ArrayExpressionElement<'a> {
  ArrayExpressionElement::from(expr)
}

/// A hole in an array literal (SWC's `None` element).
#[inline]
pub fn create_array_hole<'a>(b: &AstBuilder<'a>) -> ArrayExpressionElement<'a> {
  ArrayExpressionElement::new_elision(DUMMY_SP, b)
}

/// SWC's `BinExpr` for an arithmetic, comparison or bitwise operator.
#[inline]
pub fn create_bin_expr<'a>(
  b: &AstBuilder<'a>,
  op: BinaryOperator,
  left: Expression<'a>,
  right: Expression<'a>,
) -> Expression<'a> {
  Expression::BinaryExpression(arena_box(
    b,
    BinaryExpression::new(DUMMY_SP, left, op, right, b),
  ))
}

/// SWC's `BinExpr` for `&&`, `||` and `??`, which oxc keeps apart.
#[inline]
pub fn create_logical_expr<'a>(
  b: &AstBuilder<'a>,
  op: LogicalOperator,
  left: Expression<'a>,
  right: Expression<'a>,
) -> Expression<'a> {
  Expression::LogicalExpression(arena_box(
    b,
    LogicalExpression::new(DUMMY_SP, left, op, right, b),
  ))
}

#[inline]
pub fn create_cond_expr<'a>(
  b: &AstBuilder<'a>,
  test: Expression<'a>,
  cons: Expression<'a>,
  alt: Expression<'a>,
) -> Expression<'a> {
  Expression::new_conditional_expression(DUMMY_SP, test, cons, alt, b)
}

/// A property `key: value`, the key an identifier when `key` may be one, else a string.
#[inline]
pub fn create_key_value_prop<'a>(
  b: &AstBuilder<'a>,
  key: &str,
  value: Expression<'a>,
) -> ObjectPropertyKind<'a> {
  ObjectPropertyKind::new_object_property(
    DUMMY_SP,
    PropertyKind::Init,
    convert_string_to_prop_name(b, key),
    value,
    false,
    false,
    false,
    b,
  )
}

/// A binding of `name`, with no context.
#[inline]
pub fn create_binding_ident<'a>(b: &AstBuilder<'a>, name: &str) -> BindingIdentifier<'a> {
  BindingIdentifier::new(DUMMY_SP, ident_name(b, name), b)
}

/// A string literal with no raw text (SWC's `Lit::from(&str)`).
#[inline]
pub fn create_string_lit<'a>(b: &AstBuilder<'a>, value: &str) -> StringLiteral<'a> {
  StringLiteral::new(DUMMY_SP, JSStr::from_str_in(value, b), None, b)
}

/// A number literal with no raw text (SWC's `Lit::from(f64)`).
#[inline]
pub fn create_number_lit<'a>(b: &AstBuilder<'a>, value: f64) -> NumericLiteral<'a> {
  NumericLiteral::new(DUMMY_SP, value, None, NumberBase::Decimal, b)
}

/// A bigint literal from its base-10 digits, with no raw text.
#[inline]
pub fn create_big_int_lit<'a>(b: &AstBuilder<'a>, value: &str) -> BigIntLiteral<'a> {
  BigIntLiteral::new(
    DUMMY_SP,
    Str::from_str_in(value, b),
    None,
    stylex_oxc_ast::ast::BigintBase::Decimal,
    b,
  )
}

#[inline]
pub fn create_boolean_lit<'a>(b: &AstBuilder<'a>, value: bool) -> BooleanLiteral {
  BooleanLiteral::new(DUMMY_SP, value, b)
}

#[inline]
pub fn create_null_lit<'a>(b: &AstBuilder<'a>) -> NullLiteral {
  NullLiteral::new(DUMMY_SP, b)
}

/// A reference to `name`, with no context (SWC's `Ident::from(&str)`).
#[inline]
pub fn create_ident<'a>(b: &AstBuilder<'a>, name: &str) -> IdentifierReference<'a> {
  IdentifierReference::new(DUMMY_SP, ident_name(b, name), b)
}

#[inline]
pub fn create_nested_object_prop<'a>(
  b: &AstBuilder<'a>,
  key: &str,
  values: Vec<ObjectPropertyKind<'a>>,
) -> ObjectPropertyKind<'a> {
  create_key_value_prop(b, key, create_object_expression(b, values))
}

/// A property with an identifier key, skipping identifier validation (for keys like
/// `@media …` that callers read back as names).
#[inline]
pub fn create_ident_key_value_prop<'a>(
  b: &AstBuilder<'a>,
  key: &str,
  value: Expression<'a>,
) -> ObjectPropertyKind<'a> {
  ObjectPropertyKind::new_object_property(
    DUMMY_SP,
    PropertyKind::Init,
    PropertyKey::new_static_identifier(DUMMY_SP, ident_name(b, key), b),
    value,
    false,
    false,
    false,
    b,
  )
}

/// Same as [`create_ident_key_value_prop`]; SWC's `KeyValueProp` with an `IdentName` key.
#[inline]
pub fn create_key_value_prop_ident<'a>(
  b: &AstBuilder<'a>,
  key: &str,
  value: Expression<'a>,
) -> ObjectPropertyKind<'a> {
  create_ident_key_value_prop(b, key, value)
}

/// A property with a string key, unconditionally (e.g. `$$css`).
#[inline]
pub fn create_str_key_value_prop<'a>(
  b: &AstBuilder<'a>,
  key: &str,
  value: Expression<'a>,
) -> ObjectPropertyKind<'a> {
  ObjectPropertyKind::new_object_property(
    DUMMY_SP,
    PropertyKind::Init,
    PropertyKey::StringLiteral(arena_box(b, create_string_lit(b, key))),
    value,
    false,
    false,
    false,
    b,
  )
}

/// A property with a string value.
#[inline]
pub fn create_string_key_value_prop<'a>(
  b: &AstBuilder<'a>,
  key: &str,
  value: &str,
) -> ObjectPropertyKind<'a> {
  let value = create_string_expr(b, value);

  create_key_value_prop(b, key, value)
}

// NOTE: Tests only using this function
#[allow(dead_code)]
pub fn create_string_array_prop<'a>(
  b: &AstBuilder<'a>,
  key: &str,
  value: &[&str],
) -> ObjectPropertyKind<'a> {
  let elems = value
    .iter()
    .map(|v| create_array_element(create_string_expr(b, v)))
    .collect();

  create_key_value_prop(b, key, create_array_expression(b, elems))
}

/// A property with a boolean value.
#[inline]
pub fn create_boolean_prop<'a>(
  b: &AstBuilder<'a>,
  key: &str,
  value: Option<bool>,
) -> ObjectPropertyKind<'a> {
  match value {
    Some(value) => create_key_value_prop(b, key, create_bool_expr(b, value)),
    None => stylex_panic!("Value is not a boolean"),
  }
}

/// A call argument holding `expr`, with no spread (SWC's `ExprOrSpread`).
#[inline]
pub fn create_expr_or_spread<'a>(expr: Expression<'a>) -> Argument<'a> {
  Argument::from(expr)
}

/// A call argument holding a string.
#[inline]
pub fn create_string_expr_or_spread<'a>(b: &AstBuilder<'a>, value: &str) -> Argument<'a> {
  create_expr_or_spread(create_string_expr(b, value))
}

#[inline]
pub fn create_number_expr_or_spread<'a>(b: &AstBuilder<'a>, value: f64) -> Argument<'a> {
  create_expr_or_spread(create_number_expr(b, value))
}

// NOTE: Tests only using this function
#[allow(dead_code)]
pub fn create_array<'a>(b: &AstBuilder<'a>, values: &[Expression<'a>]) -> ArrayExpression<'a> {
  array_fabric(b, values, false)
}

/// An array literal spreading each of `values` (`[...a, ...b]`).
#[inline]
pub fn create_spreaded_array<'a>(
  b: &AstBuilder<'a>,
  values: &[Expression<'a>],
) -> ArrayExpression<'a> {
  array_fabric(b, values, true)
}

fn array_fabric<'a>(
  b: &AstBuilder<'a>,
  values: &[Expression<'a>],
  spread: bool,
) -> ArrayExpression<'a> {
  let elems = values
    .iter()
    .map(|value| {
      let value = clone_keep(value, b.allocator());
      match spread {
        true => ArrayExpressionElement::new_spread_element(DUMMY_SP, value, b),
        false => create_array_element(value),
      }
    })
    .collect();

  create_array_lit(b, elems)
}

/// An identifier name (a property name), from a string.
#[inline]
pub fn create_ident_name<'a>(b: &AstBuilder<'a>, name: &str) -> IdentifierName<'a> {
  IdentifierName::new(DUMMY_SP, ident_name(b, name), b)
}

/// A spread of `expr`.
#[inline]
pub fn create_spread_element<'a>(b: &AstBuilder<'a>, expr: Expression<'a>) -> SpreadElement<'a> {
  SpreadElement::new(DUMMY_SP, expr, b)
}

/// An object spread (`{ ...expr }`).
#[inline]
pub fn create_spread_prop<'a>(b: &AstBuilder<'a>, expr: Expression<'a>) -> ObjectPropertyKind<'a> {
  ObjectPropertyKind::new_spread_property(DUMMY_SP, expr, b)
}

/// `obj.name`.
#[inline]
pub fn create_static_member_expr<'a>(
  b: &AstBuilder<'a>,
  obj: Expression<'a>,
  name: &str,
) -> MemberExpression<'a> {
  MemberExpression::new_static_member_expression(
    DUMMY_SP,
    obj,
    create_ident_name(b, name),
    false,
    b,
  )
}

/// `obj[expr]`.
#[inline]
pub fn create_computed_member_expr<'a>(
  b: &AstBuilder<'a>,
  obj: Expression<'a>,
  expr: Expression<'a>,
) -> MemberExpression<'a> {
  MemberExpression::new_computed_member_expression(DUMMY_SP, obj, expr, false, b)
}

/// `obj.<key>`: an identifier property when `key` is a valid identifier (same rule as
/// [`convert_string_to_prop_name`]), else a computed string key (`obj["--c"]`).
#[inline]
pub fn create_member_expr_from_key<'a>(
  b: &AstBuilder<'a>,
  obj: Expression<'a>,
  key: &str,
) -> MemberExpression<'a> {
  match convert_string_to_prop_name(b, key) {
    PropertyKey::StaticIdentifier(_) => create_static_member_expr(b, obj, key),
    _ => create_computed_member_expr(b, obj, create_string_expr(b, key)),
  }
}

/// `callee_member(...args)`.
#[inline]
pub fn create_member_call_expr<'a>(
  b: &AstBuilder<'a>,
  callee_member: MemberExpression<'a>,
  args: Vec<Argument<'a>>,
) -> CallExpression<'a> {
  create_call_expr(b, Expression::from(callee_member), args)
}

/// `(<callee>)(...args)`.
#[inline]
pub fn create_call_expr<'a>(
  b: &AstBuilder<'a>,
  callee: Expression<'a>,
  args: Vec<Argument<'a>>,
) -> CallExpression<'a> {
  CallExpression::new(
    DUMMY_SP,
    callee,
    None,
    ArenaVec::from_iter_in(args, b),
    false,
    b,
  )
}

/// `func(...args)` for an identifier callee.
#[inline]
pub fn create_ident_call_expr<'a>(
  b: &AstBuilder<'a>,
  callee_ident: &str,
  args: Vec<Argument<'a>>,
) -> CallExpression<'a> {
  create_call_expr(
    b,
    Expression::Identifier(arena_box(b, create_ident(b, callee_ident))),
    args,
  )
}

/// `() => expr`.
#[inline]
pub fn create_arrow_expression<'a>(
  b: &AstBuilder<'a>,
  body_expr: Expression<'a>,
) -> Expression<'a> {
  create_arrow_expression_with_params(b, vec![], body_expr)
}

/// `(params) => expr` for plain identifier parameters.
#[inline]
pub fn create_arrow_expression_with_params<'a>(
  b: &AstBuilder<'a>,
  params: Vec<BindingIdentifier<'a>>,
  body_expr: Expression<'a>,
) -> Expression<'a> {
  let items = params.into_iter().map(|param| {
    FormalParameter::new(
      DUMMY_SP,
      ArenaVec::new_in(b),
      BindingPattern::BindingIdentifier(arena_box(b, param)),
      None,
      None,
      false,
      None,
      false,
      false,
      b,
    )
  });
  let params = FormalParameters::boxed(
    DUMMY_SP,
    FormalParameterKind::ArrowFormalParameters,
    ArenaVec::from_iter_in(items, b),
    None,
    b,
  );

  Expression::new_arrow_function_expression(
    DUMMY_SP,
    false,
    None,
    params,
    None,
    ArrowFunctionBody::from(body_expr),
    b,
  )
}

/// `{...expr}` as a JSX attribute.
#[inline]
pub fn create_jsx_spread_attr<'a>(
  b: &AstBuilder<'a>,
  expr: Expression<'a>,
) -> JSXAttributeItem<'a> {
  JSXAttributeItem::new_spread_attribute(DUMMY_SP, expr, b)
}

/// A JSX attribute as an attribute item.
#[inline]
pub fn create_jsx_attr_or_spread<'a>(
  b: &AstBuilder<'a>,
  attr: JSXAttribute<'a>,
) -> JSXAttributeItem<'a> {
  JSXAttributeItem::Attribute(arena_box(b, attr))
}

/// `name={value}` and the like.
#[allow(dead_code)]
#[inline]
pub fn create_jsx_attr<'a>(
  b: &AstBuilder<'a>,
  name: &str,
  value: JSXAttributeValue<'a>,
) -> JSXAttribute<'a> {
  JSXAttribute::new(
    DUMMY_SP,
    JSXAttributeName::new_identifier(DUMMY_SP, Str::from_str_in(name, b), b),
    Some(value),
    b,
  )
}

/// `<binding> = init`; the binding keeps its context.
#[inline]
pub fn create_var_declarator<'a>(
  b: &AstBuilder<'a>,
  binding: BindingIdentifier<'a>,
  init: Expression<'a>,
) -> VariableDeclarator<'a> {
  VariableDeclarator::new(
    DUMMY_SP,
    BindingPattern::BindingIdentifier(arena_box(b, binding)),
    None,
    Some(init),
    false,
    b,
  )
}

/// `<binding> = null`.
#[inline]
pub fn create_null_var_declarator<'a>(
  b: &AstBuilder<'a>,
  binding: BindingIdentifier<'a>,
) -> VariableDeclarator<'a> {
  create_var_declarator(b, binding, create_null_expr(b))
}

/// `<binding> = 'value'`.
#[inline]
pub fn create_string_var_declarator<'a>(
  b: &AstBuilder<'a>,
  binding: BindingIdentifier<'a>,
  value: &str,
) -> VariableDeclarator<'a> {
  create_var_declarator(b, binding, create_string_expr(b, value))
}

/// `import * as <local> from '<source>'`, as a statement.
#[inline]
pub fn create_import_namespace_decl<'a>(
  b: &AstBuilder<'a>,
  local: &str,
  source: &str,
) -> Statement<'a> {
  let specifiers = ArenaVec::from_iter_in(
    [ImportDeclarationSpecifier::new_import_namespace_specifier(
      DUMMY_SP,
      create_binding_ident(b, local),
      b,
    )],
    b,
  );

  Statement::ImportDeclaration(ImportDeclaration::boxed(
    DUMMY_SP,
    Some(specifiers),
    create_string_lit(b, source),
    None,
    None,
    ImportOrExportKind::Value,
    b,
  ))
}

/// A clone of a unary expression as an expression (deep-copies the operand, contexts kept).
#[inline]
pub fn create_unary_expr<'a>(b: &AstBuilder<'a>, unary: &UnaryExpression<'a>) -> Expression<'a> {
  Expression::UnaryExpression(arena_box(b, clone_keep(unary, b.allocator())))
}

/// SWC's `Expr::Invalid { span }`: a placeholder that names a source range and matches no
/// authored node. oxc has no invalid expression, so it is an empty sequence expression.
pub fn create_invalid_expr<'a>(b: &AstBuilder<'a>, span: Span) -> Expression<'a> {
  Expression::SequenceExpression(arena_box(
    b,
    SequenceExpression::new(span, ArenaVec::new_in(b), b),
  ))
}

/// Whether `expr` is a [`create_invalid_expr`] placeholder.
pub fn is_invalid_expr(expr: &Expression<'_>) -> bool {
  matches!(expr, Expression::SequenceExpression(sequence) if sequence.expressions.is_empty())
}
