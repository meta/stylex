//! Ported from #2008 (`crates/stylex-js/src/exact_pow.rs`), our own MIT code.
//!
//! The correctly rounded value of `|x|^y`, with how close the exact power
//! sits to a rounding midpoint, from 256-bit fixed-point logarithm and
//! exponential.
//!
//! JavaScript engines compute `**` with libm-style `pow`s that are "nearly
//! rounded" and differ from build to build (fdlibm with or without fused
//! multiply-adds, or the C library's `pow`). They all return the nearest
//! double when the exact power is not close to the midpoint between two
//! doubles; only there may they disagree.

use num_bigint::BigInt;

/// Fractional bits of the fixed-point numbers.
const P: u32 = 256;

fn one() -> BigInt {
  BigInt::from(1u8) << P
}

fn mul(a: &BigInt, b: &BigInt) -> BigInt {
  (a * b) >> P
}

fn div(a: &BigInt, b: &BigInt) -> BigInt {
  (a << P) / b
}

/// `x` (finite) in fixed point, exactly.
fn fixed(x: f64) -> BigInt {
  let bits = x.abs().to_bits();
  let exp = ((bits >> 52) & 0x7ff) as i64;
  let frac = bits & ((1u64 << 52) - 1);
  let (mant, e) = if exp == 0 {
    (frac, -1074)
  } else {
    (frac | (1u64 << 52), exp - 1075)
  };
  let mut v = BigInt::from(mant);
  let shift = i64::from(P) + e;
  v = if shift >= 0 {
    v << shift as u64
  } else {
    v >> (-shift) as u64
  };
  if x < 0.0 { -v } else { v }
}

/// atanh(t) for |t| <= 1/3.
fn atanh(t: &BigInt) -> BigInt {
  let t2 = mul(t, t);
  let mut power = t.clone();
  let mut sum = BigInt::from(0u8);
  let mut k = 1u32;
  loop {
    let term = &power / BigInt::from(k);
    if term == BigInt::from(0u8) {
      break;
    }
    sum += term;
    power = mul(&power, &t2);
    k += 2;
  }
  sum
}

fn ln2() -> BigInt {
  let third = one() / BigInt::from(3u8);
  atanh(&third) * 2
}

/// ln(x) for a positive normal or subnormal `x`.
fn ln(x: f64, ln2: &BigInt) -> BigInt {
  // x = m * 2^e with m in [1, 2).
  let bits = x.to_bits();
  let mut e = ((bits >> 52) & 0x7ff) as i64 - 1023;
  let mut m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
  if (bits >> 52) & 0x7ff == 0 {
    // Subnormal: scale into the normal range first.
    let scaled = x * f64::from_bits(0x4350_0000_0000_0000); // 2^54
    let bits = scaled.to_bits();
    e = ((bits >> 52) & 0x7ff) as i64 - 1023 - 54;
    m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
  }
  // Keep m in [sqrt(1/2), sqrt(2)) so the series argument stays small.
  if m > std::f64::consts::SQRT_2 {
    m /= 2.0;
    e += 1;
  }
  let f = fixed(m);
  let t = div(&(&f - one()), &(&f + one()));
  atanh(&t) * 2 + ln2 * BigInt::from(e)
}

/// e^z, as a fixed-point mantissa and a power of two: e^z = m * 2^n.
fn exp(z: &BigInt, ln2: &BigInt) -> (BigInt, i64) {
  // z = n ln2 + r, |r| <= ln2 / 2.
  let half = ln2 >> 1u8;
  let n_big = (z + &half).div_floor(ln2);
  let n: i64 = i64::try_from(n_big.clone()).unwrap_or(i64::MAX / 2);
  let r = z - ln2 * n_big;
  // e^r = (e^(r / 2^10))^(2^10).
  let small = r >> 10u8;
  let mut sum = one();
  let mut term = one();
  let mut k = 1u32;
  loop {
    term = mul(&term, &small) / BigInt::from(k);
    if term == BigInt::from(0u8) {
      break;
    }
    sum += &term;
    k += 1;
  }
  for _ in 0..10 {
    sum = mul(&sum, &sum);
  }
  (sum, n)
}

trait DivFloor {
  fn div_floor(&self, other: &BigInt) -> BigInt;
}

impl DivFloor for BigInt {
  fn div_floor(&self, other: &BigInt) -> BigInt {
    let q = self / other;
    if (self % other) != BigInt::from(0u8)
      && ((self < &BigInt::from(0u8)) != (other < &BigInt::from(0u8)))
    {
      q - 1
    } else {
      q
    }
  }
}

/// The double nearest to `|x|^y` (x finite and nonzero, y finite) when the
/// exact power is a normal double's neighbourhood and not within 1/16 of an
/// ulp of a rounding midpoint, else `None`.
pub(crate) fn nearest_pow(x: f64, y: f64) -> Option<f64> {
  let ln2 = ln2();
  let z = mul(&ln(x.abs(), &ln2), &fixed(y));
  let (m, n) = exp(&z, &ln2);
  // |x|^y = m * 2^(n - P), m an integer.
  let bits = m.bits() as i64;
  if bits == 0 {
    return None;
  }
  let log2 = bits - 1 + n - i64::from(P);
  if !(-1022..=1023).contains(&log2) {
    return None;
  }
  // 53 significant bits, and the rest.
  let shift = bits - 53;
  if shift < 8 {
    return None;
  }
  let q = &m >> shift as u64;
  let rem = &m - (&q << shift as u64);
  let half = BigInt::from(1u8) << (shift - 1) as u64;
  let margin = BigInt::from(1u8) << (shift - 4) as u64; // 1/16 ulp
  let distance = if rem >= half {
    &rem - &half
  } else {
    &half - &rem
  };
  if distance < margin {
    return None;
  }
  let mut significand: u64 = u64::try_from(q).ok()?;
  let mut exponent = log2;
  if rem > half {
    significand += 1;
    if significand == 1u64 << 53 {
      significand >>= 1;
      exponent += 1;
      if exponent > 1023 {
        return None;
      }
    }
  }
  let biased = (exponent + 1023) as u64;
  Some(f64::from_bits(
    (biased << 52) | (significand & ((1u64 << 52) - 1)),
  ))
}
