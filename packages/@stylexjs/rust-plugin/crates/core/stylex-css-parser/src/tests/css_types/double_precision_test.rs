/*!
Every numeric CSS type holds and prints a double.

The spelling feeds the class-name hash. Expectations are from `@stylexjs/babel-plugin@0.19.0`.
*/

use crate::css_types::calc::Calc;

#[cfg(test)]
mod boundaries_and_refusals {
  use super::*;

  /// Must return, parsed or refused, rather than overflow the stack.
  #[test]
  fn a_very_deeply_nested_calc_terminates() {
    let depth = 200;
    let input = format!("calc({}1.1px{})", "calc(".repeat(depth), ")".repeat(depth));

    let _ = Calc::parser().parse_to_end(&input);
  }
}
