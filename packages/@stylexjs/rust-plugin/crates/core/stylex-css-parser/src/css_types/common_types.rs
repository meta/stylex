/*!
Shared CSS types and utilities used across value parsing.
*/

use stylex_css::utils::number::to_js_string;

use std::fmt::{self, Display};

/// CSS percentage value
#[derive(Debug, Clone, PartialEq)]
pub struct Percentage {
  pub value: f64,
}

impl Percentage {
  pub fn new(value: f64) -> Self {
    Self { value }
  }
}

impl Display for Percentage {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}%", to_js_string(self.value))
  }
}
