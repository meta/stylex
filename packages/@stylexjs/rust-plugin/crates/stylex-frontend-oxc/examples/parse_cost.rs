//! Parse cost split: oxc parse alone, oxc parse + lowering, SWC parse.
//!
//! cargo run --release -p stylex_frontend_oxc --example parse_cost -- <list-file> [iters]

use std::time::Instant;

use swc_core::common::{FileName, SourceMap, comments::SingleThreadedComments, sync::Lrc};

fn dialect_for(path: &str) -> stylex_frontend_oxc::Dialect {
  if path.ends_with(".tsx") {
    stylex_frontend_oxc::Dialect::Tsx
  } else if path.ends_with(".ts") || path.ends_with(".mts") || path.ends_with(".cts") {
    stylex_frontend_oxc::Dialect::TypeScript
  } else {
    stylex_frontend_oxc::Dialect::JavaScript
  }
}

fn swc_syntax(path: &str) -> swc_ecma_parser::Syntax {
  use swc_ecma_parser::{EsSyntax, Syntax, TsSyntax};
  if path.ends_with(".tsx") {
    Syntax::Typescript(TsSyntax {
      tsx: true,
      decorators: true,
      ..Default::default()
    })
  } else if path.ends_with(".ts") {
    Syntax::Typescript(TsSyntax {
      decorators: true,
      ..Default::default()
    })
  } else {
    Syntax::Es(EsSyntax {
      jsx: true,
      decorators: true,
      ..Default::default()
    })
  }
}

fn best<F: FnMut()>(iters: usize, mut f: F) -> u128 {
  let mut b = u128::MAX;
  for _ in 0..iters {
    let t = Instant::now();
    f();
    b = b.min(t.elapsed().as_nanos());
  }
  b
}

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let list = std::fs::read_to_string(&args[0]).expect("list");
  let iters: usize = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(5);
  let (mut t_parse, mut t_lower, mut t_swc, mut n, mut bytes) =
    (0u128, 0u128, 0u128, 0usize, 0usize);
  for path in list.lines().filter(|l| !l.is_empty()) {
    let Ok(src) = std::fs::read_to_string(path) else {
      continue;
    };
    let cm: Lrc<SourceMap> = Default::default();
    let file = cm.new_source_file(FileName::Real(path.into()).into(), src.clone());
    let dialect = dialect_for(path);
    // Skip files either side rejects.
    if stylex_frontend_oxc::parse_module(
      &file,
      &SingleThreadedComments::default(),
      dialect,
      stylex_frontend_oxc::SourceType::Module,
      None,
    )
    .is_err()
    {
      continue;
    }
    let syntax = swc_syntax(path);
    let swc_ok = swc_ecma_parser::parse_file_as_module(
      &file,
      syntax,
      Default::default(),
      Some(&SingleThreadedComments::default()),
      &mut vec![],
    )
    .is_ok();
    if !swc_ok {
      continue;
    }
    n += 1;
    bytes += src.len();
    t_parse += best(iters, || {
      let alloc = oxc_allocator::Allocator::default();
      let st = match dialect {
        stylex_frontend_oxc::Dialect::Tsx => oxc_span::SourceType::tsx(),
        stylex_frontend_oxc::Dialect::TypeScript => oxc_span::SourceType::ts(),
        _ => oxc_span::SourceType::jsx(),
      }
      .with_module(true);
      let ret = oxc_parser::Parser::new(&alloc, &src, st)
        .with_options(oxc_parser::ParseOptions {
          preserve_parens: true,
          ..Default::default()
        })
        .parse();
      std::hint::black_box(&ret.program);
    });
    t_lower += best(iters, || {
      let c = SingleThreadedComments::default();
      let r = stylex_frontend_oxc::parse_module(
        &file,
        &c,
        dialect,
        stylex_frontend_oxc::SourceType::Module,
        None,
      );
      std::hint::black_box(&r.is_ok());
    });
    t_swc += best(iters, || {
      let c = SingleThreadedComments::default();
      let r = swc_ecma_parser::parse_file_as_module(
        &file,
        syntax,
        Default::default(),
        Some(&c),
        &mut vec![],
      );
      std::hint::black_box(&r.is_ok());
    });
  }
  println!(
    "files {n} bytes {bytes} | oxc parse {:.1} ms | oxc parse+lower+comments {:.1} ms | swc parse+comments {:.1} ms",
    t_parse as f64 / 1e6,
    t_lower as f64 / 1e6,
    t_swc as f64 / 1e6
  );
}
