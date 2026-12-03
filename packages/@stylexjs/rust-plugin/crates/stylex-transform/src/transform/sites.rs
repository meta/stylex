//! Where the producer and consumer walks have work: the StyleX sites.
//!
//! In those cycles the walks act only on calls whose callee is a StyleX
//! binding or a member of one (`process_declaration`). Their other hooks
//! record class and function names, which `Discover` already recorded for
//! every authored declaration (first one kept), or hold for `Discover` and
//! `Finalize` only. So a statement or expression that holds no reference to a
//! StyleX binding and none of the nodes `Discover` rewrote has nothing to do
//! and is skipped.
//!
//! An authored identifier sits at its name in the text, so every reference to
//! a StyleX binding starts at an occurrence of the binding's name; the sites
//! are those occurrences (a superset) and the starts of every span the emit
//! log holds (the nodes `Discover` and the producers rewrote, which may hold
//! generated calls). A node is walked when its span covers a site. A node
//! with an empty span (a generated one) is always walked. With an escaped
//! identifier in the text (`\u`), or the atoms pass to run, nothing is
//! skipped.

use stylex_oxc_ast::span::Span;

use crate::StyleXTransform;

/// Below this many bytes of text the walks are short and finding the sites
/// costs about what skipping saves, so nothing is skipped.
const MIN_SITE_TEXT: usize = 1024;

/// Where the producer and consumer walks have work.
#[derive(Debug, Default)]
pub(crate) struct Sites {
  /// Sorted occurrences of StyleX binding names in the text.
  names: Vec<u32>,
  /// The spans the emit log holds, merged into sorted disjoint ranges.
  logged: Vec<(u32, u32)>,
}

impl<'a> StyleXTransform<'a> {
  /// The sites for the producer walk, if it may skip anything.
  pub(crate) fn find_sites(&self) -> Option<Sites> {
    let text = self.site_text?;
    if text.len() < MIN_SITE_TEXT
      || memchr::memmem::find(text.as_bytes(), b"\\u").is_some()
      || !self.state.atom_imports.is_empty()
    {
      return None;
    }
    let mut names: Vec<&str> = self.state.stylex_binding_names().collect();
    names.sort_unstable();
    names.dedup();
    let mut sites = Sites::default();
    for name in names {
      if name.is_empty() {
        return None;
      }
      sites
        .names
        .extend(memchr::memmem::find_iter(text.as_bytes(), name).map(|at| at as u32));
    }
    sites.names.sort_unstable();
    sites.names.dedup();
    self.log_sites(&mut sites);
    Some(sites)
  }

  /// Takes in what the emit log holds now (the producers' rewrites).
  pub(crate) fn add_logged_sites(&mut self) {
    if let Some(mut sites) = self.sites.take() {
      self.log_sites(&mut sites);
      self.sites = Some(sites);
    }
  }

  fn log_sites(&self, sites: &mut Sites) {
    let log = &self.emit_log;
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
      // An empty span counts as its first byte.
      .map(|span| (span.start, span.end.max(span.start + 1)))
      .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
      match merged.last_mut() {
        Some(last) if start <= last.1 => last.1 = last.1.max(end),
        _ => merged.push((start, end)),
      }
    }
    sites.logged = merged;
  }

  /// Whether the walk skips the node at `span`: sites are known, the span is
  /// not empty, covers no name and meets no logged span.
  #[inline]
  pub(crate) fn unsited(&self, span: Span) -> bool {
    let Some(sites) = &self.sites else {
      return false;
    };
    if span.end <= span.start {
      return false;
    }
    let first = sites.names.partition_point(|&at| at < span.start);
    if sites.names.get(first).is_some_and(|&at| at < span.end) {
      return false;
    }
    // The first logged range ending after the span starts meets it if it starts before the
    // span ends.
    let first = sites.logged.partition_point(|&(_, end)| end <= span.start);
    !sites
      .logged
      .get(first)
      .is_some_and(|&(start, _)| start < span.end)
  }
}
