//! Binding contexts: SWC's `SyntaxContext` as a plain number on the node.
//!
//! SWC's resolver gives every identifier a context, and the core tells two
//! bindings with one name apart by `(name, context)`. The core only compares
//! contexts for equality, and treats the empty and unresolved contexts
//! specially, so a context is a number here.
//!
//! # Where a context lives
//!
//! On the node, in its semantic id cell, so a node keeps its context when it
//! is cloned with [`crate::clone_keep`] (oxc's `clone_in_with_semantic_ids`)
//! or moved:
//!
//! | node | cell |
//! | --- | --- |
//! | `IdentifierReference` | `reference_id` |
//! | `BindingIdentifier` | `symbol_id` |
//! | `ArrowFunctionExpression`, `Function`, `BlockStatement` | `scope_id` |
//!
//! The cell holds the context's number (`ReferenceId::new(ctxt)`); an empty
//! cell is [`Ctxt::EMPTY`]. The binder writes them; nothing else may run
//! `oxc_semantic` over a program the core reads, because it would overwrite
//! the cells with its own ids. A plain `clone_in` empties the cells, so code
//! that must keep identity clones with [`crate::clone_keep`].

use oxc_ast::ast::{
  ArrowFunctionExpression, BindingIdentifier, BlockStatement, Function, IdentifierReference,
};
use oxc_str::Ident;
use oxc_syntax::{reference::ReferenceId, scope::ScopeId, symbol::SymbolId};

/// SWC's `SyntaxContext`, as a number. Only equality is meaningful.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ctxt(pub u32);

impl Ctxt {
  /// `SyntaxContext::empty()`: generated names, and names SWC leaves alone.
  pub const EMPTY: Ctxt = Ctxt(0);
  /// The context of references that resolve to no binding (`unresolved_mark`).
  pub const UNRESOLVED: Ctxt = Ctxt(1);
  /// The context of top-level bindings (`top_level_mark`).
  pub const TOP_LEVEL: Ctxt = Ctxt(2);
  /// The first number a binder or a transform may give out for a fresh scope.
  pub const FIRST_FRESH: u32 = 3;

  /// `SyntaxContext::from_u32`.
  #[inline]
  pub const fn from_u32(value: u32) -> Self {
    Ctxt(value)
  }

  #[inline]
  pub const fn as_u32(self) -> u32 {
    self.0
  }

  /// `SyntaxContext::empty() == ctxt`.
  #[inline]
  pub const fn is_empty(self) -> bool {
    self.0 == 0
  }

  #[inline]
  fn from_index(index: usize) -> Self {
    Ctxt(index as u32)
  }
}

/// A binding's identity: SWC's `Id`, `(sym, ctxt)`.
pub type Id<'a> = (Ident<'a>, Ctxt);

/// A binding's identity with its name owned, for tables that outlive the
/// arena or must be `'static` (thread-local budgets).
pub type OwnedId = (oxc_str::CompactStr, Ctxt);

/// The owned form of `id`.
#[inline]
pub fn owned_id(id: &Id<'_>) -> OwnedId {
  (oxc_str::CompactStr::from(id.0.as_str()), id.1)
}

/// Gives out fresh contexts, as SWC's `Mark::new()` did for the core.
#[derive(Clone, Debug)]
pub struct CtxtGen {
  next: u32,
}

impl Default for CtxtGen {
  fn default() -> Self {
    Self {
      next: 1 << 30, // Far above anything a binder gives out for one file.
    }
  }
}

impl CtxtGen {
  /// A generator that starts after every context `used` reaches.
  pub fn after(used: u32) -> Self {
    Self {
      next: used.max(Ctxt::FIRST_FRESH),
    }
  }

  /// A context no other node of the program has.
  pub fn fresh(&mut self) -> Ctxt {
    let ctxt = Ctxt(self.next);
    self.next += 1;
    ctxt
  }
}

/// A node that carries a context in its semantic id cell.
pub trait CtxtCarrier {
  /// The node's context; [`Ctxt::EMPTY`] when none was written.
  fn ctxt(&self) -> Ctxt;
  /// Writes the node's context.
  fn set_ctxt(&self, ctxt: Ctxt);
}

impl CtxtCarrier for IdentifierReference<'_> {
  #[inline]
  fn ctxt(&self) -> Ctxt {
    self
      .reference_id
      .get()
      .map_or(Ctxt::EMPTY, |id| Ctxt::from_index(id.index()))
  }

  #[inline]
  fn set_ctxt(&self, ctxt: Ctxt) {
    self.reference_id.set(match ctxt.is_empty() {
      true => None,
      false => Some(ReferenceId::new(ctxt.0 as usize)),
    });
  }
}

impl CtxtCarrier for BindingIdentifier<'_> {
  #[inline]
  fn ctxt(&self) -> Ctxt {
    self
      .symbol_id
      .get()
      .map_or(Ctxt::EMPTY, |id| Ctxt::from_index(id.index()))
  }

  #[inline]
  fn set_ctxt(&self, ctxt: Ctxt) {
    self.symbol_id.set(match ctxt.is_empty() {
      true => None,
      false => Some(SymbolId::new(ctxt.0 as usize)),
    });
  }
}

macro_rules! scope_carrier {
  ($($node:ident),*) => {
    $(
      impl CtxtCarrier for $node<'_> {
        #[inline]
        fn ctxt(&self) -> Ctxt {
          self
            .scope_id
            .get()
            .map_or(Ctxt::EMPTY, |id| Ctxt::from_index(id.index()))
        }

        #[inline]
        fn set_ctxt(&self, ctxt: Ctxt) {
          self.scope_id.set(match ctxt.is_empty() {
            true => None,
            false => Some(ScopeId::new(ctxt.0 as usize)),
          });
        }
      }
    )*
  };
}

scope_carrier!(ArrowFunctionExpression, Function, BlockStatement);

/// The identity of a referenced name.
#[inline]
pub fn reference_id<'a>(ident: &IdentifierReference<'a>) -> Id<'a> {
  (ident.name, ident.ctxt())
}

/// The identity of a declared name.
#[inline]
pub fn binding_id<'a>(ident: &BindingIdentifier<'a>) -> Id<'a> {
  (ident.name, ident.ctxt())
}

/// Whether `span` is SWC's `DUMMY_SP` (`lo == hi == 0`): a node the compiler
/// made. A real node can start at offset 0 in oxc, but never with zero width.
#[inline]
pub fn is_dummy(span: oxc_span::Span) -> bool {
  span.start == 0 && span.end == 0
}

/// An identifier the core reads as SWC's `Ident`: a reference, a binding, or a bare identity.
/// SWC used one type for all three; oxc has two node types, so code that took `&Ident` takes
/// `&impl IdentLike<'a>`.
pub trait IdentLike<'a> {
  /// SWC's `Ident::to_id`.
  fn to_id(&self) -> Id<'a>;
  /// SWC's `Ident::sym`.
  fn sym(&self) -> Ident<'a>;
  /// The node's span; a bare identity has none.
  fn ident_span(&self) -> oxc_span::Span;
}

impl<'a> IdentLike<'a> for IdentifierReference<'a> {
  #[inline]
  fn to_id(&self) -> Id<'a> {
    reference_id(self)
  }

  #[inline]
  fn sym(&self) -> Ident<'a> {
    self.name
  }

  #[inline]
  fn ident_span(&self) -> oxc_span::Span {
    self.span
  }
}

impl<'a> IdentLike<'a> for BindingIdentifier<'a> {
  #[inline]
  fn to_id(&self) -> Id<'a> {
    binding_id(self)
  }

  #[inline]
  fn sym(&self) -> Ident<'a> {
    self.name
  }

  #[inline]
  fn ident_span(&self) -> oxc_span::Span {
    self.span
  }
}

impl<'a> IdentLike<'a> for Id<'a> {
  #[inline]
  fn to_id(&self) -> Id<'a> {
    *self
  }

  #[inline]
  fn sym(&self) -> Ident<'a> {
    self.0
  }

  #[inline]
  fn ident_span(&self) -> oxc_span::Span {
    oxc_span::SPAN
  }
}

impl<'a, T: IdentLike<'a> + ?Sized> IdentLike<'a> for &T {
  #[inline]
  fn to_id(&self) -> Id<'a> {
    (**self).to_id()
  }

  #[inline]
  fn sym(&self) -> Ident<'a> {
    (**self).sym()
  }

  #[inline]
  fn ident_span(&self) -> oxc_span::Span {
    (**self).ident_span()
  }
}

/// A reference to `binding`'s name with its context: SWC's `Ident` used as an expression.
pub fn reference_to<'a>(
  b: &oxc_ast::builder::AstBuilder<'a>,
  binding: &BindingIdentifier<'a>,
) -> IdentifierReference<'a> {
  let reference = IdentifierReference::new(binding.span, binding.name, b);
  reference.set_ctxt(binding.ctxt());
  reference
}

/// A binding of `reference`'s name with its context: SWC's `Ident` used as a binding.
pub fn binding_from<'a>(
  b: &oxc_ast::builder::AstBuilder<'a>,
  reference: &IdentifierReference<'a>,
) -> BindingIdentifier<'a> {
  let binding = BindingIdentifier::new(reference.span, reference.name, b);
  binding.set_ctxt(reference.ctxt());
  binding
}

/// A reference to the identity `id`, spanless: SWC's `Ident::from(id)`.
pub fn reference_of_id<'a>(
  b: &oxc_ast::builder::AstBuilder<'a>,
  id: Id<'a>,
) -> IdentifierReference<'a> {
  let reference = IdentifierReference::new(oxc_span::SPAN, id.0, b);
  reference.set_ctxt(id.1);
  reference
}

/// A binding of the identity `id`, spanless.
pub fn binding_of_id<'a>(
  b: &oxc_ast::builder::AstBuilder<'a>,
  id: Id<'a>,
) -> BindingIdentifier<'a> {
  let binding = BindingIdentifier::new(oxc_span::SPAN, id.0, b);
  binding.set_ctxt(id.1);
  binding
}
