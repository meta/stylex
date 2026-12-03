//! Where the producer and consumer walks have work: the StyleX sites.
//!
//! Those walks act only on calls whose callee is a StyleX binding or a member
//! of one (`process_declaration`). Their other hooks record class and
//! function names, which `Discover` already recorded for every authored
//! declaration (first one kept), or hold for `Discover` and `Finalize` only.
//! So a statement or expression that holds no reference to a StyleX binding
//! and none of the nodes the transform rewrote has nothing to do and is
//! skipped.
//!
//! An authored identifier sits at its name in the text, so every reference to
//! a binding starts at an occurrence of the binding's name not inside a longer
//! word; the sites are those occurrences (a superset) and every span the emit
//! log holds (the nodes rewritten so far, which may hold generated nodes). A
//! node is walked when its span covers an occurrence or meets a logged span.
//! A node with an empty span (a generated one) is always walked, an export of
//! a decorated class too (its decorators can precede the export). Only
//! statements and expressions that can hold much are looked up; a smaller
//! expression is cheaper walked. With an escaped identifier in the text
//! (`\u`), the atoms pass to run, a short text or dense occurrences, nothing
//! is skipped.

use stylex_oxc_ast::{
  ast::{Declaration, ExportDefaultDeclarationKind, Expression, Statement},
  span::{GetSpan, Span},
};

use crate::{EmitLog, StyleXTransform};

/// Below this many bytes of text the walks are short and finding the sites
/// costs about what skipping saves, so nothing is skipped.
const MIN_SITE_TEXT: usize = 1024;

/// With more than one name occurrence per this many bytes of text the walks
/// would skip little, so nothing is skipped.
const MAX_SITE_DENSITY: usize = 64;

/// Where a walk has work.
#[derive(Debug, Default)]
pub(crate) struct Sites {
  /// Sorted occurrences of the names in the text.
  names: Vec<u32>,
  /// The spans the emit log held (and the walk's own), merged into sorted
  /// disjoint ranges.
  logged: Vec<(u32, u32)>,
}

impl Sites {
  /// The occurrences of `names` in `text`, the spans `log` holds and `spans`.
  fn find<'n>(
    text: &str,
    names: impl Iterator<Item = &'n str>,
    log: &EmitLog,
    spans: impl Iterator<Item = Span>,
  ) -> Option<Sites> {
    if text.len() < MIN_SITE_TEXT || memchr::memmem::find(text.as_bytes(), b"\\u").is_some() {
      return None;
    }
    let mut names: Vec<&str> = names.collect();
    names.sort_unstable();
    names.dedup();
    let bytes = text.as_bytes();
    // A name's occurrence inside a longer word is no reference to it: an ASCII identifier
    // character right before or after it. Any other byte (punctuation, whitespace, or the
    // start of a non-ASCII character, which may be whitespace) keeps the occurrence.
    let word = |at: Option<&u8>| {
      at.is_some_and(|&byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$')
    };
    let mut sites = Sites::default();
    let sorted = names.len() <= 1;
    for name in names {
      if name.is_empty() {
        return None;
      }
      for at in memchr::memmem::find_iter(bytes, name) {
        if word(at.checked_sub(1).and_then(|before| bytes.get(before)))
          || word(bytes.get(at + name.len()))
        {
          continue;
        }
        sites.names.push(at as u32);
      }
      // Sites this dense leave little to skip.
      if sites.names.len() > bytes.len() / MAX_SITE_DENSITY {
        return None;
      }
    }
    if !sorted {
      sites.names.sort_unstable();
      sites.names.dedup();
    }
    sites.log(log, spans);
    Some(sites)
  }

  /// Takes in what `log` holds now, and `spans`.
  fn log(&mut self, log: &EmitLog, spans: impl Iterator<Item = Span>) {
    let mut ranges: Vec<(u32, u32)> = log
      .replaced_exprs
      .iter()
      .map(|(span, _)| *span)
      .chain(
        log
          .modified_exprs
          .iter()
          .chain(&log.modified_jsx_openings)
          .chain(&log.touched)
          .chain(&log.unlogged)
          .chain(&log.removed_statements)
          .copied(),
      )
      .chain(spans)
      // An empty span counts as its first byte.
      .map(|span| (span.start, span.end.max(span.start.saturating_add(1))))
      .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
      match merged.last_mut() {
        Some(last) if start <= last.1 => last.1 = last.1.max(end),
        _ => merged.push((start, end)),
      }
    }
    self.logged = merged;
  }

  /// Whether a walk skips the node at `span`: the span is not empty, covers
  /// no name and meets no logged span.
  #[inline]
  pub(crate) fn skips(&self, span: Span) -> bool {
    if span.end <= span.start {
      return false;
    }
    let first = self.names.partition_point(|&at| at < span.start);
    if self.names.get(first).is_some_and(|&at| at < span.end) {
      return false;
    }
    // The first logged range ending after the span starts meets it if it starts before the
    // span ends.
    let first = self.logged.partition_point(|&(_, end)| end <= span.start);
    !self
      .logged
      .get(first)
      .is_some_and(|&(start, _)| start < span.end)
  }

  /// [`Sites::skips`] for an expression of a kind that can hold much (functions, classes,
  /// JSX, literals with members, calls, templates); a smaller one is cheaper walked than
  /// looked up.
  #[inline]
  pub(crate) fn skips_expression(&self, expr: &Expression<'_>) -> bool {
    matches!(
      expr,
      Expression::ArrowFunctionExpression(_)
        | Expression::FunctionExpression(_)
        | Expression::ClassExpression(_)
        | Expression::JSXElement(_)
        | Expression::JSXFragment(_)
        | Expression::ObjectExpression(_)
        | Expression::ArrayExpression(_)
        | Expression::CallExpression(_)
        | Expression::NewExpression(_)
        | Expression::TemplateLiteral(_)
        | Expression::TaggedTemplateExpression(_)
        | Expression::ConditionalExpression(_)
    ) && self.skips(expr.span())
  }

  /// [`Sites::skips`] for a statement.
  #[inline]
  pub(crate) fn skips_statement(&self, statement: &Statement<'_>, span: Span) -> bool {
    self.skips(span) && !decorators_before(statement)
  }
}

/// Whether `stmt` is an export of a decorated class: its decorators may come
/// before `export`, outside the statement's span.
fn decorators_before(stmt: &Statement<'_>) -> bool {
  match stmt {
    Statement::ExportDeclaration(export) => matches!(
      &export.declaration,
      Declaration::ClassDeclaration(class) if !class.decorators.is_empty()
    ),
    Statement::ExportDefaultDeclaration(export) => matches!(
      &export.declaration,
      ExportDefaultDeclarationKind::ClassDeclaration(class) if !class.decorators.is_empty()
    ),
    _ => false,
  }
}

impl<'a> StyleXTransform<'a> {
  /// The sites for the producer walk (names of StyleX bindings), if it may
  /// skip anything.
  pub(crate) fn find_sites(&self) -> Option<Sites> {
    if !self.state.atom_imports.is_empty() {
      return None;
    }
    Sites::find(
      self.site_text?,
      self.state.stylex_binding_names(),
      &self.emit_log,
      std::iter::empty(),
    )
  }

  /// Takes in what the emit log holds now (the producers' rewrites).
  pub(crate) fn add_logged_sites(&mut self) {
    if let Some(mut sites) = self.sites.take() {
      sites.log(&self.emit_log, std::iter::empty());
      self.sites = Some(sites);
    }
  }

  /// Whether the walk skips `expr` (see [`Sites::skips_expression`]).
  #[inline]
  pub(crate) fn unsited(&self, expr: &Expression<'_>) -> bool {
    self
      .sites
      .as_ref()
      .is_some_and(|sites| sites.skips_expression(expr))
  }

  /// Whether the walk skips `statement` (see [`Sites::skips_statement`]).
  #[inline]
  pub(crate) fn unsited_statement(&self, statement: &Statement<'_>, span: Span) -> bool {
    self
      .sites
      .as_ref()
      .is_some_and(|sites| sites.skips_statement(statement, span))
  }
}
