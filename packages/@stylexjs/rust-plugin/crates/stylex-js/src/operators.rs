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
    BinaryOp::Exp => js_exponentiate(left, right),
    BinaryOp::BitOr => f64::from(to_int32(left) | to_int32(right)),
    BinaryOp::BitXor => f64::from(to_int32(left) ^ to_int32(right)),
    BinaryOp::BitAnd => f64::from(to_int32(left) & to_int32(right)),
    BinaryOp::LShift => f64::from(to_int32(left) << to_shift_count(right)),
    BinaryOp::RShift => f64::from(to_int32(left) >> to_shift_count(right)),
    BinaryOp::ZeroFillRShift => f64::from(to_uint32(left) >> to_shift_count(right)),
    _ => stylex_panic!("Unsupported binary operator: {:?}", op),
  }
}

/// [`js_exponentiate`] where its result is certain to be Node's, else `None`.
///
/// Node's `**` (fdlibm's pow) and Rust's `powf` can round a finite result
/// differently. The result is kept when it is a special value, a fast path
/// Node shares (square, square root), or an integer power whose exact value
/// sits well inside one rounding interval (checked with double-double
/// arithmetic), where any nearly-rounded pow agrees.
pub fn js_exponentiate_checked(base: f64, exponent: f64) -> Option<f64> {
  if exponent == 0.0
    || exponent.is_nan()
    || base.is_nan()
    || exponent == 2.0
    || exponent == 0.5
    || !base.is_finite()
    || !exponent.is_finite()
    || base == 0.0
    || base.abs() == 1.0
  {
    return Some(js_exponentiate(base, exponent));
  }
  // Far past the double range either way: Infinity or zero, whatever the rounding.
  let magnitude = base.abs().log2() * exponent;
  if magnitude > 1100.0 || magnitude < -1200.0 {
    return Some(js_exponentiate(base, exponent));
  }
  if exponent.fract() != 0.0 || exponent.abs() > 1024.0 {
    return None;
  }
  let n = exponent.abs() as u32;
  // |base|^n as an unevaluated sum hi + lo.
  let (mut hi, mut lo) = (1.0f64, 0.0f64);
  let (mut bh, mut bl) = (base.abs(), 0.0f64);
  let mut k = n;
  while k > 0 {
    if k & 1 == 1 {
      (hi, lo) = dd_mul(hi, lo, bh, bl);
    }
    k >>= 1;
    if k > 0 {
      (bh, bl) = dd_mul(bh, bl, bh, bl);
    }
  }
  if exponent < 0.0 {
    // 1 / (hi + lo).
    let q = 1.0 / hi;
    let rem = (-q).mul_add(hi, 1.0) - q * lo;
    let (h, l) = two_sum(q, q * rem);
    (hi, lo) = (h, l);
  }
  if !hi.is_normal() || !lo.is_finite() {
    return None;
  }
  let ulp = f64::from_bits(hi.to_bits() + 1) - hi;
  let result = js_exponentiate(base, exponent);
  let signed = if base < 0.0 && n % 2 == 1 { -hi } else { hi };
  (lo.abs() <= ulp / 8.0 && result == signed).then_some(result)
}

fn two_sum(a: f64, b: f64) -> (f64, f64) {
  let s = a + b;
  let v = s - a;
  (s, (a - (s - v)) + (b - v))
}

fn dd_mul(ah: f64, al: f64, bh: f64, bl: f64) -> (f64, f64) {
  let p = ah * bh;
  let e = ah.mul_add(bh, -p) + (ah * bl + al * bh);
  two_sum(p, e)
}

/// JavaScript exponentiation with Node's square and square-root fast paths.
/// Rust's `powf` can round a finite result differently from Node; callers that
/// must match Node use [`js_exponentiate_checked`].
pub fn js_exponentiate(base: f64, exponent: f64) -> f64 {
  if exponent == 0.0 {
    return 1.0;
  }

  if exponent.is_nan() || (base.abs() == 1.0 && exponent.is_infinite()) {
    return f64::NAN;
  }

  if exponent == 2.0 {
    return base * base;
  }

  if exponent == 0.5 {
    // Node preserves pow(-Infinity, 0.5) and clears negative zero; see tests/operators_tests.rs.
    return if base == f64::NEG_INFINITY {
      f64::INFINITY
    } else {
      (base + 0.0).sqrt()
    };
  }

  base.powf(exponent)
}

#[cfg(test)]
#[path = "tests/operators_tests.rs"]
mod tests;
