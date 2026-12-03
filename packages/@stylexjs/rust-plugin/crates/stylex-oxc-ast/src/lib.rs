//! The oxc vocabulary the StyleX compiler core shares.
//!
//! The core ran on SWC's AST. It now runs on oxc's arena AST, and this crate
//! holds what SWC gave it and oxc does not:
//!
//! - [`Ctxt`]: SWC's `SyntaxContext` as a plain `u32`, carried on the node in
//!   its semantic id cell so arena clones keep it (see [`ctxt`]).
//! - [`Id`]: a binding's identity, name plus context.
//! - [`LineIndex`] and [`SourceFile`]: line lookup by byte offset, replacing
//!   SWC's `SourceMap`.
//! - [`clone`]: arena clones that keep contexts.
//! - [`print`]: printing a node to text for keys and fallbacks.
//!
//! The oxc crates are re-exported so the core names one dependency.

pub mod clone;
pub mod ctxt;
pub mod line_index;
pub mod ops;
pub mod print;
pub mod source;

#[cfg(feature = "testing")]
pub mod testing;

pub use clone::{CloneKeep, alloc_keep, clone_keep};
pub use ctxt::{
  Ctxt, CtxtCarrier, CtxtGen, Id, IdentLike, OwnedId, binding_from, binding_id, binding_of_id,
  owned_id, reference_id, reference_of_id, reference_to,
};
pub use line_index::LineIndex;
pub use source::{FileName, SourceFile};

pub use oxc_allocator as allocator;
pub use oxc_ast as oxc;
pub use oxc_ast::ast;
// `visit::Visit::alloc` is unsound (its result outlives its input); clippy.toml
// disallows it.
pub use oxc_ast_visit as visit;
pub use oxc_codegen as codegen;
pub use oxc_parser as parser;
pub use oxc_span as span;
pub use oxc_str as str;
pub use oxc_syntax as syntax;

/// An owned name: SWC's `Atom` where a name is computed or kept apart from
/// the AST (keys, namespace names, configured function names). Names read
/// straight off an identifier stay `oxc_str::Ident<'a>` (see [`Id`]).
pub type Atom = oxc_str::CompactStr;

/// The AST builder every factory takes.
pub use oxc_ast::builder::AstBuilder;

/// SWC's `DUMMY_SP`: a node the compiler made, with no position in the source.
pub const DUMMY_SP: oxc_span::Span = oxc_span::SPAN;

#[cfg(test)]
mod tests;
