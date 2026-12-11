//! A plain code frame for one point, laid out like `@babel/code-frame` without colors: two lines
//! above, three below, `>` on the error line and a caret under the column.

fn split_lines(text: &str) -> impl Iterator<Item = &str> {
  text
    .split("\r\n")
    .flat_map(|l| l.split(['\n', '\r', '\u{2028}', '\u{2029}']))
}

/// The frame for `line` (1-based) and `col` (0-based, in UTF-16 units).
pub(crate) fn code_frame(code: &str, line: usize, col: usize) -> String {
  let lines: Vec<&str> = split_lines(code).collect();
  let start = line.saturating_sub(3);
  let end = (line + 3).min(lines.len());
  let width = end.to_string().len();
  let mut out = vec![];
  for (i, text) in lines.iter().enumerate().take(end).skip(start) {
    let number = i + 1;
    let body = if text.is_empty() {
      String::new()
    } else {
      format!(" {text}")
    };
    if number == line {
      let spacing: String = text
        .encode_utf16()
        .take(col)
        .map(|u| if u == u16::from(b'\t') { '\t' } else { ' ' })
        .collect();
      out.push(format!(
        "> {number:>width$} |{body}\n {} | {spacing}^",
        " ".repeat(width + 1)
      ));
    } else {
      out.push(format!("  {number:>width$} |{body}"));
    }
  }
  out.join("\n")
}

/// 1-based line and 0-based column (UTF-16 units) of byte `offset`, with JavaScript line
/// terminators (LF, CRLF, CR, U+2028, U+2029), as Babel's locations count them.
pub fn line_col(code: &str, offset: usize) -> (usize, usize) {
  let before = &code[..offset.min(code.len())];
  let b = before.as_bytes();
  let (mut line, mut start, mut i) = (1, 0, 0);
  while i < b.len() {
    let len = match b[i] {
      b'\n' => 1,
      b'\r' if b.get(i + 1) == Some(&b'\n') => 2,
      b'\r' => 1,
      0xe2 if b.get(i + 1) == Some(&0x80) && matches!(b.get(i + 2), Some(0xa8 | 0xa9)) => 3,
      _ => 0,
    };
    if len == 0 {
      i += 1;
      continue;
    }
    i += len;
    line += 1;
    start = i.min(b.len());
  }
  (
    line,
    stylex_css::utils::lone::units(&before[start..]).count(),
  )
}
