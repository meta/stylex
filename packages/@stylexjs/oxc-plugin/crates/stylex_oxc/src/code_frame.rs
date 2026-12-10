//! `@babel/code-frame`'s `codeFrameColumns` for one point, as Babel prints it under a parse
//! error of an imported file: two lines above, three below, `>` on the error line and a caret
//! under the column. With colors on (`set_colors`), the source is highlighted the way
//! `@babel/code-frame` 7.27 does it: `js-tokens` 4 tokens, `@babel/helper-validator-identifier`
//! keywords and picocolors escapes. Owner: evaluator.

use std::sync::atomic::{AtomicBool, Ordering};

static COLORS: AtomicBool = AtomicBool::new(false);

/// Whether code frames are highlighted. js/index.js sets it before each transform from
/// `@babel/code-frame`'s rule: picocolors' check of the terminal and environment, unless
/// `FORCE_COLOR` is `0` or `false`.
pub fn set_colors(on: bool) {
  COLORS.store(on, Ordering::Relaxed);
}

/// The frame for `line` (1-based) and `col` (0-based, in UTF-16 units), colored per
/// `set_colors`.
pub(crate) fn code_frame(code: &str, line: usize, col: usize) -> String {
  frame(code, line, col, COLORS.load(Ordering::Relaxed))
}

fn split_lines(text: &str) -> Vec<&str> {
  text
    .split("\r\n")
    .flat_map(|l| l.split(['\n', '\r', '\u{2028}', '\u{2029}']))
    .collect()
}

pub(crate) fn frame(code: &str, line: usize, col: usize, colors: bool) -> String {
  let lines = split_lines(code);
  let start = line.saturating_sub(3);
  let end = (line + 3).min(lines.len());
  let highlighted = if colors {
    highlight(code)
  } else {
    String::new()
  };
  let shown = if colors {
    split_lines(&highlighted)
  } else {
    lines
  };
  let width = end.to_string().len();
  let paint = |style: Style, s: &str| {
    if colors {
      style.paint(s)
    } else {
      s.to_string()
    }
  };
  let mut out = vec![];
  for (i, text) in shown.iter().enumerate().take(end).skip(start) {
    let number = i + 1;
    let gutter = format!(" {number:>width$} |");
    let body = if text.is_empty() {
      String::new()
    } else {
      format!(" {text}")
    };
    if number == line {
      // Babel measures the caret's indent on the line as printed, escapes included.
      let spacing: String = text
        .encode_utf16()
        .take(col)
        .map(|u| if u == u16::from(b'\t') { '\t' } else { ' ' })
        .collect();
      let blank_gutter: String = gutter
        .chars()
        .map(|c| if c.is_ascii_digit() { ' ' } else { c })
        .collect();
      out.push(format!(
        "{}{}{body}\n {} {spacing}{}",
        paint(Style::Marker, ">"),
        paint(Style::Gutter, &gutter),
        paint(Style::Gutter, &blank_gutter),
        paint(Style::Marker, "^"),
      ));
    } else {
      out.push(format!(" {}{body}", paint(Style::Gutter, &gutter)));
    }
  }
  let frame = out.join("\n");
  if colors {
    Style::Reset.paint(&frame)
  } else {
    frame
  }
}

// ---- picocolors ------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Style {
  Keyword,
  Capitalized,
  JsxIdentifier,
  Punctuator,
  Number,
  String,
  Regex,
  Comment,
  Invalid,
  Gutter,
  Marker,
  Reset,
}

/// picocolors' `formatter(open, close, replace)`: wraps the text, and replaces each `close`
/// already in it (searched from `open.len()` on, as picocolors does) with `replace`.
fn wrap(s: &str, open: &str, close: &str, replace: &str) -> String {
  let from = open.len().min(s.len());
  match s.get(from..).and_then(|t| t.find(close)) {
    Some(i) => format!(
      "{open}{}{}{close}",
      &s[..from + i],
      s[from + i..].replace(close, replace)
    ),
    None => format!("{open}{s}{close}"),
  }
}

fn bold(s: &str) -> String {
  wrap(s, "\x1b[1m", "\x1b[22m", "\x1b[22m\x1b[1m")
}

fn fg(s: &str, code: u8) -> String {
  wrap(
    s,
    &format!("\x1b[{code}m"),
    "\x1b[39m",
    &format!("\x1b[{code}m"),
  )
}

impl Style {
  fn paint(self, s: &str) -> String {
    match self {
      Style::Keyword => fg(s, 36),
      Style::Capitalized | Style::JsxIdentifier | Style::Punctuator => fg(s, 33),
      Style::Number | Style::Regex => fg(s, 35),
      Style::String => fg(s, 32),
      Style::Comment | Style::Gutter => fg(s, 90),
      Style::Invalid => fg(&wrap(&bold(s), "\x1b[41m", "\x1b[49m", "\x1b[41m"), 37),
      Style::Marker => fg(&bold(s), 31),
      Style::Reset => wrap(s, "\x1b[0m", "\x1b[0m", "\x1b[0m"),
    }
  }
}

// ---- highlight ---------------------------------------------------------------------------------

/// `@babel/code-frame`'s `highlight`: each token in a style, split at line breaks (which become
/// `\n`), every piece painted, even an empty one.
fn highlight(text: &str) -> String {
  if text.is_empty() {
    return String::new();
  }
  let chars: Vec<char> = text.chars().collect();
  let mut out = String::with_capacity(text.len() * 2);
  let mut i = 0;
  while i < chars.len() {
    let (kind, end) = next_token(&chars, i);
    let value: String = chars[i..end].iter().collect();
    match style_of(kind, &value, &chars, i) {
      Some(style) => {
        let pieces: Vec<String> = split_lines(&value)
          .into_iter()
          .map(|p| style.paint(p))
          .collect();
        out.push_str(&pieces.join("\n"));
      },
      None => out.push_str(&value),
    }
    i = end;
  }
  out
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
  String,
  Comment,
  Regex,
  Number,
  Name,
  Punctuator,
  Whitespace,
  Invalid,
}

const KEYWORDS: [&str; 36] = [
  "break",
  "case",
  "catch",
  "continue",
  "debugger",
  "default",
  "do",
  "else",
  "finally",
  "for",
  "function",
  "if",
  "return",
  "switch",
  "throw",
  "try",
  "var",
  "const",
  "while",
  "with",
  "new",
  "this",
  "super",
  "class",
  "extends",
  "export",
  "import",
  "null",
  "true",
  "false",
  "in",
  "instanceof",
  "typeof",
  "void",
  "delete",
  // `isReservedWord(word, true)`
  "await",
];

/// Strict-mode reserved words, `enum`, and the words `@babel/code-frame` adds.
const OTHER_KEYWORDS: [&str; 16] = [
  "implements",
  "interface",
  "let",
  "package",
  "private",
  "protected",
  "public",
  "static",
  "yield",
  "enum",
  "as",
  "async",
  "from",
  "get",
  "of",
  "set",
];

/// `getTokenType` and the style it maps to.
fn style_of(kind: Kind, value: &str, chars: &[char], at: usize) -> Option<Style> {
  match kind {
    Kind::Name => {
      if KEYWORDS.contains(&value) || OTHER_KEYWORDS.contains(&value) {
        return Some(Style::Keyword);
      }
      // /^[a-z][\w-]*$/i after `<` or `</`.
      let jsx_tag = value
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && value
          .chars()
          .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
      if jsx_tag
        && ((at >= 1 && chars[at - 1] == '<')
          || (at >= 2 && chars[at - 2] == '<' && chars[at - 1] == '/'))
      {
        return Some(Style::JsxIdentifier);
      }
      // `value[0] !== value[0].toLowerCase()`, on the first UTF-16 unit.
      let first = value.chars().next()?;
      if (first as u32) < 0x1_0000 && first.to_lowercase().ne(std::iter::once(first)) {
        return Some(Style::Capitalized);
      }
      None
    },
    Kind::Punctuator => {
      if matches!(value, "(" | ")" | "[" | "]" | "{" | "}") {
        None
      } else {
        Some(Style::Punctuator)
      }
    },
    Kind::Invalid if value == "@" || value == "#" => Some(Style::Punctuator),
    Kind::Invalid => Some(Style::Invalid),
    Kind::String => Some(Style::String),
    Kind::Comment => Some(Style::Comment),
    Kind::Regex => Some(Style::Regex),
    Kind::Number => Some(Style::Number),
    Kind::Whitespace => None,
  }
}

// ---- js-tokens 4.0.0 -------------------------------------------------------------------------
//
// Its one regex, as alternatives tried in order at each position. JS regex semantics: `.` is
// anything but a line terminator, `\s` is JS white space, `\d` and `\w` are ASCII.

fn line_terminator(c: char) -> bool {
  matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn js_space(c: char) -> bool {
  matches!(
    c,
    '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
      ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
  )
}

fn word(c: char) -> bool {
  c.is_ascii_alphanumeric() || c == '_'
}

/// `[\u0080-\uFFFF]`: an astral character is two such units in JS.
fn high(c: char) -> bool {
  c as u32 >= 0x80
}

fn at(chars: &[char], i: usize) -> Option<char> {
  chars.get(i).copied()
}

/// The token at `i`: its kind and end.
fn next_token(chars: &[char], i: usize) -> (Kind, usize) {
  let c = chars[i];
  if c == '\'' || c == '"' {
    return (Kind::String, quoted(chars, i, c));
  }
  if c == '`' {
    return (Kind::String, template(chars, i));
  }
  if c == '/' {
    match at(chars, i + 1) {
      Some('/') => {
        let mut j = i + 2;
        while j < chars.len() && !line_terminator(chars[j]) {
          j += 1;
        }
        return (Kind::Comment, j);
      },
      Some('*') => {
        let mut j = i + 2;
        while j < chars.len() {
          if chars[j] == '*' && at(chars, j + 1) == Some('/') {
            return (Kind::Comment, j + 2);
          }
          j += 1;
        }
        return (Kind::Comment, j);
      },
      _ => {
        if let Some(end) = regex(chars, i) {
          return (Kind::Regex, end);
        }
      },
    }
  }
  if let Some(end) = number(chars, i) {
    return (Kind::Number, end);
  }
  if let Some(end) = name(chars, i) {
    return (Kind::Name, end);
  }
  if let Some(end) = punctuator(chars, i) {
    return (Kind::Punctuator, end);
  }
  if js_space(c) {
    let mut j = i + 1;
    while j < chars.len() && js_space(chars[j]) {
      j += 1;
    }
    return (Kind::Whitespace, j);
  }
  (Kind::Invalid, i + 1)
}

/// `(['"])(?:(?!\2|\\).|\\(?:\r\n|[\s\S]))*(\2)?`
fn quoted(chars: &[char], i: usize, q: char) -> usize {
  let mut j = i + 1;
  loop {
    match at(chars, j) {
      Some(c) if c == q => return j + 1,
      Some('\\') => match at(chars, j + 1) {
        Some('\r') if at(chars, j + 2) == Some('\n') => j += 3,
        Some(_) => j += 2,
        None => return j,
      },
      Some(c) if !line_terminator(c) => j += 1,
      _ => return j,
    }
  }
}

/// `` `(?:[^`\\$]|\\[\s\S]|\$(?!\{)|\$\{(?:[^{}]|\{[^}]*\}?)*\}?)*(`)? ``
fn template(chars: &[char], i: usize) -> usize {
  let mut j = i + 1;
  loop {
    match at(chars, j) {
      None => return j,
      Some('`') => return j + 1,
      Some('\\') => {
        if j + 1 < chars.len() {
          j += 2;
        } else {
          return j;
        }
      },
      Some('$') if at(chars, j + 1) == Some('{') => {
        j += 2;
        loop {
          match at(chars, j) {
            Some('{') => {
              j += 1;
              while j < chars.len() && chars[j] != '}' {
                j += 1;
              }
              if j < chars.len() {
                j += 1;
              }
            },
            Some('}') | None => break,
            Some(_) => j += 1,
          }
        }
        if at(chars, j) == Some('}') {
          j += 1;
        }
      },
      Some(_) => j += 1,
    }
  }
}

/// The regex alternative, with its backtracking:
/// `\/(?!\*)(?:\[(?:(?![\]\\]).|\\.)*\]|(?![\/\]\\]).|\\.)+\/` then either no flags and not
/// `\s*(?:\b|[\u0080-\uFFFF$\\'"~({]|[+\-!](?!=)|\.?\d)` next, or `[gmiyus]{1,6}\b` and not
/// `[\u0080-\uFFFF$\\]|\s*(?:[+\-*%&|^<>!=?({]|\/(?![\/*]))` next.
fn regex(chars: &[char], i: usize) -> Option<usize> {
  if at(chars, i + 1) == Some('*') {
    return None;
  }
  // The body's items from `q`, in the order the regex tries them.
  let items = |q: usize| -> [Option<usize>; 2] {
    match at(chars, q) {
      Some('[') => {
        let mut j = q + 1;
        let class = loop {
          match at(chars, j) {
            Some(']') => break Some(j + 1),
            Some('\\') => match at(chars, j + 1) {
              Some(c) if !line_terminator(c) => j += 2,
              _ => break None,
            },
            Some(c) if !line_terminator(c) => j += 1,
            _ => break None,
          }
        };
        [class, Some(q + 1)]
      },
      Some('\\') => match at(chars, q + 1) {
        Some(c) if !line_terminator(c) => [Some(q + 2), None],
        _ => [None, None],
      },
      Some(c) if c != '/' && c != ']' && !line_terminator(c) => [Some(q + 1), None],
      _ => [None, None],
    }
  };
  // Depth-first, greedy: more items before stopping. A position that failed once fails again.
  let mut failed = vec![false; chars.len() + 1];
  // (position, next option to try: 0 and 1 are items, 2 is stopping here)
  let mut stack: Vec<(usize, u8)> = vec![];
  for first in items(i + 1).into_iter().flatten() {
    stack.push((first, 0));
    while let Some(&mut (q, ref mut stage)) = stack.last_mut() {
      if failed[q] {
        stack.pop();
        continue;
      }
      let s = *stage;
      *stage += 1;
      match s {
        0 | 1 => {
          if let Some(next) = items(q)[s as usize] {
            stack.push((next, 0));
          }
        },
        2 => {
          if at(chars, q) == Some('/')
            && let Some(end) = regex_end(chars, q + 1)
          {
            return Some(end);
          }
        },
        _ => {
          failed[q] = true;
          stack.pop();
        },
      }
    }
  }
  None
}

/// What may follow a regex's closing `/` at `p`: its end, with flags.
fn regex_end(chars: &[char], p: usize) -> Option<usize> {
  let mut r = 0;
  while r < 7 && at(chars, p + r).is_some_and(|c| "gmiyus".contains(c)) {
    r += 1;
  }
  if r == 0 {
    // No flags: nothing at p, or after white space, may start a word or an operand.
    let mut k = p;
    loop {
      let c = at(chars, k);
      let blocked = match c {
        None => false,
        Some(c) => {
          word(c)
            || high(c)
            || matches!(c, '$' | '\\' | '\'' | '"' | '~' | '(' | '{')
            || (matches!(c, '+' | '-' | '!') && at(chars, k + 1) != Some('='))
            || (c == '.' && at(chars, k + 1).is_some_and(|d| d.is_ascii_digit()))
        },
      };
      if blocked {
        return None;
      }
      match c {
        Some(c) if js_space(c) => k += 1,
        _ => return Some(p),
      }
    }
  }
  if r > 6 || at(chars, p + r).is_some_and(word) {
    return None;
  }
  let e = p + r;
  if at(chars, e).is_some_and(|c| high(c) || c == '$' || c == '\\') {
    return None;
  }
  let mut k = e;
  loop {
    match at(chars, k) {
      Some(c) if "+-*%&|^<>!=?({".contains(c) => return None,
      Some('/') if !matches!(at(chars, k + 1), Some('/' | '*')) => return None,
      Some(c) if js_space(c) => k += 1,
      _ => return Some(e),
    }
  }
}

fn digits(chars: &[char], mut j: usize, ok: impl Fn(char) -> bool) -> usize {
  while at(chars, j).is_some_and(&ok) {
    j += 1;
  }
  j
}

/// `0[xX][\da-fA-F]+|0[oO][0-7]+|0[bB][01]+|(?:\d*\.\d+|\d+\.?)(?:[eE][+-]?\d+)?`
fn number(chars: &[char], i: usize) -> Option<usize> {
  if chars[i] == '0' {
    let radix: Option<fn(char) -> bool> = match at(chars, i + 1) {
      Some('x' | 'X') => Some(|c: char| c.is_ascii_hexdigit()),
      Some('o' | 'O') => Some(|c: char| ('0'..='7').contains(&c)),
      Some('b' | 'B') => Some(|c: char| c == '0' || c == '1'),
      _ => None,
    };
    if let Some(ok) = radix {
      let end = digits(chars, i + 2, ok);
      if end > i + 2 {
        return Some(end);
      }
    }
  }
  let dec = |c: char| c.is_ascii_digit();
  let int_end = digits(chars, i, dec);
  let mut end = if at(chars, int_end) == Some('.') && at(chars, int_end + 1).is_some_and(dec) {
    digits(chars, int_end + 1, dec)
  } else if int_end > i {
    if at(chars, int_end) == Some('.') {
      int_end + 1
    } else {
      int_end
    }
  } else {
    return None;
  };
  if matches!(at(chars, end), Some('e' | 'E')) {
    let mut k = end + 1;
    if matches!(at(chars, k), Some('+' | '-')) {
      k += 1;
    }
    let exp_end = digits(chars, k, dec);
    if exp_end > k {
      end = exp_end;
    }
  }
  Some(end)
}

/// `(?!\d)(?:(?!\s)[$\w\u0080-\uFFFF]|\\u[\da-fA-F]{4}|\\u\{[\da-fA-F]+\})+`
fn name(chars: &[char], i: usize) -> Option<usize> {
  if chars[i].is_ascii_digit() {
    return None;
  }
  let mut j = i;
  loop {
    match at(chars, j) {
      Some(c) if (c == '$' || word(c) || high(c)) && !js_space(c) => j += 1,
      Some('\\') if at(chars, j + 1) == Some('u') => {
        if (0..4).all(|k| at(chars, j + 2 + k).is_some_and(|c| c.is_ascii_hexdigit())) {
          j += 6;
        } else if at(chars, j + 2) == Some('{') {
          let end = digits(chars, j + 3, |c| c.is_ascii_hexdigit());
          if end > j + 3 && at(chars, end) == Some('}') {
            j = end + 1;
          } else {
            break;
          }
        } else {
          break;
        }
      },
      _ => break,
    }
  }
  (j > i).then_some(j)
}

/// `--|\+\+|&&|\|\||=>|\.{3}|(?:[+\-\/%&|^]|\*{1,2}|<{1,2}|>{1,3}|!=?|={1,2})=?|[?~.,:;[\](){}]`
fn punctuator(chars: &[char], i: usize) -> Option<usize> {
  let c = chars[i];
  let n = at(chars, i + 1);
  match (c, n) {
    ('-', Some('-'))
    | ('+', Some('+'))
    | ('&', Some('&'))
    | ('|', Some('|'))
    | ('=', Some('>')) => {
      return Some(i + 2);
    },
    ('.', Some('.')) if at(chars, i + 2) == Some('.') => return Some(i + 3),
    _ => {},
  }
  let run = |ch: char, max: usize| {
    let mut k = 0;
    while k < max && at(chars, i + k) == Some(ch) {
      k += 1;
    }
    k
  };
  let op = match c {
    '+' | '-' | '/' | '%' | '&' | '|' | '^' => 1,
    '*' => run('*', 2),
    '<' => run('<', 2),
    '>' => run('>', 3),
    '!' => {
      if n == Some('=') {
        2
      } else {
        1
      }
    },
    '=' => run('=', 2),
    _ => 0,
  };
  if op > 0 {
    let end = i + op;
    return Some(if at(chars, end) == Some('=') {
      end + 1
    } else {
      end
    });
  }
  "?~.,:;[](){}".contains(c).then_some(i + 1)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn plain_frames_match_babel() {
    assert_eq!(
      frame(
        "let q = 1;\nlet q = 2;\nexport const a = 'red';\n",
        2,
        4,
        false
      ),
      "  1 | let q = 1;\n> 2 | let q = 2;\n    |     ^\n  3 | export const a = 'red';\n  4 |"
    );
  }

  #[test]
  fn colored_frames_match_babel() {
    // Recorded from @babel/code-frame 7.27.1 with FORCE_COLOR=1.
    assert_eq!(
      frame("break;\nexport const a = \"red\";\n", 1, 0, true),
      "\u{1b}[0m\u{1b}[31m\u{1b}[1m>\u{1b}[22m\u{1b}[39m\u{1b}[90m 1 |\u{1b}[39m \u{1b}[36mbreak\u{1b}[39m\u{1b}[33m;\u{1b}[39m\n \u{1b}[90m   |\u{1b}[39m \u{1b}[31m\u{1b}[1m^\u{1b}[22m\u{1b}[39m\n \u{1b}[90m 2 |\u{1b}[39m \u{1b}[36mexport\u{1b}[39m \u{1b}[36mconst\u{1b}[39m a \u{1b}[33m=\u{1b}[39m \u{1b}[32m\"red\"\u{1b}[39m\u{1b}[33m;\u{1b}[39m\n \u{1b}[90m 3 |\u{1b}[39m\u{1b}[0m"
    );
  }

  /// Frames of real sources and tricky snippets, against `@babel/code-frame` in the Node that
  /// runs the tests (skipped without Node or the repository's node_modules).
  #[test]
  fn frames_match_babel_code_frame() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../..");
    let mut sources: Vec<String> = [
      "a = b / c / d; e = /re[/]x/gi.test(f) ? 1 : -1;\nconst g = `t ${h + `n ${i}`} {j}`; // c\n",
      "x = y\n/re/.exec(z)\n/* open\n  comment */ <Foo bar=\"1\">{'s'}</Foo>; </div>\n",
      "\tlet tab = 0x1F + 0o7 + 0b1 + 1.5e-3 + .5 + 5. ;\r\nif (a !== b && c >>>= 2) @dec #priv\r\n",
      "'unterminated\n\"esc \\\" q\" + 'line\\\ncont' ++ -- ... => ?? ?. **=\n\u{2028}after\u{2029}x",
      "const É = 'ü'; ünïcode + \\u0061bc + \\u{62}c; 𝒳 = 1; ⅰ++;\nawait yield let static enum as of get set async from",
      "a = 1 /2/ 3; b = c /d/i; e = (/f/) + /g/ /h/; i = /[/ ]/; j = /k/m\n.l; m = /\\//;\n",
      "",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for dir in [
      "packages/@stylexjs/oxc-plugin/tests/flow/fixtures",
      "packages/@stylexjs/oxc-plugin/js",
      "packages/@stylexjs/babel-plugin/src/utils",
    ] {
      let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
        continue;
      };
      let mut files: Vec<_> = entries.flatten().map(|e| e.path()).collect();
      files.sort();
      for f in files
        .into_iter()
        .filter(|f| f.extension().is_some_and(|e| e == "js"))
      {
        if let Ok(text) = std::fs::read_to_string(&f) {
          sources.push(text);
        }
      }
    }
    let mut cases = vec![];
    for code in &sources {
      let n = split_lines(code).len();
      for line in [1, n / 2 + 1, n.max(1)] {
        let len = split_lines(code)
          .get(line - 1)
          .map_or(0, |l| l.encode_utf16().count());
        for col in [0, len / 2, len] {
          for colors in [false, true] {
            cases.push((code.as_str(), line, col, colors));
          }
        }
      }
    }
    let input: Vec<String> = cases
      .iter()
      .map(|(code, line, col, colors)| {
        serde_json::json!({ "code": code, "line": line, "col": col, "colors": colors }).to_string()
      })
      .collect();
    let script = format!(
      "let cf; try {{ cf = require(require.resolve('@babel/code-frame', {{ paths: [{:?}] }})); }} catch {{ process.exit(0); }}\n\
       const lines = require('fs').readFileSync(0, 'utf8').split('\\n').filter(Boolean);\n\
       for (const l of lines) {{ const c = JSON.parse(l); console.log(JSON.stringify(cf.codeFrameColumns(c.code, {{ start: {{ line: c.line, column: c.col + 1 }} }}, {{ highlightCode: c.colors, forceColor: c.colors }}))); }}",
      root
        .join("packages/@stylexjs/babel-plugin")
        .to_string_lossy()
    );
    let Some(out) = crate::node_check::run(&script, &input) else {
      return;
    };
    if out.is_empty() {
      eprintln!("no @babel/code-frame; skipped");
      return;
    }
    let mut bad = 0;
    for ((code, line, col, colors), want) in cases.iter().zip(&out) {
      let want: String = serde_json::from_str(want).unwrap();
      let ours = frame(code, *line, *col, *colors);
      if ours != want {
        bad += 1;
        if bad <= 3 {
          eprintln!(
            "{line}:{col} colors={colors} in {:?}\nbabel {want:?}\noxs   {ours:?}",
            &code[..code.len().min(80)]
          );
        }
      }
    }
    assert_eq!(bad, 0, "{bad} of {} frames differ", cases.len());
  }

  #[test]
  fn tokens_follow_js_tokens() {
    let kinds = |s: &str| {
      let chars: Vec<char> = s.chars().collect();
      let mut i = 0;
      let mut out = vec![];
      while i < chars.len() {
        let (k, e) = next_token(&chars, i);
        out.push((k, chars[i..e].iter().collect::<std::string::String>()));
        i = e;
      }
      out
    };
    use Kind::*;
    assert_eq!(
      kinds("a = /[/]/g.x"),
      vec![
        (Name, "a".into()),
        (Whitespace, " ".into()),
        (Punctuator, "=".into()),
        (Whitespace, " ".into()),
        (Regex, "/[/]/g".into()),
        (Punctuator, ".".into()),
        (Name, "x".into()),
      ]
    );
    // A division, not a regex: a word follows the second slash.
    assert_eq!(kinds("a / b / c")[2], (Punctuator, "/".into()));
    assert_eq!(kinds("1.5e3.x")[0], (Number, "1.5e3".into()));
    assert_eq!(kinds("0x")[0], (Number, "0".into()));
    assert_eq!(kinds("`a${b}c`")[0], (String, "`a${b}c`".into()));
    assert_eq!(kinds("a >>>= b")[2], (Punctuator, ">>>=".into()));
    assert_eq!(kinds("'abc\ndef'")[0], (String, "'abc".into()));
  }
}
