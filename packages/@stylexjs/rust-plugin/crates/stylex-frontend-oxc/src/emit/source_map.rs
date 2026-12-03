//! Source maps from text edits (the root crate's `source_maps.rs`
//! `MappingWriter` and `apply_source_edits_with`): unchanged text maps every
//! code unit to itself, inserted text maps one segment per line to the
//! start of the replaced range. Original lines end at JavaScript line
//! terminators. Generated lines end at LF, at a CR not followed by LF, and at
//! U+2028 and U+2029, which the output keeps from the input; the CR of a CRLF
//! is a generated column, as in today's writer. Columns count UTF-16 code
//! units.

use anyhow::{Result, anyhow, bail};

use super::TextEdit;

/// A Source Map v3 for one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceMap {
  pub file: String,
  pub source_content: String,
  pub mappings: String,
}

impl SourceMap {
  /// The map as JSON, with the keys and escaping of today's emitter
  /// (`serde_json` with `preserve_order`): `version`, `file`, `sources`,
  /// `sourcesContent`, `names`, `mappings`.
  pub fn to_json(&self) -> String {
    let file = json_string(&self.file);
    format!(
      "{{\"version\":3,\"file\":{file},\"sources\":[{file}],\"sourcesContent\":[{}],\"names\":[],\"mappings\":{}}}",
      json_string(&self.source_content),
      json_string(&self.mappings)
    )
  }
}

/// A JSON string literal as `serde_json` writes it.
pub fn json_string(text: &str) -> String {
  use std::fmt::Write;
  let mut out = String::with_capacity(text.len() + 2);
  out.push('"');
  for c in text.chars() {
    match c {
      '"' => out.push_str("\\\""),
      '\\' => out.push_str("\\\\"),
      '\n' => out.push_str("\\n"),
      '\r' => out.push_str("\\r"),
      '\t' => out.push_str("\\t"),
      '\u{8}' => out.push_str("\\b"),
      '\u{c}' => out.push_str("\\f"),
      c if (c as u32) < 0x20 => {
        let _ = write!(out, "\\u{:04x}", c as u32);
      },
      c => out.push(c),
    }
  }
  out.push('"');
  out
}

/// Zero-based original JavaScript position (not a byte offset).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
  pub line: usize,
  pub column: usize,
  /// Kept across chunks so a split CRLF is one line break.
  pub cr: bool,
}

impl Position {
  /// Advances an original JS location (CRLF, CR, LF, U+2028, U+2029).
  pub fn advance(&mut self, c: char) {
    match c {
      '\r' => {
        self.line += 1;
        self.column = 0;
        self.cr = true;
      },
      '\n' if self.cr => self.cr = false,
      '\n' | '\u{2028}' | '\u{2029}' => {
        self.line += 1;
        self.column = 0;
        self.cr = false;
      },
      _ => {
        self.column += c.len_utf16();
        self.cr = false;
      },
    }
  }

  /// Advances a generated position: LF, U+2028 and U+2029 end the line; a
  /// CR is a column that ends the line only if no LF follows
  /// ([`Position::settle_generated`] decides at the next character). UTF-16
  /// columns.
  pub fn advance_generated(&mut self, c: char) {
    match c {
      '\n' | '\u{2028}' | '\u{2029}' => {
        self.line += 1;
        self.column = 0;
        self.cr = false;
      },
      '\r' => {
        self.column += 1;
        self.cr = true;
      },
      _ => {
        self.column += c.len_utf16();
        self.cr = false;
      },
    }
  }

  /// Ends the generated line a CR left open unless `next` (the next
  /// character, `None` at the end) is the LF of a CRLF.
  pub fn settle_generated(&mut self, next: Option<char>) {
    if self.cr && next != Some('\n') {
      self.line += 1;
      self.column = 0;
      self.cr = false;
    }
  }
}

/// Single-source mapping writer.
pub struct MappingWriter {
  mappings: String,
  generated: Position,
  mapping_line: usize,
  previous_generated_column: usize,
  previous_original: Position,
  last_mapping: Option<(usize, usize, usize)>,
  line_has_segment: bool,
}

impl Default for MappingWriter {
  fn default() -> Self {
    Self::new()
  }
}

impl MappingWriter {
  pub fn new() -> Self {
    Self {
      mappings: String::new(),
      generated: Position::default(),
      mapping_line: 0,
      previous_generated_column: 0,
      previous_original: Position::default(),
      last_mapping: None,
      line_has_segment: false,
    }
  }

  pub fn map(&mut self, original: Position) {
    self.map_at(self.generated, original);
  }

  fn map_at(&mut self, generated: Position, original: Position) {
    let key = (generated.line, original.line, original.column);
    if self.last_mapping == Some(key) {
      return;
    }
    while self.mapping_line < generated.line {
      self.mappings.push(';');
      self.mapping_line += 1;
      self.previous_generated_column = 0;
      self.line_has_segment = false;
    }
    if self.line_has_segment {
      self.mappings.push(',');
    }
    for value in [
      generated.column as i64 - self.previous_generated_column as i64,
      0,
      original.line as i64 - self.previous_original.line as i64,
      original.column as i64 - self.previous_original.column as i64,
    ] {
      write_vlq(value, &mut self.mappings);
    }
    self.previous_generated_column = generated.column;
    self.previous_original = original;
    self.last_mapping = Some(key);
    self.line_has_segment = true;
  }

  /// Writes `text`: unchanged text maps each code unit; inserted text maps
  /// to `original`.
  pub fn text(&mut self, text: &str, mut original: Position, unchanged: bool) {
    for c in text.chars() {
      self.generated.settle_generated(Some(c));
      self.map(original);
      if unchanged && c.len_utf16() == 2 {
        let mut generated_half = self.generated;
        generated_half.column += 1;
        let mut original_half = original;
        original_half.column += 1;
        self.map_at(generated_half, original_half);
      }
      self.generated.advance_generated(c);
      if unchanged {
        original.advance(c);
      }
    }
  }

  /// Maps the end of the text to `original`.
  pub fn map_end(&mut self, original: Position) {
    self.generated.settle_generated(None);
    self.map(original);
  }

  pub fn finish(mut self) -> String {
    self.generated.settle_generated(None);
    while self.mapping_line < self.generated.line {
      self.mappings.push(';');
      self.mapping_line += 1;
    }
    self.mappings
  }
}

fn write_vlq(value: i64, output: &mut String) {
  const BASE64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let mut value = (value.unsigned_abs() << 1) | u64::from(value < 0);
  loop {
    let mut digit = (value & 31) as usize;
    value >>= 5;
    if value != 0 {
      digit |= 32;
    }
    output.push(BASE64[digit] as char);
    if value == 0 {
      break;
    }
  }
}

/// The map of applying sorted, non-overlapping `edits` to `source`.
pub fn from_edits(source: &str, file_name: &str, edits: &[TextEdit]) -> Result<SourceMap> {
  // Positions only at edit boundaries; identity chunks advance their own.
  let mut needed = vec![0, source.len()];
  for edit in edits {
    needed.extend([edit.start, edit.end]);
  }
  needed.sort_unstable();
  needed.dedup();
  let mut positions = Vec::with_capacity(needed.len());
  let mut next = 0;
  let mut position = Position::default();
  for (offset, c) in source.char_indices() {
    if needed.get(next) == Some(&offset) {
      positions.push((offset, position));
      next += 1;
    }
    position.advance(c);
  }
  if needed.get(next) == Some(&source.len()) {
    positions.push((source.len(), position));
    next += 1;
  }
  if next != needed.len() {
    bail!("source offset is not a UTF-8 boundary");
  }
  let at = |offset: usize| -> Result<Position> {
    let index = positions
      .binary_search_by_key(&offset, |(offset, _)| *offset)
      .map_err(|_| anyhow!("source offset is not a UTF-8 boundary"))?;
    Ok(positions[index].1)
  };
  let mut writer = MappingWriter::new();
  let mut cursor = 0;
  for edit in edits {
    writer.text(&source[cursor..edit.start], at(cursor)?, true);
    writer.text(&edit.new_text, at(edit.start)?, false);
    cursor = edit.end;
  }
  writer.text(&source[cursor..], at(cursor)?, true);
  writer.map_end(at(source.len())?);
  Ok(SourceMap {
    file: file_name.to_owned(),
    source_content: source.to_owned(),
    mappings: writer.finish(),
  })
}
