//! Arena clones that keep binding contexts.
//!
//! SWC nodes were cloned with `Clone`, which kept every `SyntaxContext`. oxc's
//! `clone_in` empties the semantic id cells the contexts live in (see
//! [`crate::ctxt`]), so the core clones with `clone_in_with_semantic_ids`,
//! through these helpers.

use oxc_allocator::{Allocator, CloneIn};

/// Clones `node` into `allocator`, keeping every context.
#[inline]
pub fn clone_keep<'a, T>(node: &T, allocator: &'a Allocator) -> T::Cloned
where
  T: CloneIn<'a>,
{
  node.clone_in_with_semantic_ids(allocator)
}

/// [`clone_keep`] as a method.
pub trait CloneKeep<'a>: CloneIn<'a> {
  /// Clones `self` into `allocator`, keeping every context.
  #[inline]
  fn clone_keep(&self, allocator: &'a Allocator) -> Self::Cloned {
    self.clone_in_with_semantic_ids(allocator)
  }
}

impl<'a, T: CloneIn<'a>> CloneKeep<'a> for T {}

/// Clones `node` into `allocator`, keeping every context, and moves the clone
/// into the arena. For values that hold a node and must be `Clone` (a shared
/// reference copies freely; the clone is never mutated).
#[inline]
pub fn alloc_keep<'a, T>(node: &T, allocator: &'a Allocator) -> &'a T::Cloned
where
  T: CloneIn<'a>,
{
  allocator.alloc(node.clone_in_with_semantic_ids(allocator))
}
