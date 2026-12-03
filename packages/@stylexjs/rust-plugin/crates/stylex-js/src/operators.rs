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

/// JavaScript exponentiation (`**`, `Math.pow`) as Node computes it: V8's
/// fdlibm `pow`, whose rounding Rust's `powf` does not share.
pub fn js_exponentiate(base: f64, exponent: f64) -> f64 {
  crate::fdlibm_pow::pow(base, exponent)
}

#[cfg(test)]
#[path = "tests/operators_tests.rs"]
mod tests;
