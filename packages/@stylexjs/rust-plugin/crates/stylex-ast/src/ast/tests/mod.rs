mod convertors_invalid_utf8_test;
mod convertors_key_value_test;
mod convertors_test;
mod factories_error_paths_test;
mod factories_test;
mod keys_test;
mod objects_test;
mod source_file_test;

use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression, MemberExpression, ObjectExpression, ObjectProperty, ObjectPropertyKind},
  clone_keep,
  testing::{parse_expr, test_allocator},
};

/// A builder over a leaked arena.
pub(super) fn builder() -> &'static AstBuilder<'static> {
  Box::leak(Box::new(AstBuilder::new(test_allocator())))
}

/// An expression parsed from source, leaked.
pub(super) fn expr(source: &str) -> &'static Expression<'static> {
  Box::leak(Box::new(parse_expr(source)))
}

/// The object literal `source` spells (parentheses optional).
pub(super) fn object(source: &str) -> &'static ObjectExpression<'static> {
  match crate::ast::convertors::normalize_expr(expr(source)) {
    Expression::ObjectExpression(object) => object,
    other => panic!("`{source}` is not an object literal: {other:?}"),
  }
}

/// The properties of the object literal `source` spells, as owned clones.
pub(super) fn props(source: &str) -> Vec<ObjectPropertyKind<'static>> {
  object(source)
    .properties
    .iter()
    .map(|prop| clone_keep(prop, test_allocator()))
    .collect()
}

/// The first property of the object literal `source` spells.
pub(super) fn first_prop(source: &str) -> &'static ObjectPropertyKind<'static> {
  &object(source).properties[0]
}

/// The first property of the object literal `source` spells, when it is not a spread.
pub(super) fn first_property(source: &str) -> &'static ObjectProperty<'static> {
  match first_prop(source) {
    ObjectPropertyKind::ObjectProperty(prop) => prop,
    other => panic!("`{source}` starts with a spread: {other:?}"),
  }
}

/// The member expression `source` spells.
pub(super) fn member(source: &str) -> &'static MemberExpression<'static> {
  match expr(source).as_member_expression() {
    Some(member) => member,
    None => panic!("`{source}` is not a member expression"),
  }
}
