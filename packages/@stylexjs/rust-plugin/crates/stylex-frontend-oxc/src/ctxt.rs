//! Binding contexts as plain numbers.
//!
//! A `Ctxt` plays the role of SWC's `SyntaxContext` for the oxc binder: two
//! identifiers refer to the same binding exactly when their names and
//! contexts are equal. Only equality is meaningful. Three values are fixed:
//!
//! - [`Ctxt::EMPTY`]: no context (labels, property names, generated code);
//! - [`Ctxt::UNRESOLVED`]: a reference with no declaration in the file (a
//!   global), and enum member names;
//! - [`Ctxt::TOP_LEVEL`]: a binding of the program's top-level scope.
//!
//! Every other scope gets a fresh number from a [`CtxtCounter`].

/// A binding context: see the module docs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ctxt(pub u32);

impl Ctxt {
  pub const EMPTY: Ctxt = Ctxt(0);
  pub const UNRESOLVED: Ctxt = Ctxt(1);
  pub const TOP_LEVEL: Ctxt = Ctxt(2);
  /// The first value a counter hands out.
  pub const FIRST_FRESH: u32 = 3;

  #[inline]
  pub fn is_empty(self) -> bool {
    self == Ctxt::EMPTY
  }

  #[inline]
  pub fn as_u32(self) -> u32 {
    self.0
  }
}

/// Hands out fresh contexts, starting after the fixed ones.
#[derive(Clone, Debug)]
pub struct CtxtCounter {
  next: u32,
}

impl Default for CtxtCounter {
  fn default() -> Self {
    Self {
      next: Ctxt::FIRST_FRESH,
    }
  }
}

impl CtxtCounter {
  /// A counter that continues after `last` (to give generated identifiers
  /// contexts no binder context uses).
  pub fn after(last: Ctxt) -> Self {
    Self {
      next: last.0.max(Ctxt::FIRST_FRESH - 1) + 1,
    }
  }

  pub fn fresh(&mut self) -> Ctxt {
    let ctxt = Ctxt(self.next);
    self.next += 1;
    ctxt
  }

  /// One past the largest context handed out so far.
  pub fn end(&self) -> u32 {
    self.next
  }
}
