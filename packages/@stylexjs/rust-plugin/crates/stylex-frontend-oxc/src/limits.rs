//! Bounds that keep the oxc front end within its stack.
//!
//! oxc's parser has no recursion guard, and the binder and the lowering
//! recurse over the AST, so deeply nested input could overflow the stack. Two
//! checks stop such input with a resource-limit error first
//! ([`ParseError::is_resource_limit`]):
//!
//! - [`scan`] runs before parsing on input long enough to exhaust the stack
//!   (each level of recursion takes at least one byte). It lexes the source
//!   roughly (comments, strings, templates, regular expressions and JSX by
//!   the usual heuristics) and bounds the recursion the parser can reach:
//!   open brackets, braces, template substitutions and JSX elements, plus
//!   the tokens the parser recurses on without a delimiter. Prefix and
//!   assignment operators, `?`, `:`, `=>` and statement keywords count until
//!   a `;`, a `,` or a new statement on the next line; `<` counts until a `>`
//!   or the end of the statement, and a `,` after it ends nothing; the `else`
//!   tokens of an `if … else if …` chain count until a statement that does
//!   not start with `else`.
//! - [`Depth`] bounds the walk over the AST before binding and lowering (the
//!   early-error check carries it). It counts statements and expressions
//!   (with types, patterns and JSX elements) on each path and stops
//!   descending past its limits, which are about twice the compiler's own
//!   nesting budgets in release builds.
//!
//! Both limits sit well above what the compiler's nesting check (run on the
//! lowered IR) accepts, so that check stays the exact gate for real input.
//! Both also shrink when less stack is left than the 256 MiB the root crate
//! parses on.
//!
//! [`ParseError::is_resource_limit`]: crate::ParseError::is_resource_limit

use oxc_span::Span;

/// The message of a resource-limit error.
pub(crate) const MESSAGE: &str = "syntax nests too deeply for the oxc front end";

/// Most nesting units `scan` lets through.
const SCAN_LIMIT: usize = 32 * 1024;
/// Most statements, and most expressions, on one path for `Depth`.
const STATEMENT_LIMIT: usize = if cfg!(debug_assertions) {
  10 * 1024
} else {
  16 * 1024
};
const EXPRESSION_LIMIT: usize = if cfg!(debug_assertions) {
  3840
} else {
  6 * 1024
};
/// Measured worst stack use, with a margin: the parser per scan unit and per
/// byte of input (a `(` or `[` is one byte and one level), and binding plus
/// lowering per statement and per expression.
const PARSE_BYTES: usize = if cfg!(debug_assertions) {
  5 << 10
} else {
  2 << 10
};
const PARSE_BYTES_PER_BYTE: usize = if cfg!(debug_assertions) {
  5 << 10
} else {
  1280
};
const STATEMENT_BYTES: usize = if cfg!(debug_assertions) {
  10 << 10
} else {
  2 << 10
};
const EXPRESSION_BYTES: usize = if cfg!(debug_assertions) {
  18 << 10
} else {
  3 << 10
};
/// The stack the limits above are sized for.
const STACK_BUDGET: usize = 192 << 20;

/// The stack the checks may plan for: three quarters of what is left, at most
/// `STACK_BUDGET`.
fn stack_budget() -> usize {
  stacker::remaining_stack().map_or(STACK_BUDGET, |left| (left / 4 * 3).min(STACK_BUDGET))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
  Paren,
  Bracket,
  Brace,
  /// `${` in a template literal.
  Substitution,
  /// A JSX element, from `<` to its `/>` or closing tag.
  Jsx {
    in_tag: bool,
  },
}

struct Frame {
  kind: FrameKind,
  /// Recursion tokens counted in this frame since the run last ended.
  run: usize,
  /// `else` tokens of the `if … else if …` chain open in this frame, which
  /// a `;` does not end.
  chain: usize,
  /// `<` not yet closed by `>` in this statement: type arguments, whose `,`
  /// does not end the run, or comparisons.
  angle: usize,
  /// A bracket in JSX text: its contents are text too.
  text: bool,
}

/// What the last significant token was, for `/` and `<` and line breaks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prev {
  /// Start of input, an operator or punctuator: an operand comes next.
  Operator,
  /// An identifier, literal, `]` or `}`: an operator comes next.
  Operand,
  /// `)`: an operator comes next, but a statement body may also follow.
  CloseParen,
}

/// The parser recurses on the word without a delimiter.
const RECURSIVE: u8 = 1;
/// An operand comes after the word.
const OPERATOR: u8 = 2;
/// The word continues the statement on the line before it.
const CONTINUATION: u8 = 4;

/// Whether `word` is `keyword`, compared inline (a slice comparison calls
/// `memcmp`, which costs more than the whole test here).
#[inline(always)]
fn is<const N: usize>(word: &[u8], keyword: &[u8; N]) -> bool {
  <&[u8; N]>::try_from(word).is_ok_and(|word| word == keyword)
}

/// What the scan needs to know about a word. Most words are no keyword and
/// fail on their first letter or length.
fn word_kind(word: &[u8]) -> u8 {
  const R: u8 = RECURSIVE | OPERATOR;
  const O: u8 = OPERATOR;
  const C: u8 = CONTINUATION;
  let Some(&first) = word.first() else {
    return 0;
  };
  match first {
    b'a' if is(word, b"await") || is(word, b"asserts") || is(word, b"abstract") => R,
    b'a' if is(word, b"as") => O | C,
    b'c' if is(word, b"case") => O,
    b'c' if is(word, b"catch") => C,
    b'd' if is(word, b"do") || is(word, b"delete") => R,
    b'd' if is(word, b"default") => O,
    b'e' if is(word, b"else") => O | C,
    b'e' if is(word, b"extends") => R | C,
    b'f' if is(word, b"for") => R,
    b'f' if is(word, b"finally") => C,
    b'i' if is(word, b"if") || is(word, b"infer") => R,
    b'i' if is(word, b"in") || is(word, b"is") || is(word, b"instanceof") => O | C,
    b'i' if is(word, b"implements") => C,
    b'k' if is(word, b"keyof") => R,
    b'n' if is(word, b"new") => R,
    b'o' if is(word, b"of") => O | C,
    b'r' if is(word, b"readonly") => R,
    b'r' if is(word, b"return") => O,
    b's' if is(word, b"satisfies") => O | C,
    b't' if is(word, b"typeof") => R,
    b't' if is(word, b"throw") => O,
    b'u' if is(word, b"unique") => R,
    b'v' if is(word, b"void") => R,
    b'w' if is(word, b"with") => R,
    b'w' if is(word, b"while") => R | C,
    b'y' if is(word, b"yield") => R,
    _ => 0,
  }
}

struct Scanner<'s> {
  src: &'s [u8],
  pos: usize,
  jsx: bool,
  frames: Vec<Frame>,
  /// The run and the `else` chain of the top level.
  top_run: usize,
  top_chain: usize,
  top_angle: usize,
  /// A run just ended: an `if … else` chain ends too unless `else` follows.
  run_ended: bool,
  /// `frames.len()` plus every frame's run, and the top level's.
  units: usize,
  limit: usize,
  prev: Prev,
  /// The last token was `.` or `?.`: a word is a property name.
  after_dot: bool,
  line_break: bool,
}

impl Scanner<'_> {
  fn peek(&self, ahead: usize) -> u8 {
    self.src.get(self.pos + ahead).copied().unwrap_or(0)
  }

  fn exceeded(&self) -> bool {
    self.units > self.limit
  }

  fn run_mut(&mut self) -> &mut usize {
    match self.frames.last_mut() {
      Some(frame) => &mut frame.run,
      None => &mut self.top_run,
    }
  }

  fn angle_mut(&mut self) -> &mut usize {
    match self.frames.last_mut() {
      Some(frame) => &mut frame.angle,
      None => &mut self.top_angle,
    }
  }

  fn chain_mut(&mut self) -> &mut usize {
    match self.frames.last_mut() {
      Some(frame) => &mut frame.chain,
      None => &mut self.top_chain,
    }
  }

  fn count(&mut self) {
    *self.run_mut() += 1;
    self.units += 1;
  }

  /// Ends the current run unless the frame is a JSX element, whose text may
  /// hold `;` and `,`. The end of a statement also closes its `<`s; a `,`
  /// inside type arguments ends nothing.
  fn end_run(&mut self, statement: bool) {
    if self
      .frames
      .last()
      .is_some_and(|f| f.text || matches!(f.kind, FrameKind::Jsx { .. }))
    {
      return;
    }
    if statement {
      let angle = std::mem::take(self.angle_mut());
      self.units -= angle;
    } else if *self.angle_mut() > 0 {
      return;
    }
    let run = std::mem::take(self.run_mut());
    self.units -= run;
    self.run_ended = true;
  }

  fn push(&mut self, kind: FrameKind) {
    self.push_frame(kind, false);
  }

  fn push_frame(&mut self, kind: FrameKind, text: bool) {
    self.frames.push(Frame {
      kind,
      run: 0,
      chain: 0,
      angle: 0,
      text,
    });
    self.units += 1;
  }

  fn pop(&mut self) {
    if let Some(frame) = self.frames.pop() {
      self.units -= 1 + frame.run + frame.chain + frame.angle;
    }
    self.run_ended = false;
  }

  /// Pops the top frame if `matches` accepts it. Anything else leaves the
  /// stack as it is, so a closer never undoes more than it matches.
  fn close(&mut self, matches: impl Fn(FrameKind) -> bool) {
    let Some(top) = self.frames.last() else {
      return;
    };
    if matches(top.kind) {
      self.pop();
    }
  }

  /// Closes the innermost JSX element, with any brackets left open in its
  /// text.
  fn close_element(&mut self) {
    while self.frames.last().is_some_and(|f| f.text) {
      self.pop();
    }
    self.close(|k| matches!(k, FrameKind::Jsx { .. }));
  }

  /// A non-ASCII whitespace or line terminator (ECMAScript `WhiteSpace`,
  /// `LineTerminator`) at `at`: its length, and whether it ends a line.
  fn unicode_space(&self, at: usize) -> Option<(usize, bool)> {
    let first = *self.src.get(at)?;
    let len = match first {
      0xC0..=0xDF => 2,
      0xE0..=0xEF => 3,
      0xF0..=0xF7 => 4,
      _ => return None,
    };
    let c = std::str::from_utf8(self.src.get(at..at + len)?)
      .ok()?
      .chars()
      .next()?;
    (c.is_whitespace() || c == '\u{feff}').then_some((len, matches!(c, '\u{2028}' | '\u{2029}')))
  }

  fn word_end(&self, mut at: usize) -> usize {
    while let Some(&c) = self.src.get(at) {
      if c >= 0x80 && self.unicode_space(at).is_some() {
        break;
      }
      if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80 {
        at += 1;
      } else if c == b'\\' {
        at += 2;
      } else {
        break;
      }
    }
    at.min(self.src.len())
  }

  fn skip_line_comment(&mut self) {
    while self.pos < self.src.len()
      && !matches!(self.src[self.pos], b'\n' | b'\r')
      && !self.at_unicode_line_end(self.pos)
    {
      self.pos += 1;
    }
  }

  /// U+2028 or U+2029 at `at`, which end a line comment as `\n` does.
  fn at_unicode_line_end(&self, at: usize) -> bool {
    self.src[at] == 0xE2 && self.unicode_space(at).is_some_and(|(_, line)| line)
  }

  fn skip_block_comment(&mut self) {
    self.pos += 2;
    while self.pos < self.src.len() {
      if self.src[self.pos] == b'*' && self.peek(1) == b'/' {
        self.pos += 2;
        return;
      }
      if matches!(self.src[self.pos], b'\n' | b'\r') || self.at_unicode_line_end(self.pos) {
        self.line_break = true;
      }
      self.pos += 1;
    }
  }

  /// A quoted string; escapes apply unless `jsx`.
  fn skip_string(&mut self, quote: u8, jsx: bool) {
    self.pos += 1;
    loop {
      let rest = &self.src[self.pos.min(self.src.len())..];
      let stop = rest
        .iter()
        .position(|&c| c == quote || (!jsx && matches!(c, b'\\' | b'\n' | b'\r')));
      let Some(at) = stop else {
        self.pos = self.src.len();
        return;
      };
      self.pos += at;
      match rest[at] {
        c if c == quote => {
          self.pos += 1;
          return;
        },
        b'\\' => self.pos += 2,
        _ => return,
      }
    }
  }

  /// Template text up to the closing backtick or the next `${`.
  fn template_text(&mut self) {
    while self.pos < self.src.len() {
      match self.src[self.pos] {
        b'`' => {
          self.pos += 1;
          self.prev = Prev::Operand;
          return;
        },
        b'\\' => self.pos += 2,
        b'$' if self.peek(1) == b'{' => {
          self.pos += 2;
          self.push(FrameKind::Substitution);
          self.prev = Prev::Operator;
          return;
        },
        _ => self.pos += 1,
      }
    }
  }

  /// A regular expression at `pos`, if one ends on this line.
  fn skip_regex(&mut self) -> bool {
    let mut at = self.pos + 1;
    let mut class = false;
    while let Some(&c) = self.src.get(at) {
      match c {
        b'\n' | b'\r' => return false,
        b'\\' => at += 1,
        b'[' => class = true,
        b']' => class = false,
        b'/' if !class => {
          self.pos = self.word_end(at + 1);
          return true;
        },
        _ => {},
      }
      at += 1;
    }
    false
  }

  /// Skips a closing tag after its `</`, up to and including `>`.
  fn skip_closing_tag(&mut self) {
    while self.pos < self.src.len() && self.src[self.pos] != b'>' {
      self.pos += 1;
    }
    self.pos += 1;
    self.prev = Prev::Operand;
  }

  /// Whether `<` at `pos` opens a JSX element rather than type arguments or a
  /// comparison.
  fn jsx_start(&self) -> bool {
    if !self.jsx || self.prev != Prev::Operator {
      return false;
    }
    let next = self.peek(1);
    if next == b'>' {
      return true;
    }
    if !(next.is_ascii_alphabetic() || next == b'_' || next == b'$' || next >= 0x80) {
      return false;
    }
    // `<T,>(…)`, `<T extends U>(…)` and `<const T,>(…)` are generic arrows
    // in TSX. Reading one as JSX would leave its body uncounted, so any doubt
    // (a comment, `=`, a `const` modifier) reads as code, which the scan counts.
    let mut end = self.word_end(self.pos + 1);
    let mut at = self.skip_trivia(end);
    if &self.src[self.pos + 1..end] == b"const" && at > end {
      end = self.word_end(at);
      if end == at {
        return false;
      }
      at = self.skip_trivia(end);
    }
    !(matches!(self.src.get(at), Some(b',' | b'='))
      || self.src[end..at].contains(&b'/')
      || (at > end && self.src[at..].starts_with(b"extends")))
  }

  /// The first offset at or after `at` that is not whitespace or a comment.
  fn skip_trivia(&self, mut at: usize) -> usize {
    loop {
      match (self.src.get(at), self.src.get(at + 1)) {
        (Some(c), _) if c.is_ascii_whitespace() => at += 1,
        (Some(c), _) if *c >= 0x80 && self.unicode_space(at).is_some() => {
          at += self.unicode_space(at).map_or(1, |(len, _)| len);
        },
        (Some(b'/'), Some(b'/')) => {
          while self
            .src
            .get(at)
            .is_some_and(|&c| !matches!(c, b'\n' | b'\r') && !self.at_unicode_line_end(at))
          {
            at += 1;
          }
        },
        (Some(b'/'), Some(b'*')) => {
          at += 2;
          while at < self.src.len() && !self.src[at..].starts_with(b"*/") {
            at += 1;
          }
          at = (at + 2).min(self.src.len());
        },
        _ => return at,
      }
    }
  }

  fn jsx_step(&mut self, in_tag: bool) {
    let c = self.src[self.pos];
    if in_tag {
      match c {
        b'/' if self.peek(1) == b'>' => {
          self.pos += 2;
          self.close_element();
          self.prev = Prev::Operand;
        },
        b'/' if self.peek(1) == b'/' => self.skip_line_comment(),
        b'/' if self.peek(1) == b'*' => self.skip_block_comment(),
        b'>' => {
          self.pos += 1;
          if let Some(frame) = self.frames.last_mut() {
            frame.kind = FrameKind::Jsx { in_tag: false };
          }
        },
        b'"' | b'\'' => self.skip_string(c, true),
        b'{' => {
          self.pos += 1;
          self.push(FrameKind::Brace);
          self.prev = Prev::Operator;
        },
        b'<' => {
          self.pos += 1;
          self.push(FrameKind::Jsx { in_tag: true });
        },
        _ => self.pos += 1,
      }
      return;
    }
    match c {
      b'<' if self.peek(1) == b'/' => {
        self.pos += 2;
        self.close_element();
        self.skip_closing_tag();
      },
      b'<' => {
        self.pos += 1;
        self.push(FrameKind::Jsx { in_tag: true });
      },
      b'{' => {
        self.pos += 1;
        self.push(FrameKind::Brace);
        self.prev = Prev::Operator;
      },
      // Brackets in text count too, so input read as JSX here but parsed as
      // code is still bounded.
      b'(' => {
        self.pos += 1;
        self.push_frame(FrameKind::Paren, true);
      },
      b'[' => {
        self.pos += 1;
        self.push_frame(FrameKind::Bracket, true);
      },
      b')' => {
        self.pos += 1;
        if self.frames.last().is_some_and(|f| f.text) {
          self.close(|k| k == FrameKind::Paren);
        }
      },
      b']' => {
        self.pos += 1;
        if self.frames.last().is_some_and(|f| f.text) {
          self.close(|k| k == FrameKind::Bracket);
        }
      },
      _ => self.pos += 1,
    }
  }

  /// One significant token in code.
  fn code_step(&mut self) {
    let c = self.src[self.pos];
    let next = self.peek(1);
    // A word at the start of a line after an operand starts a new statement
    // in a statement list, which ends the run there.
    let word_start = c.is_ascii_alphabetic() || c == b'_' || c == b'$';
    if self.line_break
      && word_start
      && self.prev == Prev::Operand
      && matches!(
        self.frames.last(),
        None
          | Some(Frame {
            kind: FrameKind::Brace,
            ..
          })
      )
    {
      let word = &self.src[self.pos..self.word_end(self.pos)];
      if word_kind(word) & CONTINUATION == 0 {
        self.end_run(true);
      }
    }
    self.line_break = false;
    let after_dot = std::mem::take(&mut self.after_dot);
    if std::mem::take(&mut self.run_ended) && *self.chain_mut() > 0 {
      let next_word = &self.src[self.pos..self.word_end(self.pos)];
      if !is(next_word, b"else") {
        let chain = std::mem::take(self.chain_mut());
        self.units -= chain;
      }
    }
    match c {
      b'/' if next == b'/' => return self.skip_line_comment(),
      b'/' if next == b'*' => return self.skip_block_comment(),
      b'\'' | b'"' => {
        self.skip_string(c, false);
        self.prev = Prev::Operand;
      },
      b'`' => {
        self.pos += 1;
        self.template_text();
      },
      b'0'..=b'9' => {
        self.pos = self.word_end(self.pos);
        while self.pos < self.src.len() {
          match self.src[self.pos] {
            b'.' => self.pos = self.word_end(self.pos + 1),
            b'+' | b'-' if matches!(self.src[self.pos - 1], b'e' | b'E') => self.pos += 1,
            b'0'..=b'9' => self.pos = self.word_end(self.pos),
            _ => break,
          }
        }
        self.prev = Prev::Operand;
      },
      b'.' if next.is_ascii_digit() => {
        self.pos = self.word_end(self.pos + 1);
        self.prev = Prev::Operand;
      },
      b'#' => {
        self.pos = self.word_end(self.pos + 1);
        self.prev = Prev::Operand;
      },
      _ if word_start || c == b'\\' || c >= 0x80 => {
        let end = self.word_end(self.pos);
        let word = &self.src[self.pos..end];
        self.pos = end;
        let kind = if after_dot { 0 } else { word_kind(word) };
        if kind & RECURSIVE != 0 {
          self.count();
        }
        if !after_dot && is(word, b"else") {
          *self.chain_mut() += 1;
          self.units += 1;
        }
        if !after_dot && (is(word, b"case") || is(word, b"default")) {
          self.end_run(true);
        }
        self.prev = if kind & OPERATOR != 0 {
          Prev::Operator
        } else {
          Prev::Operand
        };
      },
      b'(' | b'[' | b'{' => {
        self.pos += 1;
        self.push(match c {
          b'(' => FrameKind::Paren,
          b'[' => FrameKind::Bracket,
          _ => FrameKind::Brace,
        });
        self.prev = Prev::Operator;
      },
      b')' => {
        self.pos += 1;
        self.close(|k| k == FrameKind::Paren);
        self.prev = Prev::CloseParen;
      },
      b']' => {
        self.pos += 1;
        self.close(|k| k == FrameKind::Bracket);
        self.prev = Prev::Operand;
      },
      b'}' => {
        self.pos += 1;
        let substitution = matches!(
          self.frames.last(),
          Some(Frame {
            kind: FrameKind::Substitution,
            ..
          })
        );
        self.close(|k| matches!(k, FrameKind::Brace | FrameKind::Substitution));
        self.prev = Prev::Operand;
        if substitution {
          self.template_text();
        }
      },
      b';' | b',' => {
        self.pos += 1;
        self.end_run(c == b';');
        self.prev = Prev::Operator;
      },
      b'<' if self.jsx_start() => {
        self.pos += 1;
        self.push(FrameKind::Jsx { in_tag: true });
      },
      b'/' if self.prev == Prev::Operator && self.skip_regex() => {
        self.prev = Prev::Operand;
      },
      _ => {
        // An operator: take the longest run of operator characters that
        // forms one token in the cases that matter.
        let (len, op) = operator(&self.src[self.pos..]);
        self.pos += len;
        self.after_dot = op == Op::Dot;
        match op {
          Op::Recursive => self.count(),
          Op::Update => {
            self.count();
            if self.prev != Prev::Operator {
              self.prev = Prev::Operand;
              return;
            }
          },
          Op::Open => {
            *self.angle_mut() += 1;
            self.units += 1;
          },
          Op::Close(n) => {
            let closed = usize::from(n).min(*self.angle_mut());
            *self.angle_mut() -= closed;
            self.units -= closed;
          },
          Op::Dot | Op::Other => {},
        }
        self.prev = Prev::Operator;
      },
    }
  }

  fn run(&mut self) -> Result<(), usize> {
    // A hashbang line.
    if self.src.starts_with(b"#!") {
      self.skip_line_comment();
    }
    let len = self.src.len();
    while self.pos < len {
      // Code is most of any file: test for it first, and skip blanks in a
      // tight loop.
      let text = match self.frames.last() {
        Some(Frame {
          kind: FrameKind::Jsx { in_tag },
          ..
        }) => Some(*in_tag),
        Some(Frame { text: true, .. }) => Some(false),
        _ => None,
      };
      match text {
        Some(in_tag) => self.jsx_step(in_tag),
        None => {
          let c = self.src[self.pos];
          if c == b' ' || c == b'\t' {
            self.pos += 1;
            while self.pos < len && matches!(self.src[self.pos], b' ' | b'\t') {
              self.pos += 1;
            }
            continue;
          }
          if matches!(c, b'\n' | b'\r') {
            self.line_break = true;
            self.pos += 1;
            continue;
          }
          if c.is_ascii_whitespace() {
            self.pos += 1;
            continue;
          }
          if c >= 0x80 {
            if let Some((len, line)) = self.unicode_space(self.pos) {
              self.pos += len;
              self.line_break |= line;
              continue;
            }
          }
          self.code_step();
        },
      }
      if self.exceeded() {
        return Err(self.pos.min(len));
      }
    }
    Ok(())
  }
}

/// What an operator token means to the scan.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
  /// The parser may recurse after it.
  Recursive,
  /// `++` or `--`, which may follow an operand.
  Update,
  /// `<`: type arguments or a comparison.
  Open,
  /// `>`, `>>` or `>>>`, closing that many `<`.
  Close(u8),
  /// `.` or `?.`: a property name follows.
  Dot,
  Other,
}

/// The operator token at the start of `rest`: its length and meaning.
fn operator(rest: &[u8]) -> (usize, Op) {
  let at = |i: usize| rest.get(i).copied().unwrap_or(0);
  match (at(0), at(1), at(2), at(3)) {
    (b'>', b'>', b'>', b'=') => (4, Op::Recursive),
    (b'>', b'>', b'>', _) => (3, Op::Close(3)),
    (b'.', b'.', b'.', _) => (3, Op::Recursive),
    (b'=' | b'!', b'=', b'=', _) => (3, Op::Other),
    (b'*', b'*', b'=', _)
    | (b'<', b'<', b'=', _)
    | (b'>', b'>', b'=', _)
    | (b'&', b'&', b'=', _)
    | (b'|', b'|', b'=', _)
    | (b'?', b'?', b'=', _) => (3, Op::Recursive),
    // `a?.5:b` is a conditional, not an optional chain.
    (b'?', b'.', c, _) if c.is_ascii_digit() => (1, Op::Recursive),
    (b'?', b'.', _, _) => (2, Op::Dot),
    (b'=', b'>', _, _) => (2, Op::Recursive),
    (b'=' | b'!' | b'<' | b'>', b'=', _, _) => (2, Op::Other),
    (b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^', b'=', _, _) => (2, Op::Recursive),
    (b'+', b'+', _, _) | (b'-', b'-', _, _) => (2, Op::Update),
    (b'*', b'*', _, _) => (2, Op::Recursive),
    (b'>', b'>', _, _) => (2, Op::Close(2)),
    (b'&', b'&', _, _) | (b'|', b'|', _, _) | (b'?', b'?', _, _) | (b'<', b'<', _, _) => {
      (2, Op::Other)
    },
    (b'=' | b'?' | b':' | b'!' | b'~' | b'+' | b'-', _, _, _) => (1, Op::Recursive),
    (b'<', _, _, _) => (1, Op::Open),
    (b'>', _, _, _) => (1, Op::Close(1)),
    (b'.', _, _, _) => (1, Op::Dot),
    _ => (1, Op::Other),
  }
}

/// Checks that parsing `source` stays within the stack. `jsx` says whether
/// the grammar has JSX. On failure, returns the offset where the bound was
/// passed.
pub(crate) fn scan(source: &str, jsx: bool) -> Result<(), usize> {
  let budget = stack_budget();
  // Each level takes at least one byte, so short input fits whatever it holds.
  if source.len() <= budget / PARSE_BYTES_PER_BYTE {
    return Ok(());
  }
  scan_to(source, jsx, SCAN_LIMIT.min(budget / PARSE_BYTES))
}

/// Like [`scan`], for the parse alone: input past `scan` that the parser can
/// still read on the stack budget. The compiler parses it only to report which
/// nesting budget it exceeds; no other walk runs on it.
pub(crate) fn scan_parse_only(source: &str, jsx: bool) -> Result<(), usize> {
  scan_to(source, jsx, stack_budget() / PARSE_BYTES)
}

fn scan_to(source: &str, jsx: bool, limit: usize) -> Result<(), usize> {
  Scanner {
    src: source.as_bytes(),
    pos: 0,
    jsx,
    frames: Vec::new(),
    top_run: 0,
    top_chain: 0,
    top_angle: 0,
    run_ended: false,
    units: 0,
    limit,
    prev: Prev::Operator,
    after_dot: false,
    line_break: false,
  }
  .run()
}

/// Statements and expressions open on the current path, for the AST walk
/// before binding and lowering (`early_errors` carries one).
pub(crate) struct Depth {
  statements: usize,
  expressions: usize,
  budget: usize,
  /// The node where a limit was passed; the walk stops descending there.
  pub exceeded: Option<Span>,
}

impl Depth {
  pub(crate) fn new() -> Self {
    Depth {
      statements: 0,
      expressions: 0,
      budget: stack_budget(),
      exceeded: None,
    }
  }

  /// Enters a node; false (and the node's span recorded) past a limit.
  #[inline]
  pub(crate) fn enter(&mut self, span: Span, statements: usize, expressions: usize) -> bool {
    if self.exceeded.is_some() {
      return false;
    }
    self.statements += statements;
    self.expressions += expressions;
    if self.statements > STATEMENT_LIMIT
      || self.expressions > EXPRESSION_LIMIT
      || self.statements * STATEMENT_BYTES + self.expressions * EXPRESSION_BYTES > self.budget
    {
      self.exceeded = Some(span);
      return false;
    }
    true
  }

  #[inline]
  pub(crate) fn leave(&mut self, statements: usize, expressions: usize) {
    self.statements -= statements;
    self.expressions -= expressions;
  }
}
