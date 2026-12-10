//! `**` and `Math.pow` as the host Node computes them. Owner: correctness.
//!
//! V8 computes `pow` with fdlibm (`fdlibm.rs`). Node builds compile it with or without fused
//! multiply-adds, which changes the last digit of about one result in ten. js/index.js runs
//! `Math.pow` on `PROBES` once at load and `set_host_results` picks the build that gives the
//! same answers. A host whose `pow` is neither (a C library's) gets the correctly rounded power
//! (`exact.rs`) where it is clear of a rounding midpoint, as such `pow`s are.

mod exact;
mod fdlibm;

use std::sync::atomic::{AtomicU8, Ordering};

const PLAIN: u8 = 0;
const FUSED: u8 = 1;
const ROUNDED: u8 = 2;

static VARIANT: AtomicU8 = AtomicU8::new(PLAIN);

/// Inputs whose results tell the builds apart. Plain fdlibm differs from the others on the
/// first two, fused fdlibm from plain on the third, and both from the correctly rounded power
/// on the last.
pub const PROBES: [(f64, f64); 4] = [
  (10.0, 13.375),
  (2.0, -0.5),
  (4.122116227630333e-8, -0.5889129638671875),
  (22.562, -0.323),
];

/// The answers each build gives on `PROBES`, if it is the host's.
fn variant_answers(variant: u8) -> Vec<f64> {
  PROBES.iter().map(|&(x, y)| pow_as(variant, x, y)).collect()
}

/// Picks the host's build from its `Math.pow` results on `PROBES`. Returns the build.
pub fn set_host_results(results: &[f64]) -> u8 {
  let same = |a: &[f64]| {
    a.len() == results.len()
      && a
        .iter()
        .zip(results)
        .all(|(a, b)| a.to_bits() == b.to_bits())
  };
  let v = [PLAIN, FUSED]
    .into_iter()
    .find(|&v| same(&variant_answers(v)))
    .unwrap_or(ROUNDED);
  VARIANT.store(v, Ordering::Relaxed);
  v
}

fn pow_as(variant: u8, x: f64, y: f64) -> f64 {
  match variant {
    FUSED => fdlibm::pow_fused(x, y),
    ROUNDED => {
      let r = fdlibm::pow(x, y);
      if !r.is_normal() || !x.is_finite() || x == 0.0 || !y.is_finite() || y == 0.0 {
        return r;
      }
      match exact::nearest_pow(x, y) {
        Some(n) => n.copysign(r),
        None => r,
      }
    },
    _ => fdlibm::pow(x, y),
  }
}

/// `Math.pow(x, y)` and `x ** y` as the host computes them.
pub fn js_pow(x: f64, y: f64) -> f64 {
  if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) {
    return f64::NAN;
  }
  pow_as(VARIANT.load(Ordering::Relaxed), x, y)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_builds_round_as_v8_does() {
    // From #2008's tests: plain fdlibm (V8 without FMA) and GCC's fused build differ here.
    let (x, y) = (4.122116227630333e-8, -0.5889129638671875);
    assert_eq!(fdlibm::pow(x, y), 22338.367495174356);
    assert_eq!(fdlibm::pow_fused(x, y), 22338.36749517436);
    assert_eq!(fdlibm::pow(10.0, 13.375), 23713737056616.555);
    assert_eq!(fdlibm::pow(2.0, -0.5), 0.7071067811865475);
  }

  #[test]
  fn probes_tell_the_builds_apart() {
    let plain = variant_answers(PLAIN);
    let fused = variant_answers(FUSED);
    assert_ne!(plain, fused);
    assert_eq!(set_host_results(&fused), FUSED);
    assert_eq!(set_host_results(&[1.0, 2.0, 3.0, 4.0]), ROUNDED);
    let rounded = variant_answers(ROUNDED);
    assert_ne!(rounded, fused);
    assert_ne!(rounded, plain);
    assert_eq!(set_host_results(&rounded), ROUNDED);
    assert_eq!(set_host_results(&plain), PLAIN);
    assert_eq!(js_pow(10.0, 13.375), 23713737056616.555);
  }

  #[test]
  #[ignore]
  fn search_probes() {
    // Finds inputs where fused fdlibm and the correctly rounded power differ.
    let mut s = 0x1234_5678_u64;
    let mut next = || {
      s ^= s << 13;
      s ^= s >> 7;
      s ^= s << 17;
      (s >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut found = 0;
    for _ in 0..2_000_000 {
      let x = (next() * 40.0 * 1000.0).round() / 1000.0;
      let y = (next() * 16.0 - 4.0) * 1000.0;
      let y = y.round() / 1000.0;
      let f = fdlibm::pow_fused(x, y);
      if let Some(n) = exact::nearest_pow(x, y)
        && n != f
        && n != fdlibm::pow(x, y)
      {
        eprintln!(
          "({x:?}, {y:?}) plain {:?} fused {f:?} rounded {n:?}",
          fdlibm::pow(x, y)
        );
        found += 1;
        if found > 5 {
          break;
        }
      }
    }
  }
}
