//! Small conveniences over oxc's builder for the translated core.

use stylex_oxc_ast::{
  AstBuilder,
  allocator::{Allocator, Box as ArenaBox, GetAllocator, Vec as ArenaVec},
};

/// Arena moves through a builder, as SWC's `Box::new` was used.
pub(crate) trait BuilderExt<'a> {
  /// Moves `value` into the arena.
  fn alloc<T>(&self, value: T) -> ArenaBox<'a, T>;
  /// The arena the builder allocates in.
  fn arena(&self) -> &'a Allocator;
  /// An arena list of one item.
  fn vec1<T>(&self, value: T) -> ArenaVec<'a, T>;
  /// An arena list of `items`.
  fn vec_from<T>(&self, items: impl IntoIterator<Item = T>) -> ArenaVec<'a, T>;
}

impl<'a> BuilderExt<'a> for AstBuilder<'a> {
  #[inline]
  fn alloc<T>(&self, value: T) -> ArenaBox<'a, T> {
    ArenaBox::new_in(value, self)
  }

  #[inline]
  fn arena(&self) -> &'a Allocator {
    self.allocator()
  }

  #[inline]
  fn vec1<T>(&self, value: T) -> ArenaVec<'a, T> {
    let mut list = ArenaVec::with_capacity_in(1, self);
    list.push(value);
    list
  }

  #[inline]
  fn vec_from<T>(&self, items: impl IntoIterator<Item = T>) -> ArenaVec<'a, T> {
    ArenaVec::from_iter_in(items, self)
  }
}

/// SWC's `Expr` accessors, for code translated from it.
pub(crate) trait ExprExt<'a> {
  fn as_object(&self) -> Option<&stylex_oxc_ast::ast::ObjectExpression<'a>>;
  fn is_object(&self) -> bool {
    self.as_object().is_some()
  }
}

impl<'a> ExprExt<'a> for stylex_oxc_ast::ast::Expression<'a> {
  #[inline]
  fn as_object(&self) -> Option<&stylex_oxc_ast::ast::ObjectExpression<'a>> {
    match self {
      stylex_oxc_ast::ast::Expression::ObjectExpression(object) => Some(object),
      _ => None,
    }
  }
}
