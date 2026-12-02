//! Binding identity for the IR (stage A2).
//!
//! Assigns `SyntaxContext`s with the semantics of SWC's
//! `resolver(unresolved_mark, top_level_mark, typescript)`, computed from
//! `oxc_semantic` while the oxc arena is alive, and applied by the lowering as
//! it creates each identifier. Must run inside the caller's `GLOBALS`.
//!
//! Equivalence, not equality, is the contract: two IR identifiers share a
//! context under this binder exactly when they do under SWC's resolver, and
//! globals and top-level bindings get `unresolved_mark` / `top_level_mark`.
//! Stage A1 leaves contexts empty and runs SWC's resolver on the IR.

use oxc_ast::ast::{BindingIdentifier, IdentifierReference};
use swc_core::common::SyntaxContext;

/// Owned binding plan built from `oxc_semantic::Scoping`.
pub struct Binder {
  _private: (),
}

impl Binder {
  pub(crate) fn binding(&self, ident: &BindingIdentifier<'_>) -> SyntaxContext {
    let _ = ident;
    SyntaxContext::empty()
  }

  pub(crate) fn reference(&self, ident: &IdentifierReference<'_>) -> SyntaxContext {
    let _ = ident;
    SyntaxContext::empty()
  }
}
