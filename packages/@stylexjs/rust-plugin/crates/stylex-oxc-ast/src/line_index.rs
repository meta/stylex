//! Lines by byte offset, replacing SWC's `SourceMap::lookup_char_pos(..).line`.

/// The start offset of every line of a text. Lines end at `\n`, as SWC's
/// `SourceFile` splits them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineIndex {
  starts: Vec<u32>,
}

impl LineIndex {
  pub fn new(text: &str) -> Self {
    let mut starts = Vec::with_capacity(text.len() / 32 + 1);
    starts.push(0);
    starts.extend(
      text
        .bytes()
        .enumerate()
        .filter(|(_, byte)| *byte == b'\n')
        .map(|(offset, _)| offset as u32 + 1),
    );
    Self { starts }
  }

  /// The 1-based line holding byte `offset` (SWC's `Loc::line`).
  pub fn line(&self, offset: u32) -> usize {
    match self.starts.binary_search(&offset) {
      Ok(index) => index + 1,
      Err(index) => index,
    }
  }

  /// The 1-based line and the 0-based byte column of `offset`.
  pub fn line_col(&self, offset: u32) -> (usize, u32) {
    let line = self.line(offset);
    (line, offset - self.starts[line - 1])
  }

  /// The byte offset where 1-based `line` starts, if the text has it.
  pub fn line_start(&self, line: usize) -> Option<u32> {
    line
      .checked_sub(1)
      .and_then(|index| self.starts.get(index))
      .copied()
  }

  /// How many lines the text has.
  pub fn len(&self) -> usize {
    self.starts.len()
  }

  pub fn is_empty(&self) -> bool {
    self.starts.is_empty()
  }
}
