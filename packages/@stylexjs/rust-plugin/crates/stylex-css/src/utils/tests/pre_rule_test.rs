use std::cmp::Ordering;

use crate::utils::{
  compare_strings::{compare_strings, compare_strings_with_default_first},
  pre_rule::{at_rule_comparator, pseudo_comparator, sort_at_rules, sort_pseudos},
};

// ── sort_pseudos ─────────────────────────────────────────────────────

#[test]
fn sort_pseudos_interleaved() {
  let result = sort_pseudos(&[
    ":hover".into(),
    "::before".into(),
    ":focus".into(),
    ":active".into(),
    "::after".into(),
  ]);
  assert_eq!(
    result,
    vec![":hover", "::before", ":active", ":focus", "::after"]
  );
}

// ── UTF-16 code unit order (upstream `compareStrings`, #2066) ──

/// Asserts both directions, so a comparator answering `Less` to both fails.
fn precedes(compare: fn(&str, &str) -> Ordering, a: &str, b: &str) {
  assert_eq!(compare(a, b), Ordering::Less, "{a:?} before {b:?}");
  assert_eq!(compare(b, a), Ordering::Greater, "{b:?} after {a:?}");
}

#[test]
fn uppercase_sorts_before_lowercase_by_code_unit() {
  // `localeCompare` put `:aBc` first; code units put every uppercase letter first.
  precedes(pseudo_comparator, ":AbC", ":aBc");
  precedes(pseudo_comparator, ":Z", ":a");
  precedes(pseudo_comparator, ":-x", ":_x");
}

#[test]
fn supplementary_characters_sort_by_surrogate_not_code_point() {
  // U+1F600 is `D83D DE00` in UTF-16, below U+FFFD; UTF-8 byte order says the opposite.
  precedes(compare_strings, "\u{1F600}", "\u{FFFD}");
  precedes(compare_strings, "a\u{1F600}", "a\u{E000}");
  precedes(compare_strings, "\u{E9}", "\u{FFFD}");
}

#[test]
fn default_comes_first_and_ties_with_itself() {
  let compare = compare_strings_with_default_first;
  assert_eq!(compare("default", "default"), Ordering::Equal);
  precedes(compare, "default", ":active");
  precedes(compare, "default", "");
  precedes(pseudo_comparator, "default", ":hover");
}

#[test]
fn at_rules_sort_by_code_unit_without_a_default_arm() {
  // Upstream `sortAtRules` is a bare `.sort()`.
  precedes(at_rule_comparator, "@media print", "@supports (a:b)");
  precedes(at_rule_comparator, "@Media x", "@media x");
  precedes(at_rule_comparator, "@media print", "default");
  assert_eq!(
    sort_at_rules(&["@supports (a:b)".into(), "@media \u{FFFD}".into(), "@media \u{1F600}".into()]),
    vec!["@media \u{1F600}", "@media \u{FFFD}", "@supports (a:b)"]
  );
}

#[test]
fn comparators_are_antisymmetric() {
  let keys = [
    "default", "default", "", ":a", ":A", "@media print", "\u{1F600}", "\u{FFFD}", "\u{E000}", "é",
  ];
  for compare in [compare_strings, compare_strings_with_default_first] {
    for left in keys {
      for right in keys {
        assert_eq!(compare(left, right).reverse(), compare(right, left), "{left:?} vs {right:?}");
      }
    }
  }
}
