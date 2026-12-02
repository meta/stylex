//! The text sink, with the line and indentation rules of SWC's `JsWriter`
//! (four-space indent written lazily at the first write of a line; a line
//! break is written only if the current line has text).

pub(crate) struct Writer {
  pub(crate) out: String,
  pub(crate) indent: usize,
  line_start: bool,
}

impl Writer {
  pub(crate) fn new(indent: usize, line_start: bool) -> Self {
    Self {
      out: String::new(),
      indent,
      line_start,
    }
  }

  #[inline]
  pub(crate) fn write(&mut self, text: &str) {
    if text.is_empty() {
      return;
    }
    if self.line_start {
      for _ in 0..self.indent {
        self.out.push_str("    ");
      }
      self.line_start = false;
    }
    self.out.push_str(text);
  }

  #[inline]
  pub(crate) fn space(&mut self) {
    self.write(" ");
  }

  #[inline]
  pub(crate) fn line(&mut self) {
    if !self.line_start {
      self.out.push('\n');
      self.line_start = true;
    }
  }

  #[inline]
  pub(crate) fn indent(&mut self) {
    self.indent += 1;
  }

  #[inline]
  pub(crate) fn dedent(&mut self) {
    self.indent -= 1;
  }
}
