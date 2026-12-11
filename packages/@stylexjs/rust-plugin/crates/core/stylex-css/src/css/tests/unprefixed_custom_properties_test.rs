//! Custom property references without `--`. Babel emits `var(foo)` as written, and so do we.

use crate::css::tests::support::{default_options, rejects};

use crate::constants::messages::LINT_VALUE_NESTED_TOO_DEEPLY;

#[test]
fn a_value_nested_too_deeply_is_reported_before_this_rule() {
  let depth = crate::css::common::MAX_VALUE_NESTING_DEPTH + 1;
  let value = format!("{}var(foo){}", "calc(".repeat(depth), ")".repeat(depth));

  rejects(
    "color",
    &[value.as_str()],
    LINT_VALUE_NESTED_TOO_DEEPLY,
    &default_options(),
  );
}
