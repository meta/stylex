//! Lone surrogates. JS strings can hold UTF-16 code units that are not part of a pair, and Rust
//! strings cannot. While a transform needs them (`is_on`), each lone surrogate U+D800..U+DFFF
//! is stored as the private-use character `BASE + (unit - 0xD800)` (U+10F800..U+10FFFF), one
//! `char` for one code unit. Code that measures, indexes, hashes or orders JS strings reads
//! code units through `units`, which maps them back. The host converts them back to code units
//! when strings cross into JS. Input that already holds characters in that range is refused
//! while lone surrogates are in use, so the mapping is never ambiguous.

use std::cell::Cell;

pub const BASE: u32 = 0x10_F800;

thread_local! {
  static ON: Cell<bool> = const { Cell::new(false) };
}

/// Whether strings may hold mapped lone surrogates on this thread.
#[inline]
pub fn is_on() -> bool {
  ON.with(Cell::get)
}

/// Sets the mode and returns the previous one.
pub fn set(on: bool) -> bool {
  ON.with(|c| c.replace(on))
}

/// The character that stands for lone surrogate `unit`.
#[inline]
pub fn encode(unit: u16) -> char {
  char::from_u32(BASE + u32::from(unit) - 0xD800).unwrap()
}

/// The lone surrogate `c` stands for, while the mode is on.
#[inline]
pub fn unit(c: char) -> Option<u16> {
  let n = c as u32;
  (n >= BASE && is_on()).then(|| (n - BASE + 0xD800) as u16)
}

/// True when `s` holds a character in the mapped range, whatever the mode.
pub fn has_mapped_range(s: &str) -> bool {
  // U+10F800..U+10FFFF is F4 8F A0..BF xx in UTF-8.
  let b = s.as_bytes();
  b.len() >= 4
    && b
      .windows(3)
      .any(|w| w[0] == 0xF4 && w[1] == 0x8F && w[2] >= 0xA0)
}

/// The string's UTF-16 code units as JS sees them.
pub fn units(s: &str) -> Units<'_> {
  Units {
    chars: s.chars(),
    pending: None,
    on: is_on() && has_mapped_range(s),
  }
}

pub struct Units<'a> {
  chars: std::str::Chars<'a>,
  pending: Option<u16>,
  on: bool,
}

impl Iterator for Units<'_> {
  type Item = u16;

  #[inline]
  fn next(&mut self) -> Option<u16> {
    if let Some(u) = self.pending.take() {
      return Some(u);
    }
    let c = self.chars.next()?;
    let n = c as u32;
    if self.on && n >= BASE {
      return Some((n - BASE + 0xD800) as u16);
    }
    let mut buf = [0u16; 2];
    let e = c.encode_utf16(&mut buf);
    if e.len() == 2 {
      self.pending = Some(e[1]);
    }
    Some(e[0])
  }
}

/// A string from UTF-16 code units. Lone surrogates are mapped, which turns the mode on.
pub fn from_units(units: &[u16]) -> String {
  let mut out = String::with_capacity(units.len());
  for r in char::decode_utf16(units.iter().copied()) {
    match r {
      Ok(c) => out.push(c),
      Err(e) => {
        set(true);
        out.push(encode(e.unpaired_surrogate()));
      },
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn round_trip() {
    let prev = set(false);
    let s = from_units(&[0x61, 0xD83D, 0xDE00, 0xD800, 0x62, 0xDC00]);
    assert!(is_on());
    assert_eq!(
      units(&s).collect::<Vec<_>>(),
      [0x61, 0xD83D, 0xDE00, 0xD800, 0x62, 0xDC00]
    );
    assert_eq!(s.chars().count(), 5);
    set(prev);
  }

  #[test]
  fn off_means_plain_utf16() {
    let prev = set(false);
    let s = "\u{10F800}";
    assert!(has_mapped_range(s));
    assert_eq!(units(s).count(), 2);
    assert_eq!(unit('\u{10F800}'), None);
    set(prev);
  }
}
