//! oxc AST -> IR lowering.
//!
//! The IR is `swc_ecma_ast` as the SWC parser builds it: same node shapes,
//! spans, raw text and `Paren` nodes. Where oxc and SWC disagree on a span,
//! the lowering recomputes SWC's span from the token stream.
//!
//! Files:
//! - `expr.rs`, `stmt.rs`, `pat.rs`, `function.rs`, `class.rs`, `module.rs`,
//!   `lit.rs`: JavaScript.
//! - `ts.rs`: TypeScript types, declarations and expressions.
//! - `jsx.rs`: JSX.

use oxc_diagnostics::OxcDiagnostic;
use oxc_parser::{Kind, Token};
use swc_core::common::{BytePos, Span, SyntaxContext};
use swc_core::ecma::ast as ir;
use swc_core::ecma::atoms::{Atom, AtomStoreCell, Wtf8Atom, wtf8::Wtf8};

use crate::{Dialect, ParseError};

mod class;
mod expr;
mod flow_types;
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
  #[allow(dead_code)]
  pub(crate) dialect: Dialect,
  /// The lexer's tokens in source order. Used to find punctuation that the
  /// oxc AST does not keep (brackets, `...`, semicolons in class bodies).
  pub(crate) tokens: &'s [Token],
  /// End offsets of JSX attribute strings. A comment after one never trails
  /// it in SWC.
  pub(crate) jsx_string_ends: std::cell::RefCell<rustc_hash::FxHashSet<u32>>,
  /// Atoms for this file, as SWC's lexer keeps them: a local store avoids the
  /// thread-local global store and its larger table.
  pub(crate) atoms: AtomStoreCell,
  /// Refuse `a < b > (c)`, which Flow reads as a call with type arguments.
  pub(crate) flow_guard: bool,
  /// Flow input rewritten as JavaScript (`crate::flow`): the original text,
  /// the offset map back to it and the facts the rewrite removed.
  pub(crate) flow: Option<FlowInput<'s>>,
  /// Flow casts already put in the IR (by index in `FlowFacts::casts`).
  pub(crate) flow_casts_done: Vec<bool>,
}

/// What the lowering of rewritten Flow input needs besides the text oxc
/// parsed.
#[derive(Clone, Copy)]
pub(crate) struct FlowInput<'s> {
  pub(crate) original: &'s str,
  pub(crate) map: Option<&'s crate::flow::OffsetMap>,
  pub(crate) facts: &'s crate::flow::FlowFacts,
}

impl<'s> Lowerer<'s> {
  /// `source` is the text oxc parsed; `base` maps its offsets to `BytePos`.
  pub(crate) fn new(source: &'s str, base: u32, dialect: Dialect, tokens: &'s [Token]) -> Self {
    Self {
      binder: None,
      source,
      base,
      dialect,
      tokens,
      jsx_string_ends: std::cell::RefCell::default(),
      atoms: AtomStoreCell::default(),
      flow_guard: false,
      flow: None,
      flow_casts_done: Vec::new(),
    }
  }

  /// A lowerer that reads binding identity from `binder` (stage A2).
  #[allow(dead_code)]
  pub(crate) fn with_binder(
    source: &'s str,
    base: u32,
    dialect: Dialect,
    tokens: &'s [Token],
    binder: &'s crate::bind::Binder,
  ) -> Self {
    Self {
      binder: Some(binder),
      ..Self::new(source, base, dialect, tokens)
    }
  }

  #[inline]
  pub(crate) fn span(&self, span: oxc_span::Span) -> Span {
    self.span_of(span.start, span.end)
  }

  /// An IR span from two oxc offsets. For rewritten Flow input, a node
  /// that SWC spans over blanked type syntax (an annotation after a binding,
  /// a cast after an expression, type parameters before an arrow) gets that
  /// span (`FlowFacts::adjust`).
  #[inline]
  pub(crate) fn span_of(&self, start: u32, end: u32) -> Span {
    let (mut start, mut end) = (self.original_offset(start), self.original_offset(end));
    if let Some(flow) = self.flow {
      (start, end) = flow.facts.adjust(start, end);
    }
    Span::new(BytePos(self.base + start), BytePos(self.base + end))
  }

  /// The span of an identifier or a private name: never adjusted for Flow
  /// syntax around it (SWC spans the name alone).
  #[inline]
  pub(crate) fn span_exact(&self, span: oxc_span::Span) -> Span {
    let start = self.original_offset(span.start);
    let mut end = self.original_offset(span.end);
    if let Some(flow) = self.flow {
      end = flow.facts.name_end(start, end);
    }
    Span::new(BytePos(self.base + start), BytePos(self.base + end))
  }

  /// The offset in the original text of an offset in the text oxc parsed.
  /// They differ only after a rewritten Flow hook (`crate::flow`).
  #[inline]
  pub(crate) fn original_offset(&self, offset: u32) -> u32 {
    match self.flow.and_then(|flow| flow.map) {
      Some(map) => map.original(offset),
      None => offset,
    }
  }

  /// An IR span from two offsets in the original text.
  #[inline]
  pub(crate) fn original_span(&self, range: &std::ops::Range<u32>) -> Span {
    Span::new(
      BytePos(self.base + range.start),
      BytePos(self.base + range.end),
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

  /// Context for an IR identifier lowered from an oxc node that is not a
  /// `BindingIdentifier` or `IdentifierReference` (JSX element names, export
  /// aliases, type predicate names, ...): see `Binder::name`.
  #[inline]
  pub(crate) fn name_ctxt(&self, span: oxc_span::Span) -> SyntaxContext {
    self
      .binder
      .map_or_else(SyntaxContext::empty, |binder| binder.name(span))
  }

  /// `BlockStmt.ctxt` for a block statement (also catch and loop bodies).
  #[inline]
  pub(crate) fn block_ctxt(&self, block: &oxc_ast::ast::BlockStatement<'_>) -> SyntaxContext {
    self
      .binder
      .map_or_else(SyntaxContext::empty, |binder| binder.block(block))
  }

  /// `Function.ctxt`, or `Constructor.ctxt` for a constructor's function.
  #[inline]
  pub(crate) fn function_ctxt(&self, function: &oxc_ast::ast::Function<'_>) -> SyntaxContext {
    self
      .binder
      .map_or_else(SyntaxContext::empty, |binder| binder.function(function))
  }

  /// `ArrowExpr.ctxt`.
  #[inline]
  pub(crate) fn arrow_ctxt(
    &self,
    arrow: &oxc_ast::ast::ArrowFunctionExpression<'_>,
  ) -> SyntaxContext {
    self
      .binder
      .map_or_else(SyntaxContext::empty, |binder| binder.arrow(arrow))
  }

  /// `SwitchStmt.body_ctxt`.
  #[inline]
  pub(crate) fn switch_body_ctxt(
    &self,
    switch: &oxc_ast::ast::SwitchStatement<'_>,
  ) -> SyntaxContext {
    self
      .binder
      .map_or_else(SyntaxContext::empty, |binder| binder.switch_body(switch))
  }

  /// `BlockStmt.ctxt` of the IR `StaticBlock.body`.
  #[inline]
  pub(crate) fn static_block_ctxt(&self, block: &oxc_ast::ast::StaticBlock<'_>) -> SyntaxContext {
    self
      .binder
      .map_or_else(SyntaxContext::empty, |binder| binder.static_block(block))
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

  // Identifiers.

  pub(crate) fn atom(&self, s: &str) -> Atom {
    self.atoms.atom(s)
  }

  /// A `Wtf8Atom` from oxc's canonical WTF-8 bytes. Lone surrogates survive.
  pub(crate) fn wtf8_atom(&self, value: &oxc_str::JSStr<'_>) -> Wtf8Atom {
    // Without lone surrogates the bytes are UTF-8 and need no validation.
    if let Some(text) = value.as_str() {
      return self.atoms.wtf8_atom(Wtf8::from_str(text));
    }
    match Wtf8::from_bytes(value.as_bytes()) {
      Ok(wtf8) => self.atoms.wtf8_atom(wtf8),
      Err(bytes) => self
        .atoms
        .wtf8_atom(Wtf8::from_str(&String::from_utf8_lossy(bytes))),
    }
  }

  pub(crate) fn ident_binding(&self, id: &oxc_ast::ast::BindingIdentifier<'_>) -> ir::Ident {
    ir::Ident {
      span: self.span_exact(id.span),
      ctxt: self.binding_ctxt(id),
      sym: self.atom(id.name.as_str()),
      optional: false,
    }
  }

  pub(crate) fn ident_ref(&self, id: &oxc_ast::ast::IdentifierReference<'_>) -> ir::Ident {
    ir::Ident {
      span: self.span_exact(id.span),
      ctxt: self.reference_ctxt(id),
      sym: self.atom(id.name.as_str()),
      optional: false,
    }
  }

  /// An identifier that is neither a binding nor a reference (labels,
  /// property names that the IR keeps as `Ident`, JSX element names, export
  /// aliases, `this` in type positions). The binder gives the ones SWC's
  /// resolver touches their context (`Binder::name`); the rest stay empty.
  pub(crate) fn ident_plain(&self, span: oxc_span::Span, name: &str) -> ir::Ident {
    ir::Ident {
      span: self.span_exact(span),
      ctxt: self.name_ctxt(span),
      sym: self.atom(name),
      optional: false,
    }
  }

  pub(crate) fn ident_name(&self, id: &oxc_ast::ast::IdentifierName<'_>) -> ir::IdentName {
    ir::IdentName {
      span: self.span_exact(id.span),
      sym: self.atom(id.name.as_str()),
    }
  }

  // Tokens.

  /// Index of the first token that starts at or after `pos`.
  pub(crate) fn token_index_at(&self, pos: u32) -> usize {
    self.tokens.partition_point(|t| t.start() < pos)
  }

  /// The first token that starts at or after `pos`.
  pub(crate) fn token_after(&self, pos: u32) -> Option<&'s Token> {
    self.tokens.get(self.token_index_at(pos))
  }

  /// The last token that ends at or before `pos`.
  pub(crate) fn token_before(&self, pos: u32) -> Option<&'s Token> {
    let index = self.tokens.partition_point(|t| t.end() <= pos);
    index.checked_sub(1).and_then(|i| self.tokens.get(i))
  }

  pub(crate) fn token_text(&self, token: &Token) -> &'s str {
    &self.source[token.start() as usize..token.end() as usize]
  }

  /// The span of the token `text` that is the first token at or after `pos`.
  pub(crate) fn expect_token_after(
    &self,
    pos: u32,
    text: &str,
    context: oxc_span::Span,
  ) -> LResult<oxc_span::Span> {
    match self.token_after(pos) {
      Some(token) if self.token_text(token).starts_with(text) => Ok(oxc_span::Span::new(
        token.start(),
        token.start() + text.len() as u32,
      )),
      _ => Err(self.unsupported(&format!("expected `{text}`"), context)),
    }
  }

  /// The span of the token `text` that is the last token ending at or
  /// before `pos`.
  pub(crate) fn expect_token_before(
    &self,
    pos: u32,
    text: &str,
    context: oxc_span::Span,
  ) -> LResult<oxc_span::Span> {
    match self.token_before(pos) {
      Some(token) if self.token_text(token).ends_with(text) => Ok(oxc_span::Span::new(
        token.end() - text.len() as u32,
        token.end(),
      )),
      _ => Err(self.unsupported(&format!("expected `{text}`"), context)),
    }
  }

  /// Finds the first token with text `text` in `[from, to)`.
  pub(crate) fn find_token(&self, from: u32, to: u32, text: &str) -> Option<oxc_span::Span> {
    let mut index = self.token_index_at(from);
    while let Some(token) = self.tokens.get(index) {
      if token.start() >= to {
        break;
      }
      if self.token_text(token) == text {
        return Some(token.span());
      }
      index += 1;
    }
    None
  }

  /// Whether the token at `pos` is `kind`.
  #[allow(dead_code)]
  pub(crate) fn token_kind_at(&self, pos: u32) -> Option<Kind> {
    self
      .token_after(pos)
      .filter(|t| t.start() == pos)
      .map(Token::kind)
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
