//! Optional per-stage timing of transforms, for the benchmark's stage breakdown
//! (`tools/bench`). Off by default: each stage boundary then costs one relaxed atomic load.
//! `stageTimes(true)` turns it on and clears the totals; `stageTimes(false)` turns it off and
//! returns the totals in microseconds, summed over threads.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

static ON: AtomicBool = AtomicBool::new(false);

/// The stages, in order.
pub const NAMES: [&str; 7] = [
  "napi in",
  "parse",
  "scope",
  "pass 1 (create, vars, themes)",
  "pass 2 (props, atoms)",
  "emit",
  "rules out",
];
pub const NAPI_IN: usize = 0;
pub const PARSE: usize = 1;
pub const SCOPE: usize = 2;
pub const PASS1: usize = 3;
pub const PASS2: usize = 4;
pub const EMIT: usize = 5;
pub const RULES_OUT: usize = 6;

/// Totals in nanoseconds, across threads (transforms run on compiler threads).
static TOTALS: [AtomicU64; NAMES.len()] = [const { AtomicU64::new(0) }; NAMES.len()];

/// A running clock, or `None` when timing is off.
pub struct Clock(Option<Instant>);

impl Clock {
  pub fn start() -> Clock {
    Clock(ON.load(Ordering::Relaxed).then(Instant::now))
  }
  /// Adds the time since the last lap to `stage`.
  pub fn lap(&mut self, stage: usize) {
    if let Some(t0) = self.0 {
      let now = Instant::now();
      let ns = (now - t0).as_nanos() as u64;
      TOTALS[stage].fetch_add(ns, Ordering::Relaxed);
      self.0 = Some(now);
    }
  }
}

/// Turns timing on (clearing the totals) or off. Returns the totals so far, in microseconds.
pub fn set(on: bool) -> Vec<(&'static str, f64)> {
  ON.store(on, Ordering::Relaxed);
  NAMES
    .iter()
    .zip(TOTALS.iter())
    .map(|(n, ns)| (*n, ns.swap(0, Ordering::Relaxed) as f64 / 1e3))
    .collect()
}
