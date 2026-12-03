//! A stand-in for the transform's state manager, for testing the diagnostics in isolation.
//!
//! Each state leaks its own arena, so the modules it memoizes are `'static`.
//! Replacing the memoized module drops the key span index built from it.

use std::{cell::OnceCell, sync::Arc};

use stylex_oxc_ast::{SourceFile, allocator::Allocator, ast::Program, testing::test_allocator};

use crate::{memo::DiagnosticMemo, state::DiagnosticState};
use stylex_state_index::key_span_index::KeySpanIndex;

pub(crate) struct StateDouble {
  allocator: &'static Allocator,
  filename: String,
  seen_module: Option<&'static Program<'static>>,
  seen_source_file: Option<Arc<SourceFile>>,
  input_source: Option<String>,
  /// False by default, because `useRealFileForSource` defaults to on.
  disk_reads_off: bool,
  key_span_index: OnceCell<KeySpanIndex>,
  memo: DiagnosticMemo,
  /// Drops the module as soon as it is stored, like a state that failed to memoize it.
  forgets_the_module: bool,
}

impl Default for StateDouble {
  fn default() -> Self {
    Self {
      allocator: test_allocator(),
      filename: String::new(),
      seen_module: None,
      seen_source_file: None,
      input_source: None,
      disk_reads_off: false,
      key_span_index: OnceCell::new(),
      memo: DiagnosticMemo::default(),
      forgets_the_module: false,
    }
  }
}

impl StateDouble {
  /// A state that names `filename` as the file being transformed.
  pub(crate) fn for_file(filename: impl Into<String>) -> Self {
    Self {
      filename: filename.into(),
      ..Self::default()
    }
  }

  /// The same state, holding the text the compiler was given for the file.
  pub(crate) fn with_input_source(self, source: impl Into<String>) -> Self {
    Self {
      input_source: Some(source.into()),
      ..self
    }
  }

  /// The same state with `useRealFileForSource` off, so the frame opens no file.
  pub(crate) fn with_disk_reads_off(self) -> Self {
    Self {
      disk_reads_off: true,
      ..self
    }
  }

  /// A state that never remembers the module it was given.
  pub(crate) fn forgetful() -> Self {
    Self {
      forgets_the_module: true,
      ..Self::default()
    }
  }
}

impl DiagnosticState<'static> for StateDouble {
  fn allocator(&self) -> &'static Allocator {
    self.allocator
  }

  fn get_filename(&self) -> &str {
    &self.filename
  }

  fn get_seen_module_source_code(&self) -> Option<(&'static Program<'static>, Option<&str>)> {
    Some((
      self.seen_module?,
      self.seen_source_file.as_ref().map(|file| &*file.src),
    ))
  }

  fn set_seen_module_source_code(
    &mut self,
    module: &'static Program<'static>,
    source_file: Option<Arc<SourceFile>>,
  ) {
    if self.forgets_the_module {
      return;
    }

    self.seen_module = Some(module);
    self.seen_source_file = source_file;
    // Built from the module above, so a new module invalidates it.
    self.key_span_index = OnceCell::new();
  }

  fn input_source_text(&self) -> Option<&str> {
    self.input_source.as_deref()
  }

  fn reads_source_from_disk(&self) -> bool {
    !self.disk_reads_off
  }

  fn key_span_index(&self) -> Option<&KeySpanIndex> {
    let module = self.seen_module?;

    Some(
      self
        .key_span_index
        .get_or_init(|| KeySpanIndex::build(module)),
    )
  }

  fn diagnostic_memo(&self) -> &DiagnosticMemo {
    &self.memo
  }

  fn diagnostic_memo_mut(&mut self) -> &mut DiagnosticMemo {
    &mut self.memo
  }
}
