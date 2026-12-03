use crate::coercions::{to_int32, to_shift_count, to_uint32};
use stylex_macros::stylex_panic;
use stylex_oxc_ast::ops::BinaryOp;

/// Applies a numeric binary operator; panics on unsupported operators.
pub fn evaluate_bin_expr(op: BinaryOp, left: f64, right: f64) -> f64 {
  match &op {
    BinaryOp::Add => left + right,
    BinaryOp::Sub => left - right,
    BinaryOp::Div => left / right,
    BinaryOp::Mul => left * right,
    BinaryOp::Mod => left % right,
    BinaryOp::Exp => js_exponentiate_checked(left, right).unwrap_or_else(|| {
      stylex_panic!("Unsupported exponentiation: its result differs between JavaScript engines")
    }),
    BinaryOp::BitOr => f64::from(to_int32(left) | to_int32(right)),
    BinaryOp::BitXor => f64::from(to_int32(left) ^ to_int32(right)),
    BinaryOp::BitAnd => f64::from(to_int32(left) & to_int32(right)),
    BinaryOp::LShift => f64::from(to_int32(left) << to_shift_count(right)),
    BinaryOp::RShift => f64::from(to_int32(left) >> to_shift_count(right)),
    BinaryOp::ZeroFillRShift => f64::from(to_uint32(left) >> to_shift_count(right)),
    _ => stylex_panic!("Unsupported binary operator: {:?}", op),
  }
}

/// JavaScript exponentiation (`**`, `Math.pow`) as V8's fdlibm `pow`
/// computes it.
pub fn js_exponentiate(base: f64, exponent: f64) -> f64 {
  crate::fdlibm_pow::pow(base, exponent)
}

/// [`js_exponentiate`] where every engine build agrees, else `None`.
///
/// Engines' `pow`s are nearly rounded and differ between builds: V8's fdlibm
/// compiled without or with fused multiply-adds, or the C library's `pow`. A
/// result is kept when they all compute it alike: special values, exact
/// squares and square roots, powers of two, results far outside the double
/// range, or a power that both fdlibm builds give and that is the correctly
/// rounded one (which a C library's nearly correctly rounded `pow` gives too),
/// with the exact power not within 1/16 ulp of a rounding midpoint.
pub fn js_exponentiate_checked(base: f64, exponent: f64) -> Option<f64> {
  let result = js_exponentiate(base, exponent);
  if exponent == 0.0
    || exponent.is_nan()
    || base.is_nan()
    || !base.is_finite()
    || !exponent.is_finite()
    || base == 0.0
    || base.abs() == 1.0
    || exponent == 1.0
    || exponent == -1.0
    || exponent == 2.0
    || exponent == 0.5
    || (base < 0.0 && exponent.fract() != 0.0)
  {
    return Some(result);
  }
  // A power of two to an integer power is exact.
  if exponent.fract() == 0.0 && base.is_normal() && base.to_bits() & ((1u64 << 52) - 1) == 0 {
    return Some(result);
  }
  // Far past the double range either way: Infinity or zero, whatever the rounding.
  let magnitude = base.abs().log2() * exponent;
  if magnitude > 1025.0 || magnitude < -1080.0 {
    return Some(result);
  }
  if !result.is_normal() || crate::fdlibm_pow::pow_fused(base, exponent).to_bits() != result.to_bits() {
    return None;
  }
  let nearest = crate::exact_pow::nearest_pow(base, exponent)?;
  (nearest == result.abs()).then_some(result)
}

#[cfg(test)]
#[path = "tests/operators_tests.rs"]
mod tests;

