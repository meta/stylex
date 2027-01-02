use std::{borrow::Cow, fmt};

use crate::utils::number::to_js_string;

/// A style value as authored (`number | string`); only a `Number` gets a unit suffix.
#[derive(Debug, PartialEq, Clone)]
pub enum TRawValue {
  String(String),
  Number(f64),
}

impl TRawValue {
  /// Renders the value as CSS text, exactly as JS string coercion would.
  pub fn as_css_text(&self) -> Cow<'_, str> {
    match self {
      TRawValue::String(value) => Cow::Borrowed(value),
      TRawValue::Number(value) => Cow::Owned(to_js_string(*value)),
    }
  }
}

/// An absent value splits as the empty string, matching the CSS text a missing
/// shorthand part contributes.
impl Default for TRawValue {
  fn default() -> Self {
    TRawValue::String(String::new())
  }
}

/// Compares as CSS text, so keyword checks ignore whether a string or number was written.
impl PartialEq<str> for TRawValue {
  fn eq(&self, other: &str) -> bool {
    self.as_css_text() == other
  }
}

impl PartialEq<&str> for TRawValue {
  fn eq(&self, other: &&str) -> bool {
    self.as_css_text() == *other
  }
}

impl fmt::Display for TRawValue {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.as_css_text())
  }
}

impl From<String> for TRawValue {
  fn from(value: String) -> Self {
    TRawValue::String(value)
  }
}

impl From<&str> for TRawValue {
  fn from(value: &str) -> Self {
    TRawValue::String(value.to_string())
  }
}

impl From<f64> for TRawValue {
  fn from(value: f64) -> Self {
    TRawValue::Number(value)
  }
}

#[cfg(test)]
#[path = "tests/raw_value_test.rs"]
mod tests;
