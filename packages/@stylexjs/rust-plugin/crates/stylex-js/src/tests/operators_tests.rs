// Source: crates/stylex-js/src/operators.rs

use super::*;

mod evaluate_bin_expr_tests {
  use super::*;

  #[test]
  fn exponentiation_zero_power() {
    assert_eq!(evaluate_bin_expr(BinaryOp::Exp, 5.0, 0.0), 1.0);
  }

  #[test]
  fn exponentiation_answers_not_a_number_where_the_language_does() {
    let cases: [(f64, f64); 4] = [
      (1.0, f64::NAN),
      (-1.0, f64::INFINITY),
      (1.0, f64::INFINITY),
      (-1.0, f64::NEG_INFINITY),
    ];

    for (base, exponent) in cases {
      assert!(
        evaluate_bin_expr(BinaryOp::Exp, base, exponent).is_nan(),
        "{} ** {}",
        base,
        exponent
      );
    }
  }

  // Node uses sqrt(x + 0), except -Infinity yields Infinity; see operators.rs::js_exponentiate.
  #[test]
  fn exponentiation_by_one_half_is_the_square_root() {
    let cases = [
      (0.05471760034561157, 0.23391793506615002),
      (3.6914396286010742e-301, 6.075721873655075e-151),
      (5e-324, 2.2227587494850775e-162),
      (f64::NEG_INFINITY, f64::INFINITY),
      (-0.0, 0.0),
    ];
    for (base, expected) in cases {
      assert_eq!(
        evaluate_bin_expr(BinaryOp::Exp, base, 0.5).to_bits(),
        expected.to_bits(),
        "{base} ** 0.5"
      );
    }
    assert!(evaluate_bin_expr(BinaryOp::Exp, -4.0, 0.5).is_nan());
    assert!(evaluate_bin_expr(BinaryOp::Exp, f64::NAN, 0.5).is_nan());
  }

  #[test]
  #[should_panic(expected = "Unsupported binary operator")]
  fn unsupported_operator_panics() {
    evaluate_bin_expr(BinaryOp::EqEq, 1.0, 1.0);
  }
}

#[test]
fn exponentiation_answers_only_what_every_engine_build_computes() {
  use crate::operators::js_exponentiate_checked as pow;
  // Exact and special results.
  assert_eq!(pow(4.0, 1.5), Some(8.0));
  assert_eq!(pow(10.0, 3.0), Some(1000.0));
  assert_eq!(pow(2.0, -1074.0), Some(f64::from_bits(1)));
  assert!(pow(1.0, f64::NAN).unwrap().is_nan());
  assert_eq!(pow(10.0, 400.0), Some(f64::INFINITY));
  // fdlibm gives 23713737056616.555, fdlibm with fused multiply-adds and a
  // correctly rounded pow give 23713737056616.55: refused.
  assert_eq!(pow(10.0, 13.375), None);
  // fdlibm divides for -1 (1.0000000000000002); a C library pow gives 1.
  assert_eq!(pow(0.9999999999999999, -1.0), None);
  assert_eq!(pow(4.0, -1.0), Some(0.25));
  // A power all builds round alike.
  assert_eq!(pow(1148208900299085.8, 0.75), Some(197249395862.4679));
}

#[test]
fn the_fdlibm_ports_round_as_their_builds_do() {
  // Plain fdlibm (V8 as built without FMA) and GCC's fused build differ here.
  let (x, y) = (4.1221162276303333e-8, -0.5889129638671875);
  assert_eq!(crate::fdlibm_pow::pow(x, y), 22338.367495174356);
  assert_eq!(crate::fdlibm_pow::pow_fused(x, y), 22338.36749517436);
  assert_eq!(crate::operators::js_exponentiate_checked(x, y), None);
}
