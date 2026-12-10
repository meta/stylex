use crate::utils::pre_rule::{at_rule_comparator, pseudo_comparator, sort_at_rules, sort_pseudos};
use std::cmp::Ordering;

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

/// Asserts both directions, so a comparator answering `Less` to both fails.
fn precedes(a: &str, b: &str) {
  assert_eq!(pseudo_comparator(a, b), Ordering::Less, "{a} before {b}");
  assert_eq!(pseudo_comparator(b, a), Ordering::Greater, "{b} after {a}");
}

// ── pseudo_comparator: UTF-16 code units since #2066 ──

#[test]
fn pseudos_sort_by_code_unit() {
  // `localeCompare` put lowercase first and ignored case at primary strength. Code units do not.
  precedes(":AbC", ":aBc");
  precedes(":Z", ":a");
  // `-` (0x2D) sorts before `:` (0x3A) and letters.
  precedes("-x", ":a");
  // A prefix comes first.
  precedes(":hover", ":hovered");
  // Supplementary characters sort by their high surrogate, below U+E000..U+FFFF.
  precedes(":\u{1F600}", ":\u{FF5E}");
}

#[test]
fn pseudo_default_comes_first() {
  precedes("default", ":active");
  assert_eq!(pseudo_comparator("default", "default"), Ordering::Equal);
}

// ── sort_at_rules ────────────────────────────────────────────────────

#[test]
fn at_rules_sort_by_code_unit() {
  let sorted = sort_at_rules(&[
    "@supports (a:b)".into(),
    "@media print".into(),
    "@Media x".into(),
    "@container c".into(),
  ]);
  assert_eq!(
    sorted,
    vec![
      "@Media x",
      "@container c",
      "@media print",
      "@supports (a:b)"
    ]
  );
}

#[test]
fn at_rule_comparator_is_antisymmetric() {
  let keys = [
    "default",
    "default",
    "@media print",
    "@supports (a:b)",
    "@layer x",
    "@\u{1F600}",
    "@\u{FF5E}",
  ];

  for left in keys {
    for right in keys {
      assert_eq!(
        at_rule_comparator(left, right).reverse(),
        at_rule_comparator(right, left),
        "{left:?} against {right:?} is not antisymmetric"
      );
    }
  }
}
