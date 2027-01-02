//! Shorthand value splitting: where a value is cut and how each part is spelled.
//!
//! Expectations are from `@stylexjs/babel-plugin@0.19.0`, via
//! `crates/stylex-rs-compiler/parity/fuzz-shorthand-split.ts`.

use super::split_value_parts;

fn parts(value: &str) -> Vec<String> {
  split_value_parts(value)
}

#[test]
fn a_value_nested_far_past_the_budget_still_returns_rather_than_aborting() {
  // Regression for a stack-overflow abort, which `#[should_panic]` cannot express.
  let depth = 200_000;
  let nested = "calc(".repeat(depth);

  assert_eq!(parts(&nested), std::slice::from_ref(&nested));
}

// No reference answer, since Babel throws on these. This pins our rule.
