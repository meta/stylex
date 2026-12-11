//! Value normalization asserted against the reference compiler's own output.
//!
//! Enters through [`normalize_value`], not `normalize_css_property_value`, so the compiler's extra
//! guards (unclosed comment, nesting budget, terminators) are excluded; those are covered in
//! `value_normalization_parity_test.rs`. Reference-compiler defects are reproduced, not corrected:
//! hash parity outranks local correctness.

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::constants::messages::{LINT_IMPORTANT_NOT_LAST, LINT_VALUE_HAS_NO_TOKENS};
use crate::structures::stylex_state_options::StyleXStateOptions;

use crate::css::{
  normalize_value::normalize_value,
  tests::support::{default_options, panic_message},
};

/// (value, property, reference-compiler declaration text).
type Case = (&'static str, &'static str, &'static str);

fn check(cases: &[Case]) {
  check_with(cases, &default_options());
}

fn check_with(cases: &[Case], options: &StyleXStateOptions) {
  for (value, key, expected) in cases {
    let actual = normalize_value(value, key, options);

    assert_eq!(&actual, expected, "normalizing `{key}: {value}`");
  }
}

/// Asserts `value` is rejected for `key` with a message containing `expected`.
fn rejects(value: &str, key: &str, expected: &str) {
  let options = default_options();
  let result = catch_unwind(AssertUnwindSafe(|| normalize_value(value, key, &options)));
  let message = panic_message(result);

  assert!(
    message.contains(expected),
    "expected `{key}: {value}` to be rejected with `{expected}`, got: {message}"
  );
}

// ── The importance annotation ──

/// The annotation is matched case-sensitively.
#[test]
fn leaves_an_annotation_with_nothing_to_remove_before_it() {
  check(&[
    ("!important", "color", "!important"),
    ("a,!important", "color", "a,!important"),
    ("red !IMPORTANT", "color", "red !IMPORTANT"),
  ]);
}

#[test]
fn rejects_an_annotation_inside_a_function_that_is_not_the_last_token() {
  for value in ["a b calc(x !important) d", "calc(x !important) a b"] {
    rejects(value, "color", LINT_IMPORTANT_NOT_LAST);
  }
}

// ── Numeric spelling: the silent-divergence surface ──

/// `1e400` parses to infinity, not below one; `Infinity` and `NaN` are words.
#[test]
fn leaves_values_at_and_past_the_edge_of_a_double_alone() {
  let huge = format!("1{}px", "0".repeat(400));

  check(&[
    ("1e400px", "width", "1e400px"),
    ("-1e400px", "width", "-1e400px"),
    ("9007199254740993", "zIndex", "9007199254740993"),
    ("Infinity", "width", "Infinity"),
    ("-Infinity", "width", "-Infinity"),
    ("NaN", "width", "NaN"),
  ]);

  assert_eq!(
    normalize_value(&huge, "width", &default_options()),
    huge,
    "a number past the range of a double is not re-spelled"
  );
}

// ── Malformed input ──

/// Empty, whitespace-only, and every whitespace character the scanner recognizes.
#[test]
fn rejects_a_value_with_no_tokens() {
  for value in ["", " ", "\t", "\n", "\r", "   \t\n  ", "\u{c}"] {
    rejects(value, "color", LINT_VALUE_HAS_NO_TOKENS);
  }
}
