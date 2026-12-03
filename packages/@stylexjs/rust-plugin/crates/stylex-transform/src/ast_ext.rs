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
}
