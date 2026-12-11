/*!
CSS `<length>`: absolute, font-, viewport- and container-relative units.
*/

use stylex_css::utils::number::to_js_string;

use std::fmt::{self, Display};

/// CSS Length value with unit
#[derive(Debug, Clone, PartialEq)]
pub struct Length {
  pub value: f64,
  pub unit: String,
}

impl Length {
  /// Create a new Length value
  pub fn new(value: f64, unit: impl Into<String>) -> Self {
    Self {
      value,
      unit: unit.into(),
    }
  }
}

impl Display for Length {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}{}", to_js_string(self.value), self.unit)
  }
}
