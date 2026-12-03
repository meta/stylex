//! Per-file time of the Flow front end's stages over a corpus.
//!
//! cargo run --release -p stylex_frontend_oxc --features bench-mimalloc --example flow_bench -- <list-file> [--iters N] [--stage S]...
//!
//! Stages: `flow-parse` (Flow's parser alone, with the front end's options),
//! `rewrite` (`flow::to_javascript`: parse, blank and facts) and `front-end`
//! (`parse_program` for a Flow `.js` file: fast path, rewrite and oxc). Each
//! round times every file once per stage (rounds round robin, first two
//! warm-up); the result is the mean over files of each file's median.

#[cfg(feature = "bench-mimalloc")]
extern crate swc_malloc;

use std::time::Instant;

use stylex_frontend_oxc::{Dialect, SourceType};

fn flow_options() -> flow_parser::ParseOptions {
  flow_parser::ParseOptions {
    components: true,
    enums: true,
    pattern_matching: true,
    records: false,
    esproposal_decorators: true,
    types: true,
    ambiguous_types: true,
    enable_types_in_comments: false,
    use_strict: false,
    module_ref_prefix: None,
    ambient: false,
    allow_return_outside_function: false,
    oxc_type_feature_parser_rules: false,
    attach_comments: false,
  }
}

fn run(stage: &str, source: &str) -> bool {
  match stage {
    "flow-parse" => {
      let (_program, errors) =
        flow_parser::parse_program_without_file(false, None, Some(flow_options()), Ok(source));
      errors.is_empty()
    },
    "rewrite" => stylex_frontend_oxc::flow::to_javascript(source).is_ok(),
    "front-end" => {
      let allocator = oxc_allocator::Allocator::default();
      stylex_frontend_oxc::parse_program(&allocator, source, Dialect::Flow, SourceType::Unambiguous)
        .is_ok()
    },
    other => panic!("unknown stage {other}"),
  }
}

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let list = args.first().expect("list file");
  let iters: usize = args
    .iter()
    .position(|a| a == "--iters")
    .and_then(|i| args.get(i + 1))
    .and_then(|v| v.parse().ok())
    .unwrap_or(10);
  let mut stages: Vec<String> = args
    .iter()
    .enumerate()
    .filter(|(_, a)| *a == "--stage")
    .filter_map(|(i, _)| args.get(i + 1).cloned())
    .collect();
  if stages.is_empty() {
    stages = ["flow-parse", "rewrite", "front-end"].map(String::from).to_vec();
  }
  let sources: Vec<String> = std::fs::read_to_string(list)
    .expect("list")
    .lines()
    .filter(|l| !l.trim().is_empty())
    .filter_map(|p| std::fs::read_to_string(p).ok())
    .collect();
  // A large stack, as the compiler gives its thread, so neither the parser
  // nor the rewrite allocates one per call.
  let child = std::thread::Builder::new()
    .stack_size(256 << 20)
    .spawn(move || {
      let ok: Vec<bool> = sources
        .iter()
        .map(|s| stages.iter().all(|stage| run(stage, s)))
        .collect();
      let mut samples = vec![vec![Vec::with_capacity(iters); sources.len()]; stages.len()];
      for round in 0..iters + 2 {
        for (i, source) in sources.iter().enumerate() {
          if !ok[i] {
            continue;
          }
          for (k, stage) in stages.iter().enumerate() {
            let t = Instant::now();
            std::hint::black_box(run(stage, source));
            if round >= 2 {
              samples[k][i].push(t.elapsed().as_nanos() as u64);
            }
          }
        }
      }
      let n = ok.iter().filter(|o| **o).count();
      let bytes: usize = sources
        .iter()
        .zip(&ok)
        .filter(|(_, o)| **o)
        .map(|(s, _)| s.len())
        .sum();
      println!(
        "files {} measured {n} (mean {:.1} KiB)",
        sources.len(),
        bytes as f64 / n.max(1) as f64 / 1024.0
      );
      for (k, stage) in stages.iter().enumerate() {
        let mut sum = 0u64;
        for (i, s) in samples[k].iter_mut().enumerate() {
          if ok[i] {
            s.sort_unstable();
            sum += s[s.len() / 2];
          }
        }
        println!("{stage}: {:.4} ms/file", sum as f64 / n.max(1) as f64 / 1e6);
      }
    })
    .unwrap();
  child.join().unwrap();
}
