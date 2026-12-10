//! Test support: the answers of the Node that runs the tests (`$NODE`, else `node` on PATH), so
//! math tests expect what that Node computes on this host instead of numbers recorded on
//! another one. Owner: evaluator.

use std::io::Write;
use std::process::{Command, Stdio};

/// Runs `script` in Node with `input` lines on stdin and returns its stdout lines, or `None`
/// when no Node runs here (the test then says so and checks nothing).
pub(crate) fn run(script: &str, input: &[String]) -> Option<Vec<String>> {
  let node = std::env::var("NODE").unwrap_or_else(|_| "node".into());
  let mut child = Command::new(&node)
    .arg("-e")
    .arg(script)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::inherit())
    .spawn()
    .map_err(|e| eprintln!("no Node ({node}): {e}; skipped"))
    .ok()?;
  let mut stdin = child.stdin.take()?;
  let text = input.join("\n");
  let writer = std::thread::spawn(move || stdin.write_all(text.as_bytes()));
  let out = child.wait_with_output().ok()?;
  writer.join().ok()?.ok()?;
  assert!(out.status.success(), "node failed");
  Some(
    String::from_utf8(out.stdout)
      .ok()?
      .lines()
      .map(str::to_string)
      .collect(),
  )
}

/// Doubles as Node reads and prints them here: the 16 hex digits of their bits.
pub(crate) fn hex(x: f64) -> String {
  format!("{:016x}", x.to_bits())
}

pub(crate) fn unhex(s: &str) -> f64 {
  f64::from_bits(u64::from_str_radix(s.trim(), 16).expect("hex bits"))
}

/// The JS side of `hex` and `unhex`, for scripts.
pub(crate) const JS_HEX: &str = r"
const dv = new DataView(new ArrayBuffer(8));
const unhex = (h) => { dv.setBigUint64(0, BigInt('0x' + h)); return dv.getFloat64(0); };
const hex = (d) => { dv.setFloat64(0, d); return dv.getBigUint64(0).toString(16).padStart(16, '0'); };
const lines = require('fs').readFileSync(0, 'utf8').split('\n').filter(Boolean);
";

/// A deterministic stream of doubles in [0, 1).
pub(crate) fn uniform(seed: u64) -> impl FnMut() -> f64 {
  let mut s = seed | 1;
  move || {
    s ^= s << 13;
    s ^= s >> 7;
    s ^= s << 17;
    (s >> 11) as f64 / (1u64 << 53) as f64
  }
}
