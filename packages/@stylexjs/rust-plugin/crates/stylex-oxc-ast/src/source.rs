//! A source file the compiler read: its name, text and line index. Replaces
//! SWC's `SourceFile` and `FileName` for what the core asks of them.

use std::{
  path::PathBuf,
  sync::{Arc, OnceLock},
};

use crate::line_index::LineIndex;

/// SWC's `FileName`, for the forms the core distinguishes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FileName {
  /// A file on disk.
  Real(PathBuf),
  /// A name the host gave that is not known to be a path.
  Custom(String),
  /// No name.
  Anon,
}

impl FileName {
  /// The path, for a real file.
  pub fn as_real(&self) -> Option<&PathBuf> {
    match self {
      FileName::Real(path) => Some(path),
      _ => None,
    }
  }
}

impl std::fmt::Display for FileName {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      FileName::Real(path) => write!(f, "{}", path.display()),
      FileName::Custom(name) => write!(f, "{name}"),
      FileName::Anon => write!(f, "<anon>"),
    }
  }
}

/// A source text with its name and lines. Offsets are oxc's: 0-based bytes.
#[derive(Debug)]
pub struct SourceFile {
  pub name: FileName,
  pub src: Arc<str>,
  /// Built on first use: most transforms never ask for a line.
  lines: OnceLock<LineIndex>,
}

impl SourceFile {
  pub fn new(name: FileName, src: impl Into<Arc<str>>) -> Arc<Self> {
    Arc::new(Self {
      name,
      src: src.into(),
      lines: OnceLock::new(),
    })
  }

  /// The text's line index.
  pub fn lines(&self) -> &LineIndex {
    self.lines.get_or_init(|| LineIndex::new(&self.src))
  }

  /// The 1-based line of byte `offset`.
  pub fn line_of(&self, offset: u32) -> usize {
    self.lines().line(offset)
  }

  /// The text of `span`, if it lies on character boundaries of the source.
  pub fn text(&self, span: oxc_span::Span) -> Option<&str> {
    self.src.get(span.start as usize..span.end as usize)
  }
}
