//! Line and column of a byte offset, with SWC's `SourceMap::lookup_char_pos`
//! rules: lines break after `\n`, `\r\n` and a lone `\r` (not U+2028 or
//! U+2029), and the end of a file that ends with a line break is on its last
//! line; lines count from 1; `column` counts UTF-16 code units from the
//! line start (SWC's `CharPos`); `column_display` counts terminal columns (a tab is 4, a wide
//! character 2, a control or zero-width character 0).

/// Line starts and the characters that are not one byte or one column wide.
#[derive(Clone, Debug, Default)]
pub struct LineIndex {
  /// Byte offset of each line's first character (the first is 0).
  line_starts: Vec<u32>,
  /// Offset of each multi-byte character and the bytes it and every
  /// multi-byte character before it have beyond their UTF-16 units.
  multi_byte: Vec<(u32, u32)>,
  /// Offset and display width of each character whose width is not 1.
  non_narrow: Vec<(u32, u8)>,
}

/// A position as `LineIndex::location` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
  /// 1-based line.
  pub line: usize,
  /// 0-based column in UTF-16 code units.
  pub column: usize,
  /// 0-based column in display width.
  pub column_display: usize,
}

impl LineIndex {
  pub fn new(source: &str) -> Self {
    let mut index = Self {
      line_starts: vec![0],
      ..Self::default()
    };
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
      let byte = bytes[i];
      let mut len = 1;
      if byte < 32 {
        match byte {
          b'\r' => {
            if bytes.get(i + 1) == Some(&b'\n') {
              index.line_starts.push(i as u32 + 2);
              i += 2;
              continue;
            }
            index.line_starts.push(i as u32 + 1);
          },
          b'\n' => index.line_starts.push(i as u32 + 1),
          b'\t' => index.non_narrow.push((i as u32, 4)),
          _ => index.non_narrow.push((i as u32, 0)),
        }
      } else if byte >= 127 {
        let c = source[i..].chars().next().expect("a character");
        len = c.len_utf8();
        if len > 1 {
          let before = index.multi_byte.last().map_or(0, |(_, extra)| *extra);
          // SWC's `byte_to_char_diff`: UTF-8 bytes past the UTF-16 units.
          let diff = if len == 4 { 2 } else { len as u32 - 1 };
          index.multi_byte.push((i as u32, before + diff));
        }
        let width = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if width != 1 {
          index.non_narrow.push((i as u32, width as u8));
        }
      }
      i += len;
    }
    // As SWC: a line start at the very end (after a final line break) is no
    // line; the end belongs to the last line. An empty source has no line
    // (SWC reports line 0 for its one position).
    if index.line_starts.last() == Some(&(source.len() as u32)) {
      index.line_starts.pop();
    }
    index
  }

  /// The 0-based index of the line holding `offset` (`None` in an empty
  /// source).
  pub fn line_index(&self, offset: u32) -> Option<usize> {
    self
      .line_starts
      .partition_point(|start| *start <= offset)
      .checked_sub(1)
  }

  /// The 1-based line of `offset` (`lookup_char_pos(pos).line`; 0 in an
  /// empty source).
  pub fn line(&self, offset: u32) -> usize {
    self.line_index(offset).map_or(0, |line| line + 1)
  }

  /// The byte offset where the 0-based line `index` starts.
  pub fn line_start(&self, index: usize) -> Option<u32> {
    self.line_starts.get(index).copied()
  }

  pub fn line_count(&self) -> usize {
    self.line_starts.len()
  }

  fn char_pos(&self, offset: u32) -> usize {
    let index = self.multi_byte.partition_point(|(pos, _)| *pos < offset);
    let extra = index.checked_sub(1).map_or(0, |i| self.multi_byte[i].1);
    (offset - extra) as usize
  }

  /// Line, UTF-16 column and display column of `offset` (a character
  /// boundary).
  pub fn location(&self, offset: u32) -> Location {
    let Some(line) = self.line_index(offset) else {
      return Location {
        line: 0,
        column: 0,
        column_display: 0,
      };
    };
    let start = self.line_starts[line];
    let column = self.char_pos(offset) - self.char_pos(start);
    let first = self.non_narrow.partition_point(|(pos, _)| *pos < start);
    let last = self.non_narrow.partition_point(|(pos, _)| *pos < offset);
    let special = last - first;
    let width: usize = self.non_narrow[first..last]
      .iter()
      .map(|(_, w)| *w as usize)
      .sum();
    Location {
      line: line + 1,
      column,
      column_display: column - special + width,
    }
  }

  /// The text of the 0-based line `index` as SWC's `SourceFile::get_line`
  /// gives it: from the line start to the next `\n` (a `\r` before it, and
  /// lines a lone `\r` ends, stay in).
  pub fn line_text<'s>(&self, source: &'s str, index: usize) -> Option<&'s str> {
    let begin = *self.line_starts.get(index)? as usize;
    let rest = &source[begin..];
    Some(match rest.find('\n') {
      Some(end) => &rest[..end],
      None => rest,
    })
  }
}
