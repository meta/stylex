//! Flow parse cost per file: the oxc front end's Flow path (Flow's parser,
//! blanking, oxc parse and lowering), its parts, a fast path that tries oxc
//! on the original text first, and the SWC Flow parser.
//!
//! cargo run --release -p stylex_frontend_oxc --features bench-mimalloc --example flow_bench -- <list-file> [iterations]
//!
//! Single thread with the compiler's 256 MiB parser stack, warm; each number
//! is the median of `iterations` runs (10
//! by default) per file, summed over files every mode parses. Modes:
//!
//! - `swc`: the SWC Flow parser (`Syntax::Flow`, as the compiler configures
//!   it) to its AST, which is the IR;
//! - `flow`: always through Flow's parser (`parse_module_through_flow`, no
//!   binding): Flow's parser, blanking, oxc parse and lowering to the IR;
//! - `blank`: Flow's parser and blanking alone;
//! - `js`: `parse_module` with `Dialect::JavaScript` on the original text, for
//!   files whose Flow rewrite changes nothing (plain JavaScript);
//! - `fast`: `parse_module` with `Dialect::Flow`, which tries oxc on the
//!   original text first and goes through Flow's parser only if that fails
//!   or meets `<` ... `>(` (the type argument guard).

#[cfg(feature = "bench-mimalloc")]
use swc_malloc as _;

use std::time::Instant;

use swc_core::common::{FileName, SourceMap, comments::SingleThreadedComments, sync::Lrc};

fn median(samples: &mut [u128]) -> u128 {
  samples.sort_unstable();
  samples[samples.len() / 2]
}

fn time<F: FnMut() -> bool>(iterations: usize, mut f: F) -> (u128, bool) {
  let mut samples = Vec::with_capacity(iterations);
  let mut ok = false;
  for _ in 0..iterations {
    let start = Instant::now();
    ok = f();
    samples.push(start.elapsed().as_nanos());
  }
  (median(&mut samples), ok)
}

fn swc_syntax() -> swc_ecma_parser::Syntax {
  swc_ecma_parser::Syntax::Flow(swc_ecma_parser::FlowSyntax {
    jsx: true,
    all: true,
    decorators: true,
    enums: true,
    components: true,
    ..Default::default()
  })
}

fn main() {
  // The compiler parses on a thread with a 256 MiB stack; so does this.
  std::thread::Builder::new()
    .stack_size(256 << 20)
    .spawn(run)
    .unwrap()
    .join()
    .unwrap();
}

fn run() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let list = std::fs::read_to_string(&args[0]).expect("list");
  let iterations: usize = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(10);
  let parse = |file: &swc_core::common::SourceFile, dialect| {
    stylex_frontend_oxc::parse_module(
      file,
      &SingleThreadedComments::default(),
      dialect,
      stylex_frontend_oxc::SourceType::Module,
      None,
    )
    .is_ok()
  };
  let (mut swc, mut flow, mut blank, mut fast) = (0u128, 0u128, 0u128, 0u128);
  let mut parser_only = 0u128;
  let mut unsound = 0usize;
  let (mut js, mut js_flow, mut js_swc) = (0u128, 0u128, 0u128);
  let (mut files, mut plain, mut bytes, mut fast_hits) = (0usize, 0usize, 0usize, 0usize);
  for path in list.lines().filter(|l| !l.is_empty()) {
    let Ok(src) = std::fs::read_to_string(path) else {
      continue;
    };
    let cm: Lrc<SourceMap> = Default::default();
    let file = cm.new_source_file(FileName::Real(path.into()).into(), src.clone());
    // Warm up, and skip files either side rejects.
    let swc_ok = swc_ecma_parser::parse_file_as_module(
      &file,
      swc_syntax(),
      Default::default(),
      None,
      &mut Vec::new(),
    )
    .is_ok();
    if !swc_ok || !parse(&file, stylex_frontend_oxc::Dialect::Flow) {
      continue;
    }
    let is_plain = stylex_frontend_oxc::flow::to_javascript(&src).is_ok_and(|out| out.text == src);
    let (t_swc, _) = time(iterations, || {
      swc_ecma_parser::parse_file_as_module(
        &file,
        swc_syntax(),
        Default::default(),
        None,
        &mut Vec::new(),
      )
      .is_ok()
    });
    let (t_flow, _) = time(iterations, || {
      stylex_frontend_oxc::parse_module_through_flow(
        &file,
        &SingleThreadedComments::default(),
        stylex_frontend_oxc::SourceType::Module,
        None,
      )
      .is_ok()
    });
    let (t_default, _) = time(iterations, || {
      parse(&file, stylex_frontend_oxc::Dialect::Flow)
    });
    let (t_blank, _) = time(iterations, || {
      stylex_frontend_oxc::flow::to_javascript(&src).is_ok()
    });
    let (t_parser, _) = time(iterations, || {
      let options = flow_parser::ParseOptions {
        components: true,
        enums: true,
        pattern_matching: true,
        esproposal_decorators: true,
        enable_types_in_comments: false,
        ..Default::default()
      };
      let (program, errors) =
        flow_parser::parse_program_without_file(false, None, Some(options), Ok(&src));
      std::hint::black_box(&program);
      errors.is_empty()
    });
    parser_only += t_parser;
    let (t_js, js_ok) = time(iterations, || {
      parse(&file, stylex_frontend_oxc::Dialect::JavaScript) && !has_type_argument_shape(&src)
    });
    if js_ok && !is_plain {
      // The fast path would read a file with Flow syntax as JavaScript.
      unsound += 1;
      println!("fast path reads Flow as JavaScript: {path}");
    }
    if js_ok {
      fast_hits += 1;
    }
    let t_fast = t_default;
    files += 1;
    bytes += src.len();
    swc += t_swc;
    flow += t_flow;
    blank += t_blank;
    fast += t_fast;
    if is_plain {
      plain += 1;
      js += t_js;
      js_flow += t_flow;
      js_swc += t_swc;
    }
  }
  let per = |total: u128, n: usize| total as f64 / 1e6 / n.max(1) as f64;
  println!(
    "files {files} ({:.1} KiB mean), {plain} without Flow syntax",
    bytes as f64 / 1024.0 / files.max(1) as f64
  );
  println!("ms/file over all files (median of {iterations} each):");
  println!("  swc   {:.4}", per(swc, files));
  println!(
    "  flow  {:.4}  (Flow's parser and blanking {:.4}, Flow's parser alone {:.4})",
    per(flow, files),
    per(blank, files),
    per(parser_only, files)
  );
  println!(
    "  fast  {:.4}  ({fast_hits} files took the fast path, {unsound} of them with Flow syntax)",
    per(fast, files)
  );
  println!("ms/file over the files without Flow syntax:");
  println!("  swc   {:.4}", per(js_swc, plain));
  println!("  flow  {:.4}", per(js_flow, plain));
  println!("  js    {:.4}", per(js, plain));
}

/// The fast path's guard on the original text: a `>` followed by `(` or a
/// template after some `<` (`f<T>(x)` reads as comparisons in JavaScript).
/// The front end checks tokens; this checks bytes, which is coarser, so it
/// sends more files to the Flow path, never fewer.
fn has_type_argument_shape(src: &str) -> bool {
  let bytes = src.as_bytes();
  let Some(first_lt) = bytes.iter().position(|&b| b == b'<') else {
    return false;
  };
  bytes[first_lt..]
    .windows(2)
    .any(|w| w[0] == b'>' && matches!(w[1], b'(' | b'`'))
}
