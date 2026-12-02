//! Compares `Binder` contexts with SWC's resolver on a list of files.
//!
//! ```text
//! cargo run --release -p stylex_frontend_oxc --example binder_diff -- \
//!   [--time N] [--semantic] [--show N] LIST...
//! ```
//!
//! Each LIST is a file with one source path per line. `.js`-like files are
//! Flow for SWC (as the root parses them) and JavaScript with JSX for oxc;
//! files either parser rejects are skipped and counted. `--time N` times each
//! step N times per file and keeps the fastest; `--semantic` also reports how
//! far `oxc_semantic`'s symbols are from SWC's bindings; `--show N` prints up
//! to N differences per file.

#[path = "../tests/support/binder_diff.rs"]
mod binder_diff;

use std::time::Duration;

use binder_diff::{Options, Outcome, compare, line_col, swc_syntax};

fn main() {
  let mut opts = Options::default();
  let mut show = 0usize;
  let mut lists = Vec::new();
  let mut args = std::env::args().skip(1);
  while let Some(arg) = args.next() {
    match arg.as_str() {
      "--time" => opts.repeat = args.next().and_then(|n| n.parse().ok()).expect("--time N"),
      "--semantic" => opts.semantic_baseline = true,
      "--show" => show = args.next().and_then(|n| n.parse().ok()).expect("--show N"),
      _ => lists.push(arg),
    }
  }

  // Runs on a large stack, as the root's parser thread does.
  let handle = std::thread::Builder::new()
    .stack_size(256 << 20)
    .spawn(move || run(&lists, opts, show))
    .expect("spawn");
  handle.join().expect("binder_diff panicked");
}

#[derive(Default)]
struct Totals {
  files: usize,
  swc_errors: usize,
  oxc_errors: usize,
  compared: usize,
  identical: usize,
  items: usize,
  idents: usize,
  nodes: usize,
  mismatched_items: usize,
  unmatched_items: usize,
  namespace_lookups: usize,
  semantic_files: usize,
  roles: [usize; 4],
  semantic_items: usize,
  swc: Vec<Duration>,
  semantic: Vec<Duration>,
  binder: Vec<Duration>,
  bytes: usize,
}

fn run(lists: &[String], opts: Options, show: usize) {
  for list in lists {
    let text = std::fs::read_to_string(list).unwrap_or_else(|e| panic!("{list}: {e}"));
    let mut t = Totals::default();
    let mut unmatched_syms: std::collections::BTreeMap<String, usize> = Default::default();
    let mut errors: std::collections::BTreeMap<String, usize> = Default::default();
    for path in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
      t.files += 1;
      let src = match std::fs::read_to_string(path) {
        Ok(src) => src,
        Err(e) => {
          eprintln!("{path}: {e}");
          continue;
        },
      };
      match compare(path, &src, swc_syntax(path), opts) {
        Outcome::SwcError(e) => {
          t.swc_errors += 1;
          *errors
            .entry(format!("swc: {}", e.chars().take(70).collect::<String>()))
            .or_default() += 1;
        },
        Outcome::OxcError(e) => {
          t.oxc_errors += 1;
          let ext = path.rsplit('.').next().unwrap_or("");
          *errors
            .entry(format!(
              "oxc .{ext}: {}",
              e.chars().take(70).collect::<String>()
            ))
            .or_default() += 1;
        },
        Outcome::Compared(c) => {
          t.compared += 1;
          t.bytes += src.len();
          t.items += c.items;
          t.idents += c.idents;
          t.nodes += c.nodes;
          t.mismatched_items += c.mismatches.len();
          for (total, n) in t.roles.iter_mut().zip(c.roles) {
            *total += n;
          }
          t.unmatched_items += c.unmatched.len();
          if c.namespace_lookup {
            t.namespace_lookups += 1;
          }
          if let Some(n) = c.semantic_mismatches
            && n > 0
          {
            t.semantic_files += 1;
            t.semantic_items += n;
          }
          for item in &c.unmatched {
            let key = match item {
              binder_diff::Item::Ident(_, sym) => format!("ident {sym}"),
              binder_diff::Item::Node(kind, _) => format!("node {kind:?}"),
            };
            *unmatched_syms.entry(key).or_default() += 1;
          }
          if c.mismatches.is_empty() {
            t.identical += 1;
          } else {
            println!("DIFF {path}: {} of {} items", c.mismatches.len(), c.items);
            for m in c.mismatches.iter().take(show) {
              let (line, col) = line_col(&src, m.item.offset());
              let text = src.lines().nth(line - 1).unwrap_or("").trim();
              let text: String = text.chars().take(100).collect();
              println!("  {line}:{col} {:?} {}\n      | {text}", m.item, m.what);
            }
          }
          if opts.repeat > 0 {
            t.swc.push(c.timings.swc_resolver);
            t.semantic.push(c.timings.oxc_semantic);
            t.binder.push(c.timings.oxc_binder);
          }
        },
      }
    }
    report(list, &t, &unmatched_syms, opts);
    let mut errors: Vec<_> = errors.into_iter().collect();
    errors.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (message, n) in errors.iter().take(12) {
      println!("  skipped {n:>4}  {message}");
    }
  }
}

fn report(
  list: &str,
  t: &Totals,
  unmatched: &std::collections::BTreeMap<String, usize>,
  opts: Options,
) {
  println!("== {list}");
  println!(
    "files {}  swc parse errors {}  oxc parse errors (skipped) {}  compared {}",
    t.files, t.swc_errors, t.oxc_errors, t.compared
  );
  println!(
    "identical partitions {} / {}  items {} (identifiers {}, scoped nodes {})  mismatched items {}",
    t.identical, t.compared, t.items, t.idents, t.nodes, t.mismatched_items
  );
  println!(
    "matched items by SWC context: empty {}  unresolved {}  top level {}  other scopes {}",
    t.roles[0], t.roles[1], t.roles[2], t.roles[3]
  );
  println!(
    "SWC items with no oxc node {}  files with a namespace lookup {}",
    t.unmatched_items, t.namespace_lookups
  );
  for (key, n) in unmatched.iter().take(20) {
    println!("  unmatched {key}: {n}");
  }
  if opts.semantic_baseline {
    println!(
      "oxc_semantic baseline: {} files, {} identifiers whose binding class differs from SWC",
      t.semantic_files, t.semantic_items
    );
  }
  if opts.repeat > 0 {
    let line = |name: &str, v: &[Duration]| {
      let total: Duration = v.iter().sum();
      let mut sorted = v.to_vec();
      sorted.sort();
      let median = sorted.get(sorted.len() / 2).copied().unwrap_or_default();
      let p90 = sorted
        .get(sorted.len() * 9 / 10)
        .copied()
        .unwrap_or_default();
      println!(
        "  {name:<28} total {:>9.2} ms  median {:>7.1} us  p90 {:>7.1} us  {:>6.1} MB/s",
        total.as_secs_f64() * 1e3,
        median.as_secs_f64() * 1e6,
        p90.as_secs_f64() * 1e6,
        t.bytes as f64 / total.as_secs_f64().max(1e-9) / 1e6,
      );
    };
    println!(
      "timing (fastest of {} runs per file, {} bytes):",
      opts.repeat, t.bytes
    );
    line("swc resolver", &t.swc);
    line("oxc SemanticBuilder", &t.semantic);
    line("oxc Binder", &t.binder);
    let both: Vec<Duration> = t
      .semantic
      .iter()
      .zip(&t.binder)
      .map(|(a, b)| *a + *b)
      .collect();
    line("oxc SemanticBuilder + Binder", &both);
  }
  // A gate: a differing partition or an SWC identifier with no oxc node fails.
  if t.identical != t.compared || t.mismatched_items + t.unmatched_items > 0 {
    std::process::exit(1);
  }
}
