/*!
CSS calc constants: `pi`, `e`, `infinity`, `-infinity`, `NaN`.
*/

use std::fmt::{self, Display};

/// Valid calc constants
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalcConstant {
  Pi,
  E,
  Infinity,
  NegativeInfinity,
  NaN,
}

impl CalcConstant {
  /// Convert from string representation
  pub fn parse(s: &str) -> Option<CalcConstant> {
    match s {
      "pi" => Some(CalcConstant::Pi),
      "e" => Some(CalcConstant::E),
      "infinity" => Some(CalcConstant::Infinity),
      "-infinity" => Some(CalcConstant::NegativeInfinity),
      "NaN" => Some(CalcConstant::NaN),
      _ => None,
    }
  }

  /// Convert to string representation
  pub fn as_str(&self) -> &'static str {
    match self {
      CalcConstant::Pi => "pi",
      CalcConstant::E => "e",
      CalcConstant::Infinity => "infinity",
      CalcConstant::NegativeInfinity => "-infinity",
      CalcConstant::NaN => "NaN",
    }
  }
}

impl Display for CalcConstant {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}", self.as_str())
  }
}

#[cfg(test)]
#[path = "../tests/css_types/calc_constant_tests.rs"]
mod tests;
