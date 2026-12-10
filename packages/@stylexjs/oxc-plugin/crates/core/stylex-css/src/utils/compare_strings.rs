//! String order of the Babel plugin since #2066 (`shared/utils/compare-strings.js`).
//!
//! JavaScript compares strings by UTF-16 code units, both with `<` and in a bare `.sort()`.
//! UTF-8 byte order differs from that for supplementary characters against U+E000..U+FFFF, so
//! `str::cmp` is not a substitute.

use std::cmp::Ordering;

/// `compareStrings`: UTF-16 code unit order.
#[inline]
pub fn compare_strings(a: &str, b: &str) -> Ordering {
  stylex_utils::lone::units(a).cmp(stylex_utils::lone::units(b))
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

  #[test]
  fn code_units_not_bytes() {
    // U+1F600 is a surrogate pair (0xD83D ...), below U+FF5E in UTF-16 but above it in UTF-8.
    assert_eq!(compare_strings("\u{1F600}", "\u{FF5E}"), Ordering::Less);
    assert_eq!("\u{1F600}".cmp("\u{FF5E}"), Ordering::Greater);
  }

  #[test]
  fn ascii_is_plain_code_unit_order() {
    // Uppercase before lowercase and `-` before letters, unlike `localeCompare`.
    assert_eq!(compare_strings("Z", "a"), Ordering::Less);
    assert_eq!(compare_strings("-webkit-x", "a"), Ordering::Less);
    assert_eq!(compare_strings("ab", "a"), Ordering::Greater);
    assert_eq!(compare_strings("a", "a"), Ordering::Equal);
  }

  #[test]
  fn default_first_is_a_total_order() {
    assert_eq!(
      compare_strings_with_default_first("default", "default"),
      Ordering::Equal
    );
    assert_eq!(
      compare_strings_with_default_first("default", "@media"),
      Ordering::Less
    );
    assert_eq!(
      compare_strings_with_default_first("@media", "default"),
      Ordering::Greater
    );
    assert_eq!(
      compare_strings_with_default_first("@media", "@supports"),
      Ordering::Less
    );
  }

  #[test]
  fn sort_strings_matches_js_sort() {
    let mut v = vec!["b", "\u{FF5E}", "B", "\u{1F600}", "a"];
    sort_strings(&mut v);
    assert_eq!(v, vec!["B", "a", "b", "\u{1F600}", "\u{FF5E}"]);
  }
}
