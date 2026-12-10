//! `**` and `Math.pow` as the host Node computes them. Owner: correctness.
//!
//! V8 has two `pow`s (`v8::internal::math::pow`). Up to Node 22 it runs fdlibm's (`fdlibm.rs`),
//! which Node builds compile with or without fused multiply-adds; that changes the last digit
//! of about one result in ten. In V8 13 (Node 24) `--use-std-math-pow` is on by default and
//! V8 calls the C library's `pow` (glibc, Apple's libm or the UCRT), which this process links
//! too (`host_pow`). js/index.js runs `Math.pow` on `PROBES` once at load and
//! `set_host_results` picks the one that gives the same answers. A host whose `pow` is none of
//! them gets the correctly rounded power (`exact.rs`) where it is clear of a rounding midpoint.

mod exact;
mod fdlibm;

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

const PLAIN: u8 = 0;
const FUSED: u8 = 1;
const ROUNDED: u8 = 2;
const HOST: u8 = 3;

static VARIANT: AtomicU8 = AtomicU8::new(PLAIN);

/// Inputs whose results tell the builds apart. Plain fdlibm differs from the others on the
/// first two, fused fdlibm from plain on the third, and both fdlibm builds from the correctly
/// rounded power on the last four, where glibc's `pow` rounds correctly.
pub const PROBES: [(f64, f64); 7] = [
  (10.0, 13.375),
  (2.0, -0.5),
  (4.122116227630333e-8, -0.5889129638671875),
  (22.562, -0.323),
  (39.404, -5.36),
  (18.408, 7.557),
  (12.753, 0.631),
];

/// The answers each build gives on `PROBES`, if it is the host's.
fn variant_answers(variant: u8) -> Vec<f64> {
  PROBES.iter().map(|&(x, y)| pow_as(variant, x, y)).collect()
}

/// The build whose answers on `PROBES` are `results`.
fn pick(results: &[f64]) -> u8 {
  let same = |a: &[f64]| {
    a.len() == results.len()
      && a
        .iter()
        .zip(results)
        .all(|(a, b)| a.to_bits() == b.to_bits())
  };
  [PLAIN, FUSED, HOST]
    .into_iter()
    .find(|&v| same(&variant_answers(v)))
    .unwrap_or(ROUNDED)
}

/// Picks the host's build from its `Math.pow` results on `PROBES`. Returns the build.
pub fn set_host_results(results: &[f64]) -> u8 {
  let v = pick(results);
  VARIANT.store(v, Ordering::Relaxed);
  v
}

/// V8's `pow` with `--use-std-math-pow`: the C library's `pow`, after the two cases V8's
/// optimizing compilers fold without calling it (`x ** 2` and `x ** 0.5`).
fn host_pow(x: f64, y: f64) -> f64 {
  if y == 2.0 {
    return x * x;
  }
  if y == 0.5 {
    // `-Infinity ** 0.5` is `Infinity`, and the `+ 0` makes `-0 ** 0.5` `+0`.
    return if x.is_infinite() {
      f64::INFINITY
    } else {
      (x + 0.0).sqrt()
    };
  }
  // `f64::powf` is the platform C library's `pow`, the one Node's `std::pow` calls.
  x.powf(y)
}

fn pow_as(variant: u8, x: f64, y: f64) -> f64 {
  match variant {
    FUSED => fdlibm::pow_fused(x, y),
    HOST => host_pow(x, y),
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

static VIA_HOST: AtomicBool = AtomicBool::new(false);

/// Folds `**` with the host Node's own `Math.pow` (js/index.js) instead of a port. js/index.js
/// turns it on where no port is exact: a `pow` none of the known ones (`ROUNDED`), and Windows,
/// where node.exe links its C runtime statically and its `pow` can differ from the one this
/// addon loads.
pub fn set_via_host(on: bool) {
  VIA_HOST.store(on, Ordering::Relaxed);
}

/// `Math.pow(x, y)` and `x ** y` as the host computes them.
pub fn js_pow(x: f64, y: f64) -> f64 {
  if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) {
    return f64::NAN;
  }
  if VIA_HOST.load(Ordering::Relaxed)
    && let Some(r) = crate::builtins::host_math("pow", &[x, y])
  {
    return r;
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
  fn a_node_on_std_pow_picks_the_c_library() {
    // Node 24's V8 calls std::pow. Its answers differ from both fdlibm builds on the probes.
    let host = variant_answers(HOST);
    assert_ne!(host, variant_answers(PLAIN));
    assert_ne!(host, variant_answers(FUSED));
    assert_eq!(pick(&host), HOST);
    assert_eq!(pick(&variant_answers(PLAIN)), PLAIN);
    assert_eq!(pick(&variant_answers(FUSED)), FUSED);
    assert_eq!(pow_as(HOST, 39.404, -5.36), 39.404f64.powf(-5.36));
    // V8's own cases ahead of std::pow.
    assert_eq!(pow_as(HOST, -0.0, 0.5).to_bits(), 0.0f64.to_bits());
    assert_eq!(pow_as(HOST, f64::NEG_INFINITY, 0.5), f64::INFINITY);
    assert_eq!(pow_as(HOST, 1.1, 2.0), 1.1 * 1.1);
    assert_eq!(pow_as(HOST, f64::NAN, 0.0), 1.0);
  }

  /// `Math.pow` of the Node running the tests, on inputs like the correctness suite's.
  #[test]
  fn match_the_running_node() {
    use crate::node_check::{JS_HEX, hex, run, unhex, uniform};
    let mut next = uniform(0x0b5e_55ed);
    let mut inputs: Vec<(f64, f64)> = PROBES.to_vec();
    for i in 0..6000 {
      let (a, b) = (next(), next());
      inputs.push(match i % 6 {
        0 => (
          (a * 20000.0).round() / 1000.0,
          ((b * 20.0 - 5.0) * 1000.0).round() / 1000.0,
        ),
        1 => (a * 1000.0, b * 40.0 - 20.0),
        2 => (1.0 + (a - 0.5) * 1e-6, b * 1e6),
        3 => ((a - 0.5) * 40.0, (b * 64.0 - 32.0).round()),
        4 => (((a - 0.5) * 1400.0).exp(), b * 2.0 - 1.0),
        _ => (
          (a - 0.5) * 8.0,
          [0.5, 2.0, -0.5, -2.0, 3.0][(b * 5.0) as usize],
        ),
      });
    }
    let lines: Vec<String> = inputs
      .iter()
      .map(|&(x, y)| format!("{} {}", hex(x), hex(y)))
      .collect();
    let script = format!(
      "{JS_HEX}for (const l of lines) {{ const [x, y] = l.split(' ').map(unhex); console.log(hex(Math.pow(x, y))); }}"
    );
    let Some(out) = run(&script, &lines) else {
      return;
    };
    let node: Vec<f64> = out.iter().map(|l| unhex(l)).collect();
    let variant = pick(&node[..PROBES.len()]);
    assert_ne!(
      variant, ROUNDED,
      "this Node's pow is none of the known ones"
    );
    if variant == HOST && cfg!(windows) {
      // node.exe links its C runtime statically, so its `pow` need not be the one this process
      // loads. js/index.js folds `**` with Node's own Math.pow there (`set_via_host`).
      return;
    }
    let bad: Vec<String> = inputs
      .iter()
      .zip(&node)
      .filter(|&(&(x, y), want)| {
        let ours = if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) {
          f64::NAN
        } else {
          pow_as(variant, x, y)
        };
        ours.to_bits() != want.to_bits() && !(ours.is_nan() && want.is_nan())
      })
      .map(|(&(x, y), want)| {
        format!(
          "{x:?} ** {y:?}: node {want:?}, oxs {:?}",
          pow_as(variant, x, y)
        )
      })
      .collect();
    assert!(
      bad.is_empty(),
      "build {variant}: {} differ from Node:\n{}",
      bad.len(),
      bad[..bad.len().min(20)].join("\n")
    );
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
