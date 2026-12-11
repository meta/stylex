//! Fixtures shared by the CSS test modules: options and rejection reading.

use std::{
  any::Any,
  panic::{AssertUnwindSafe, catch_unwind},
};

use crate::structures::stylex_state_options::StyleXStateOptions;

use crate::css::common::normalize_css_property_value;

pub(super) fn default_options() -> StyleXStateOptions {
  StyleXStateOptions::default()
}

/// Defaults with font-size pixel-to-rem conversion switched on.
pub(super) fn rem_enabled_options() -> StyleXStateOptions {
  StyleXStateOptions {
    enable_font_size_px_to_rem: true,
    ..Default::default()
  }
}

/// The message of a rejection caught by `catch_unwind`; panics if the call did not reject.
pub(super) fn panic_message<T>(result: Result<T, Box<dyn Any + Send>>) -> String {
  let Err(panic) = result else {
    panic!("expected the call to be rejected, but it returned normally");
  };

  panic
    .downcast_ref::<String>()
    .map(String::as_str)
    .or_else(|| panic.downcast_ref::<&str>().copied())
    .unwrap_or_default()
    .to_string()
}

/// Asserts every value is rejected for `property` with a message containing `expected`.
pub(super) fn rejects(
  property: &str,
  values: &[&str],
  expected: &str,
  options: &StyleXStateOptions,
) {
  for value in values {
    let result = catch_unwind(AssertUnwindSafe(|| {
      normalize_css_property_value(property, value, options)
    }));

    let message = panic_message(result);

    assert!(
      message.contains(expected),
      "expected `{property}: {value}` to be rejected with `{expected}`, got: {message}"
    );
  }
}
