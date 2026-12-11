//! String order of the Babel plugin since #2066 (`shared/utils/compare-strings.js`).
//!
//! JavaScript compares strings by UTF-16 code units, both with `<` and in a bare `.sort()`.
//! UTF-8 byte order differs from that for supplementary characters against U+E000..U+FFFF, so
//! `str::cmp` is not a substitute.

use std::cmp::Ordering;

/// `compareStrings`: UTF-16 code unit order.
#[inline]
pub fn compare_strings(a: &str, b: &str) -> Ordering {
  crate::utils::lone::units(a).cmp(crate::utils::lone::units(b))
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
