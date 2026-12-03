use std::cmp::Ordering;

/// Order strings by UTF-16 code unit, like upstream's `compareStrings` and a bare `.sort()`.
///
/// UTF-8 byte order already matches for ASCII. It differs from UTF-16 only when a supplementary
/// character meets one in `U+E000..=U+FFFF`, so non-ASCII pairs compare their code units.
pub fn compare_strings(a: &str, b: &str) -> Ordering {
  if a.is_ascii() && b.is_ascii() {
    return a.cmp(b);
  }

  a.encode_utf16().cmp(b.encode_utf16())
}

/// [`compare_strings`] with `default` first, like upstream's `compareStringsWithDefaultFirst`.
pub fn compare_strings_with_default_first(a: &str, b: &str) -> Ordering {
  match (a == "default", b == "default") {
    (true, true) => Ordering::Equal,
    (true, false) => Ordering::Less,
    (false, true) => Ordering::Greater,
    (false, false) => compare_strings(a, b),
  }
}
