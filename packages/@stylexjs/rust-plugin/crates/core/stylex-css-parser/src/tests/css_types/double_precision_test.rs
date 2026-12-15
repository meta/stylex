/*!
Every numeric CSS type holds and prints a double.

These types used to store `f32` where the compiler they must agree with holds a
JavaScript `number`, so an authored value was rounded before anything else
happened to it. The printed spelling feeds the class-name hash, which makes the
rounding observable rather than cosmetic: a value that prints differently hashes
differently, and two compilers that hash differently cannot be mixed across an
SSR and client boundary.

Each expectation here was confirmed against `@stylexjs/babel-plugin@0.19.0` run
over the same value. Where the two disagreed, the official compiler's output is
the expectation and ours was the bug.

The transform seam cannot reach most of these cheaply -- the emission path
echoes an authored value rather than re-printing it through this parser -- so
they are asserted here, at the parser itself.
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
