//! Literals: the `raw` text when present, else SWC's own spelling.

use std::fmt::Write;

use oxc_ast::ast::*;

use super::{P, Prec};

impl P<'_> {
  pub(crate) fn str_lit(&mut self, s: &StringLiteral<'_>) {
    if let Some(raw) = &s.raw {
      self.p(raw.as_str());
      return;
    }
    let (quote, value) = quoted(
      s.value.chars().map(|c| c.to_u32()),
      s.value.as_bytes().len(),
    );
    let quote = if quote == '"' { "\"" } else { "'" };
    self.p(quote);
    self.p(&value);
    self.p(quote);
  }

  pub(crate) fn bigint(&mut self, b: &BigIntLiteral<'_>) {
    match &b.raw {
      Some(raw) => self.p(raw.as_str()),
      None => {
        self.p(b.value.as_str());
        self.p("n");
      },
    }
  }

  pub(crate) fn regex(&mut self, r: &RegExpLiteral<'_>) {
    if let Some(raw) = &r.raw {
      self.p(raw.as_str());
      return;
    }
    self.p("/");
    self.p(r.regex.pattern.text.as_str());
    self.p("/");
    self.p(&r.regex.flags.to_string());
  }

  /// `emit_num_lit_expr`. Returns whether a following `.` needs a second
  /// dot (`1..toString`), when `detect_dot` is set.
  pub(crate) fn num_lit_expr(
    &mut self,
    num: &NumericLiteral<'_>,
    prec: Prec,
    detect_dot: bool,
  ) -> bool {
    if num.value.is_finite() || num.raw.is_some() {
      return self.num_lit(num, detect_dot);
    }
    let requires_parens = prec >= Prec::Multiplicative;
    let (text, wrap) = if num.value.is_nan() {
      ("0 / 0", requires_parens)
    } else if num.value.is_sign_positive() {
      if requires_parens {
        ("2e308", false)
      } else {
        ("1 / 0", false)
      }
    } else {
      ("-1 / 0", requires_parens)
    };
    if wrap {
      self.p("(");
    }
    self.p(text);
    if wrap {
      self.p(")");
    }
    false
  }

  /// `emit_num_lit_internal` for readable output.
  pub(crate) fn num_lit(&mut self, num: &NumericLiteral<'_>, detect_dot: bool) -> bool {
    num_text(
      self,
      num.value,
      num.raw.as_ref().map(|r| r.as_str()),
      detect_dot,
    )
  }
}

pub(crate) fn num_text(p: &mut P<'_>, value: f64, raw: Option<&str>, detect_dot: bool) -> bool {
  if value.is_infinite() && raw.is_none() {
    p.p(&print_f64(value));
    return false;
  }
  match raw {
    Some(raw) => {
      p.p(raw);
      if !detect_dot {
        return false;
      }
      let stripped = raw.replace('_', "");
      if stripped.bytes().all(|c| c.is_ascii_digit()) {
        let bytes = stripped.as_bytes();
        return !(bytes.len() >= 2 && bytes[0] == b'0');
      }
      false
    },
    None => {
      let value = print_f64(value);
      p.p(&value);
      detect_dot && !value.contains('.') && !value.contains('e')
    },
  }
}

/// SWC's `f64::print`: `-0` and `0` as Rust spells them, else the ECMAScript
/// `Number::toString` spelling.
pub(crate) fn print_f64(value: f64) -> String {
  if value == 0.0 {
    return value.to_string();
  }
  let mut buffer = dragonbox_ecma::Buffer::new();
  buffer.format(value).to_string()
}

/// `get_quoted_utf16` for readable output (target latest, not ASCII-only),
/// over the string's code points (lone surrogates included).
pub(crate) fn quoted(points: impl Iterator<Item = u32> + Clone, len: usize) -> (char, String) {
  let (mut single, mut double) = (0usize, 0usize);
  for u in points.clone() {
    match u {
      0x27 => single += 1,
      0x22 => double += 1,
      _ => {},
    }
  }
  let quote = if double > single { '\'' } else { '"' };
  let mut buf = String::with_capacity(len + 2);
  let mut iter = points.peekable();
  while let Some(u) = iter.next() {
    match u {
      0x00 => {
        if matches!(iter.peek(), Some(x) if (0x30..=0x39).contains(x)) {
          buf.push_str("\\x00");
        } else {
          buf.push_str("\\0");
        }
      },
      0x08 => buf.push_str("\\b"),
      0x0c => buf.push_str("\\f"),
      0x0a => buf.push_str("\\n"),
      0x0d => buf.push_str("\\r"),
      0x0b => buf.push_str("\\v"),
      0x09 => buf.push('\t'),
      0x5c => buf.push_str("\\\\"),
      _ if u == quote as u32 => {
        buf.push('\\');
        buf.push(quote);
      },
      0x01..=0x0f => {
        let _ = write!(buf, "\\x0{u:x}");
      },
      0x10..=0x1f => {
        let _ = write!(buf, "\\x{u:x}");
      },
      0x2028 => buf.push_str("\\u2028"),
      0x2029 => buf.push_str("\\u2029"),
      0xfeff => buf.push_str("\\uFEFF"),
      0xd800..=0xdfff => {
        let _ = write!(buf, "\\u{u:04X}");
      },
      _ => buf.push(char::from_u32(u).unwrap_or('\u{fffd}')),
    }
  }
  (quote, buf)
}
