//! String order of the Babel plugin since #2066 (`shared/utils/compare-strings.js`).
//!
//! JavaScript compares strings by UTF-16 code units, both with `<` and in a bare `.sort()`.
//! UTF-8 byte order differs from that for supplementary characters against U+E000..U+FFFF, so
//! `str::cmp` is not a substitute.

use std::cmp::Ordering;

/// `compareStrings`: UTF-16 code unit order.
///
/// Byte order up to the first character that differs. From there code point order is UTF-16
/// order unless both characters are at least U+D800 and one is outside the BMP (or a mapped
/// lone surrogate); only then are the rest of both strings compared as code units.
#[inline]
pub fn compare_strings(a: &str, b: &str) -> Ordering {
  let Some(i) = first_difference(a.as_bytes(), b.as_bytes()) else {
    return a.len().cmp(&b.len());
  };
  // The bytes before `i` are equal, so both strings have a character boundary at `start`.
  let start = a.floor_char_boundary(i);
  let (ca, cb) = (a[start..].chars().next(), b[start..].chars().next());
  let (Some(ca), Some(cb)) = (ca, cb) else {
    return Ordering::Equal;
  };
  let (x, y) = (ca as u32, cb as u32);
  if x < 0xD800 || y < 0xD800 || (x < 0x1_0000 && y < 0x1_0000) {
    return x.cmp(&y);
  }
  crate::utils::lone::units(&a[start..]).cmp(crate::utils::lone::units(&b[start..]))
}

/// The index of the first byte where `a` and `b` differ, eight bytes at a time.
#[inline]
fn first_difference(a: &[u8], b: &[u8]) -> Option<usize> {
  let n = a.len().min(b.len());
  let (a, b) = (&a[..n], &b[..n]);
  let mut i = 0;
  while i + 8 <= n {
    let x = u64::from_le_bytes(a[i..i + 8].try_into().unwrap());
    let y = u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
    if x != y {
      return Some(i + ((x ^ y).trailing_zeros() / 8) as usize);
    }
    i += 8;
  }
  (i..n).find(|&k| a[k] != b[k])
}

/// `compareStringsWithDefaultFirst`: `default` first, then UTF-16 code unit order.
#[inline]
pub fn compare_strings_with_default_first(a: &str, b: &str) -> Ordering {
  match (a == "default", b == "default") {
    (true, false) => Ordering::Less,
    (false, true) => Ordering::Greater,
    _ => compare_strings(a, b),
  }
}

/// A bare JavaScript `.sort()` on strings. Stable, like `Array.prototype.sort`.
pub fn sort_strings<S: AsRef<str>>(items: &mut [S]) {
  items.sort_by(|a, b| compare_strings(a.as_ref(), b.as_ref()));
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::utils::lone;

  #[test]
  fn matches_code_unit_order() {
    let chars = [
      "",
      "a",
      "b",
      "z",
      "\u{7F}",
      "\u{80}",
      "é",
      "\u{D7FF}",
      "\u{E000}",
      "\u{FFFF}",
      "\u{10000}",
      "😀",
      "\u{10F7FF}",
      "\u{10F800}",
      "\u{10FBFF}",
      "\u{10FC00}",
      "\u{10FFFF}",
    ];
    let mut strings = vec![];
    for x in chars {
      for y in chars {
        strings.push(format!("{x}{y}"));
        strings.push(format!("p{x}q{y}"));
      }
    }
    for on in [false, true] {
      let was = lone::set(on);
      for a in &strings {
        for b in &strings {
          let expected = lone::units(a).cmp(lone::units(b));
          assert_eq!(compare_strings(a, b), expected, "{a:?} {b:?} lone {on}");
        }
      }
      lone::set(was);
    }
  }
}
