//! Map SWC's reparsed spans through the compiler edits and the SWC printer.
//! Leaving synthetic positions in the host AST can break comments and source maps.
use stylex_compiler::emit::Edit;
use swc_core::{
  common::{BytePos, DUMMY_SP, LineCol, Span},
  ecma::visit::VisitMut,
};

/// The core reports 1-based lines and UTF-16 columns in the printed input.
/// Point at the nearest source token, falling back to the module for generated code.
pub(super) fn diagnostic(location: &str, mappings: &[(BytePos, LineCol)], original: Span) -> Span {
  let mut coords = location.split(':').map(|s| s.parse::<u32>());
  let (Some(Ok(line)), Some(Ok(col))) = (coords.next(), coords.next()) else {
    return original;
  };
  let at = (line.saturating_sub(1), col);
  let end = mappings.partition_point(|(_, loc)| (loc.line, loc.col) <= at);
  mappings[..end]
    .iter()
    .rev()
    .find_map(|&(pos, _)| (original.lo <= pos && pos < original.hi).then(|| Span::new(pos, pos)))
    .unwrap_or(original)
}

pub(super) struct Positions {
  // (byte offset in printed source, original SWC position)
  origins: Vec<(u32, BytePos)>,
  // (offset in transformed code, offset in printed source, copied bytes)
  runs: Vec<(u32, u32, u32)>,
  base: BytePos,
  original: Span,
}

impl Positions {
  pub(super) fn new(
    code: &str,
    mappings: Vec<(BytePos, LineCol)>,
    edits: &[Edit],
    base: BytePos,
    original: Span,
  ) -> Self {
    // Printer columns count UTF-16 units. Walk the text just once.
    let mut origins = vec![(0, original.lo)];
    let (mut line, mut col, mut offset) = (0, 0, 0);
    let mut chars = code.chars();
    for (pos, loc) in mappings {
      if pos < original.lo || pos > original.hi {
        continue;
      }
      while (line, col) < (loc.line, loc.col) {
        let Some(c) = chars.next() else {
          break;
        };
        offset += c.len_utf8() as u32;
        if c == '\n' {
          line += 1;
          col = 0;
        } else {
          col += c.len_utf16() as u32;
        }
      }
      origins.push((offset, pos));
    }
    origins.push((code.len() as u32, original.hi));
    let mut runs = Vec::new();
    let (mut input, mut output) = (0, 0);
    for edit in edits {
      runs.push((output, input, edit.start - input));
      output += edit.start - input;
      runs.push((output, edit.start, 0));
      for &(dst, src, len) in &edit.reused {
        runs.push((output + dst, src, len));
      }
      output += edit.text.len() as u32;
      input = edit.end;
    }
    runs.push((output, input, code.len() as u32 - input));
    Self {
      origins,
      runs,
      base,
      original,
    }
  }

  fn position(&self, pos: BytePos) -> BytePos {
    let at = pos.0.saturating_sub(self.base.0);
    let (start, from, len) = self.runs[self.runs.partition_point(|r| r.0 <= at) - 1];
    let printed = from + (at - start).min(len);
    self.origins[self.origins.partition_point(|r| r.0 <= printed) - 1].1
  }
}

impl VisitMut for Positions {
  fn visit_mut_span(&mut self, span: &mut Span) {
    if *span == DUMMY_SP {
      return;
    }
    let lo = self.position(span.lo);
    let hi = self.position(span.hi);
    *span = Span::new(lo, hi.max(lo).min(self.original.hi));
  }
}
