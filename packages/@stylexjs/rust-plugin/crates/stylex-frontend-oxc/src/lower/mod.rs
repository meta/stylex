//! oxc AST -> IR lowering.
//!
//! File ownership (for parallel work):
//! - `expr.rs`, `stmt.rs`, `pat.rs`, `function.rs`, `class.rs`, `module.rs`,
//!   `lit.rs`: JavaScript.
//! - `ts.rs`: TypeScript types, declarations and expressions.
//! - `jsx.rs`: JSX.

use oxc_diagnostics::OxcDiagnostic;
use swc_core::common::{BytePos, SourceFile, Span, SyntaxContext};
use swc_core::ecma::ast as ir;

use crate::{Dialect, ParseError};

mod class;
mod expr;
mod function;
mod jsx;
mod lit;
mod module;
mod pat;
mod stmt;
mod ts;

pub(crate) type LResult<T> = Result<T, ParseError>;

pub(crate) struct Lowerer<'s> {
  /// Binding identity from `oxc_semantic` (stage A2). `None`: identifiers get
  /// `SyntaxContext::empty()` and the SWC resolver binds the IR (stage A1).
  pub(crate) binder: Option<&'s crate::bind::Binder>,
  pub(crate) source: &'s str,
  /// `file.start_pos.0`: added to every oxc offset.
  pub(crate) base: u32,
  pub(crate) dialect: Dialect,
}

impl<'s> Lowerer<'s> {
  pub(crate) fn new(file: &'s SourceFile, dialect: Dialect) -> Self {
    Self {
      binder: None,
      source: &file.src,
      base: file.start_pos.0,
      dialect,
    }
  }

  #[inline]
  pub(crate) fn span(&self, span: oxc_span::Span) -> Span {
    Span::new(
      BytePos(self.base + span.start),
      BytePos(self.base + span.end),
    )
  }

  #[inline]
  pub(crate) fn text(&self, span: oxc_span::Span) -> &'s str {
    &self.source[span.start as usize..span.end as usize]
  }

  /// Context for nodes that carry one but are not identifiers (blocks,
  /// functions, classes, calls): `SyntaxContext::empty()` before binding.
  #[inline]
  pub(crate) fn ctxt(&self) -> SyntaxContext {
    SyntaxContext::empty()
  }

  /// Context for a declared name.
  #[inline]
  pub(crate) fn binding_ctxt(&self, ident: &oxc_ast::ast::BindingIdentifier<'_>) -> SyntaxContext {
    self
      .binder
      .map_or_else(SyntaxContext::empty, |binder| binder.binding(ident))
  }

  /// Context for a referenced name.
  #[inline]
  pub(crate) fn reference_ctxt(
    &self,
    ident: &oxc_ast::ast::IdentifierReference<'_>,
  ) -> SyntaxContext {
    self
      .binder
      .map_or_else(SyntaxContext::empty, |binder| binder.reference(ident))
  }

  /// An error for a construct the IR (or this lowering) cannot represent.
  pub(crate) fn unsupported(&self, what: &str, span: oxc_span::Span) -> ParseError {
    ParseError {
      message: format!("Unsupported syntax: {what}"),
      start: span.start as usize,
      end: span.end as usize,
    }
  }

  pub(crate) fn lower_program(
    &mut self,
    program: &oxc_ast::ast::Program<'_>,
  ) -> LResult<ir::Module> {
    self.lower_module(program)
  }
}

pub(crate) fn parse_error(error: &OxcDiagnostic, len: usize) -> ParseError {
  let (start, end) = error
    .labels
    .first()
    .map(|label| (label.offset(), label.offset() + label.len()))
    .unwrap_or((0, 0));
  ParseError {
    message: error.message.to_string(),
    start: (start as usize).min(len),
    end: (end as usize).min(len),
  }
}
