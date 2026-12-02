//! Literals: the `raw` text when present, else SWC's own spelling.

use std::fmt::Write;

use swc_core::ecma::ast::*;

use super::{Emitter, Prec, R};

impl Emitter {
  pub(crate) fn lit(&mut self, lit: &Lit) -> R {
    match lit {
      Lit::Bool(b) => self.p(if b.value { "true" } else { "false" }),
      Lit::Null(_) => self.p("null"),
      Lit::Str(s) => self.str_lit(s),
      Lit::BigInt(b) => self.bigint(b),
      Lit::Num(n) => {
        self.num_lit_expr(n, Prec::Lowest, false)?;
      },
      Lit::Regex(r) => {
        self.p("/");
        self.p(&r.exp);
        self.p("/");
        self.p(&r.flags);
      },
      Lit::JSXText(t) => self.p(&t.raw),
      #[allow(unreachable_patterns)]
      _ => anyhow::bail!("unknown literal"),
    }
    Ok(())
  }

  pub(crate) fn str_lit(&mut self, s: &Str) {
    if let Some(raw) = &s.raw {
      self.p(raw);
      return;
    }
    let (quote, value) = quoted(&s.value);
    let quote = if quote == '"' { "\"" } else { "'" };
    self.p(quote);
    self.p(&value);
    self.p(quote);
  }

  pub(crate) fn bigint(&mut self, b: &BigInt) {
    match &b.raw {
      Some(raw) => self.p(raw),
      None => {
        self.p(&b.value.to_string());
        self.p("n");
      },
    }
  }

  /// `emit_num_lit_expr`. Returns whether a following `.` needs a second
  /// dot (`1..toString`), when `detect_dot` is set.
  pub(crate) fn num_lit_expr(
    &mut self,
    num: &Number,
    prec: Prec,
    detect_dot: bool,
  ) -> anyhow::Result<bool> {
    if num.value.is_finite() || num.raw.is_some() {
      return Ok(self.num_lit(num, detect_dot));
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
    Ok(false)
  }

  /// `emit_num_lit_internal` for readable output.
  pub(crate) fn num_lit(&mut self, num: &Number, detect_dot: bool) -> bool {
    if num.value.is_infinite() && num.raw.is_none() {
      self.p(&print_f64(num.value));
      return false;
    }
    match &num.raw {
      Some(raw) => {
        self.p(raw);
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
        let value = print_f64(num.value);
        self.p(&value);
        detect_dot && !value.contains('.') && !value.contains('e')
      },
    }
  }
}

/// SWC's `f64::print`: `-0` and `0` as Rust spells them, else the ECMAScript
/// `Number::toString` spelling.
fn print_f64(value: f64) -> String {
  if value == 0.0 {
    return value.to_string();
  }
  let mut buffer = dragonbox_ecma::Buffer::new();
  buffer.format(value).to_string()
}

/// `get_quoted_utf16` for readable output (target latest, not ASCII-only).
fn quoted(v: &swc_core::ecma::atoms::Wtf8Atom) -> (char, String) {
  let (mut single, mut double) = (0usize, 0usize);
  for c in v.code_points() {
    match c.to_u32() {
      0x27 => single += 1,
      0x22 => double += 1,
      _ => {},
    }
  }
  let quote = if double > single { '\'' } else { '"' };
  let mut buf = String::with_capacity(v.len() + 2);
  let mut iter = v.code_points().peekable();
  while let Some(c) = iter.next() {
    let u = c.to_u32();
    match u {
      0x00 => {
        if matches!(iter.peek(), Some(x) if (0x30..=0x39).contains(&x.to_u32())) {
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
