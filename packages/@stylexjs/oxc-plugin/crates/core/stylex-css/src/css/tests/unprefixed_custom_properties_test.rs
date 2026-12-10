//! Custom property references without `--`. Babel emits `var(foo)` as written, and so do we.

use crate::css::common::normalize_css_property_value;
use crate::css::tests::support::{default_options, rejects};

use stylex_constants::constants::messages::LINT_VALUE_NESTED_TOO_DEEPLY;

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

#[test]
fn an_unprefixed_name_is_spelled_as_written_like_babel() {
  let opts = default_options();
  for (key, value, want) in [
    ("color", "var(foo)", "var(foo)"),
    ("backgroundColor", "var(my-color)", "var(my-color)"),
    ("color", "var(foo, red)", "var(foo,red)"),
    ("margin", "calc(var(a) * 2)", "calc(var(a) * 2)"),
  ] {
    assert_eq!(
      normalize_css_property_value(key, value, &opts),
      want,
      "{key}: {value}"
    );
  }
}
