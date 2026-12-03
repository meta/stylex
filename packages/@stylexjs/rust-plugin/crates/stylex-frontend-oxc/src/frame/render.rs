//! Text code frames in the layout of SWC's `EmitterWriter` (rustc's
//! emitter: no colors, no short messages), for one diagnostic with at most
//! one primary span and children without spans. This is what
//! `stylex-diagnostics` prints for a refusal (`CodeFrame::create_error`
//! then `emit`).

use crate::line_index::LineIndex;

/// A diagnostic level, printed as its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
  Error,
  Warning,
  Note,
  Help,
}

impl Level {
  fn as_str(self) -> &'static str {
    match self {
      Level::Error => "error",
      Level::Warning => "warning",
      Level::Note => "note",
      Level::Help => "help",
    }
  }
}

/// The file a frame quotes.
#[derive(Clone, Copy)]
pub struct FrameSource<'s> {
  /// The name printed after `-->`.
  pub name: &'s str,
  pub text: &'s str,
  pub index: &'s LineIndex,
}

/// Text grid as rustc's `StyledBuffer` (styles dropped).
#[derive(Default)]
struct Buffer {
  text: Vec<Vec<char>>,
}

impl Buffer {
  fn ensure(&mut self, line: usize) {
    while line >= self.text.len() {
      self.text.push(Vec::new());
    }
  }

  fn putc(&mut self, line: usize, col: usize, c: char) {
    self.ensure(line);
    let row = &mut self.text[line];
    if col < row.len() {
      row[col] = c;
    } else {
      while row.len() < col {
        row.push(' ');
      }
      row.push(c);
    }
  }

  fn puts(&mut self, line: usize, col: usize, s: &str) {
    for (n, c) in (col..).zip(s.chars()) {
      self.putc(line, n, c);
    }
  }

  fn prepend(&mut self, line: usize, s: &str) {
    self.ensure(line);
    for _ in 0..s.len() {
      self.text[line].insert(0, ' ');
    }
    self.puts(line, 0, s);
  }

  fn append(&mut self, line: usize, s: &str) {
    if line >= self.text.len() {
      self.puts(line, 0, s);
    } else {
      let col = self.text[line].len();
      self.puts(line, col, s);
    }
  }

  fn num_lines(&self) -> usize {
    self.text.len()
  }

  /// Rows with tabs as four spaces, each followed by a newline.
  fn render(&self, out: &mut String) {
    for row in &self.text {
      for &c in row {
        if c == '\t' {
          out.push_str("    ");
        } else {
          out.push(c);
        }
      }
      out.push('\n');
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
  Single,
  Start(usize),
  Line(usize),
  End(usize),
}

#[derive(Clone, Copy, Debug)]
struct Annotation {
  start_col: usize,
  end_col: usize,
  kind: Kind,
}

impl Annotation {
  fn takes_space(&self) -> bool {
    matches!(self.kind, Kind::Start(_) | Kind::End(_))
  }

  fn len(&self) -> usize {
    self.end_col.abs_diff(self.start_col)
  }
}

struct Line {
  index: usize,
  annotations: Vec<Annotation>,
}

fn draw_col_separator(buffer: &mut Buffer, line: usize, col: usize) {
  buffer.puts(line, col, "| ");
}

/// `render_source_line` for annotations without labels. Returns the depths
/// of multiline annotations starting or ending on the line.
fn render_source_line(
  buffer: &mut Buffer,
  source: FrameSource<'_>,
  line: &Line,
  width_offset: usize,
  code_offset: usize,
) -> Vec<usize> {
  if line.index == 0 {
    return Vec::new();
  }
  let Some(text) = source.index.line_text(source.text, line.index - 1) else {
    return Vec::new();
  };
  let line_offset = buffer.num_lines();
  buffer.puts(line_offset, code_offset, text);
  buffer.puts(line_offset, 0, &line.index.to_string());
  draw_col_separator(buffer, line_offset, width_offset - 2);
  if let [ann] = line.annotations[..]
    && let Kind::Start(depth) = ann.kind
    && text.chars().take(ann.start_col).all(char::is_whitespace)
  {
    buffer.putc(line_offset, width_offset + depth - 1, '/');
    return vec![depth];
  }
  let mut annotations = line.annotations.clone();
  annotations.sort_by_key(|a| std::cmp::Reverse(a.start_col));
  let mut positions = Vec::new();
  let mut line_len = 0;
  let mut p = 0;
  for (i, annotation) in annotations.iter().enumerate() {
    positions.push((p, *annotation));
    for (j, next) in annotations.iter().enumerate() {
      if j > i && annotation.takes_space() && next.takes_space() {
        p += 1;
        break;
      }
    }
    line_len = line_len.max(p);
  }
  if line_len != 0 {
    line_len += 1;
  }
  if line
    .annotations
    .iter()
    .all(|a| matches!(a.kind, Kind::Line(_)))
  {
    return Vec::new();
  }
  for pos in 0..=line_len {
    draw_col_separator(buffer, line_offset + pos + 1, width_offset - 2);
    buffer.putc(line_offset + pos + 1, width_offset - 2, '|');
  }
  for &(pos, annotation) in &positions {
    let pos = pos + 1;
    if let Kind::Start(depth) | Kind::End(depth) = annotation.kind {
      for col in width_offset + depth..code_offset + annotation.start_col {
        buffer.putc(line_offset + pos, col, '_');
      }
    }
  }
  for &(pos, annotation) in &positions {
    let pos = pos + 1;
    if pos > 1 && annotation.takes_space() {
      for p in line_offset + 1..=line_offset + pos {
        buffer.putc(p, code_offset + annotation.start_col, '|');
      }
    }
    match annotation.kind {
      Kind::Start(depth) => {
        for p in line_offset + pos + 1..line_offset + line_len + 2 {
          buffer.putc(p, width_offset + depth - 1, '|');
        }
      },
      Kind::End(depth) => {
        for p in line_offset..=line_offset + pos {
          buffer.putc(p, width_offset + depth - 1, '|');
        }
      },
      _ => {},
    }
  }
  positions.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
  for &(_, annotation) in &positions {
    for p in annotation.start_col..annotation.end_col {
      buffer.putc(line_offset + 1, code_offset + p, '^');
    }
  }
  positions
    .iter()
    .filter_map(|(_, a)| match a.kind {
      Kind::Start(d) | Kind::End(d) => Some(d),
      _ => None,
    })
    .collect()
}

fn add_annotation(lines: &mut Vec<Line>, index: usize, ann: Annotation) {
  if let Some(line) = lines.iter_mut().find(|l| l.index == index) {
    line.annotations.push(ann);
    return;
  }
  lines.push(Line {
    index,
    annotations: vec![ann],
  });
  lines.sort_by(|a, b| {
    a.index.cmp(&b.index).then_with(|| {
      // `Line`'s derived order compares the annotations next; equal indexes
      // never meet here.
      std::cmp::Ordering::Equal
    })
  });
}

fn msg_lines(buffer: &mut Buffer, text: &str, padding: usize) {
  let padding = " ".repeat(padding + "note".len() + 5);
  let lines: Vec<_> = text.split('\n').collect();
  if lines.len() > 1 {
    for (i, line) in lines.iter().enumerate() {
      if i != 0 {
        buffer.append(i, &padding);
      }
      buffer.append(i, line);
    }
  } else {
    buffer.append(0, text);
  }
}

/// Renders a diagnostic: `level: message`, the frame of `span` (byte
/// offsets into `source.text`; `None` prints no frame), then each child as
/// `= level: text`. The text ends with an empty line, as the emitter writes
/// it.
pub fn render(
  source: FrameSource<'_>,
  span: Option<(u32, u32)>,
  level: Level,
  message: &str,
  children: &[(Level, &str)],
) -> String {
  let index = source.index;
  let max_line_num_len = span
    .map_or(0, |(_, hi)| index.location(hi).line)
    .to_string()
    .len();
  let mut out = String::new();
  // The main message.
  let mut buffer = Buffer::default();
  buffer.append(0, level.as_str());
  buffer.append(0, ": ");
  buffer.append(0, message);
  if let Some((lo, hi)) = span {
    let lo_loc = index.location(lo);
    let mut hi_loc = index.location(hi);
    if lo_loc.column_display == hi_loc.column_display && lo_loc.line == hi_loc.line {
      hi_loc.column_display += 1;
    }
    let mut lines: Vec<Line> = Vec::new();
    let mut depth_max = 0;
    if lo_loc.line != hi_loc.line {
      let depth = 1;
      depth_max = depth;
      let (start, end) = (lo_loc.column_display, hi_loc.column_display);
      add_annotation(
        &mut lines,
        lo_loc.line,
        Annotation {
          start_col: start,
          end_col: start + 1,
          kind: Kind::Start(depth),
        },
      );
      let middle = (lo_loc.line + 4).min(hi_loc.line);
      for line in lo_loc.line + 1..middle {
        add_annotation(
          &mut lines,
          line,
          Annotation {
            start_col: 0,
            end_col: 0,
            kind: Kind::Line(depth),
          },
        );
      }
      if middle < hi_loc.line - 1 {
        add_annotation(
          &mut lines,
          hi_loc.line - 1,
          Annotation {
            start_col: 0,
            end_col: 0,
            kind: Kind::Line(depth),
          },
        );
      }
      add_annotation(
        &mut lines,
        hi_loc.line,
        Annotation {
          start_col: end.saturating_sub(1),
          end_col: end,
          kind: Kind::End(depth),
        },
      );
    } else {
      add_annotation(
        &mut lines,
        lo_loc.line,
        Annotation {
          start_col: lo_loc.column_display,
          end_col: hi_loc.column_display,
          kind: Kind::Single,
        },
      );
    }
    let offset = buffer.num_lines();
    buffer.prepend(offset, "--> ");
    buffer.append(
      offset,
      &format!("{}:{}:{}", source.name, lo_loc.line, lo_loc.column + 1),
    );
    for _ in 0..max_line_num_len {
      buffer.prepend(offset, " ");
    }
    let offset = buffer.num_lines();
    buffer.putc(offset, max_line_num_len + 1, '|');
    let mut multilines: Vec<usize> = Vec::new();
    let width_offset = 3 + max_line_num_len;
    let code_offset = if depth_max == 0 {
      width_offset
    } else {
      width_offset + depth_max + 1
    };
    for line_idx in 0..lines.len() {
      let previous = buffer.num_lines();
      let depths = render_source_line(
        &mut buffer,
        source,
        &lines[line_idx],
        width_offset,
        code_offset,
      );
      let mut to_add = Vec::new();
      for depth in depths {
        if let Some(at) = multilines.iter().position(|d| *d == depth) {
          multilines.remove(at);
        } else {
          to_add.push(depth);
        }
      }
      for depth in &multilines {
        for line in previous..buffer.num_lines() {
          buffer.putc(line, width_offset + depth - 1, '|');
        }
      }
      if line_idx + 1 < lines.len() {
        let delta = lines[line_idx + 1].index - lines[line_idx].index;
        if delta > 2 {
          let last = buffer.num_lines();
          buffer.puts(last, 0, "...");
          for depth in &multilines {
            buffer.putc(last, width_offset + depth - 1, '|');
          }
        } else if delta == 2 {
          let unannotated = index
            .line_text(source.text, lines[line_idx].index)
            .unwrap_or("");
          let last = buffer.num_lines();
          buffer.puts(last, 0, &(lines[line_idx + 1].index - 1).to_string());
          draw_col_separator(&mut buffer, last, 1 + max_line_num_len);
          buffer.puts(last, code_offset, unannotated);
          for depth in &multilines {
            buffer.putc(last, width_offset + depth - 1, '|');
          }
        }
      }
      for depth in to_add {
        if !multilines.contains(&depth) {
          multilines.push(depth);
        }
      }
    }
  }
  buffer.render(&mut out);
  if !children.is_empty() {
    let mut separator = Buffer::default();
    separator.putc(0, max_line_num_len + 1, '|');
    separator.render(&mut out);
    for (child_level, text) in children {
      let mut buffer = Buffer::default();
      for _ in 0..max_line_num_len {
        buffer.prepend(0, " ");
      }
      buffer.puts(0, max_line_num_len + 1, "= ");
      buffer.append(0, child_level.as_str());
      buffer.append(0, ": ");
      msg_lines(&mut buffer, text, max_line_num_len);
      buffer.render(&mut out);
    }
  }
  out.push('\n');
  out
}

/// The frame `stylex-diagnostics` prints for a refusal: `[StyleX] message`,
/// the placeholder-line warning, and a note listing the message's URLs
/// (`urls`, found by the caller with StyleX's URL pattern).
pub fn stylex_error(
  source: FrameSource<'_>,
  span: Option<(u32, u32)>,
  message: &str,
  urls: &[&str],
) -> String {
  let note = format!("\n{}", urls.join("\n"));
  render(
    source,
    span,
    Level::Error,
    &format!("[StyleX] {message}"),
    &[
      (
        Level::Warning,
        "Line number isn't real, it's just a placeholder, Please check the actual line number in your editor.",
      ),
      (Level::Note, &note),
    ],
  )
}
