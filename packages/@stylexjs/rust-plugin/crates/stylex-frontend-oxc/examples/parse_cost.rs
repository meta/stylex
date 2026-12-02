//! Parse cost split: oxc parse alone (with and without the token list), the
//! oxc front end (parse + lowering + comments, and with `--bind` also
//! binding) and SWC (parse + comments, and with `--bind` also `resolver`).
//!
//! cargo run --release -p stylex_frontend_oxc --example parse_cost -- <list-file> [iters] [--bind] [--flow] [--oxc-only]

use std::time::Instant;

// With `--features bench-mimalloc`, measure with the addon's allocator.
#[cfg(feature = "bench-mimalloc")]
use swc_malloc as _;

use swc_core::common::{
  FileName, GLOBALS, Globals, Mark, SourceMap, comments::SingleThreadedComments, sync::Lrc,
};

fn dialect_for(path: &str, flow: bool) -> stylex_frontend_oxc::Dialect {
  if flow && (path.ends_with(".js") || path.ends_with(".jsx")) {
    stylex_frontend_oxc::Dialect::Flow
  } else if path.ends_with(".tsx") {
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

fn oxc_parse(src: &str, dialect: stylex_frontend_oxc::Dialect, tokens: bool) {
  let alloc = oxc_allocator::Allocator::default();
  let st = match dialect {
    stylex_frontend_oxc::Dialect::Tsx => oxc_span::SourceType::tsx(),
    stylex_frontend_oxc::Dialect::TypeScript => oxc_span::SourceType::ts(),
    _ => oxc_span::SourceType::jsx(),
  }
  .with_module(true);
  let options = oxc_parser::ParseOptions {
    preserve_parens: true,
    ..Default::default()
  };
  if tokens {
    let ret = oxc_parser::Parser::new(&alloc, src, st)
      .with_options(options)
      .with_config(oxc_parser::config::TokensParserConfig)
      .parse();
    std::hint::black_box(&ret.program);
  } else {
    let ret = oxc_parser::Parser::new(&alloc, src, st)
      .with_options(options)
      .parse();
    std::hint::black_box(&ret.program);
  }
}

fn ms(ns: u128) -> f64 {
  ns as f64 / 1e6
}

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let list = std::fs::read_to_string(&args[0]).expect("list");
  let bind = args.iter().any(|a| a == "--bind");
  // `--oxc-only`: run only the oxc front end, once per file (for profilers).
  let oxc_only = args.iter().any(|a| a == "--oxc-only");
  // `--flow`: parse `.js` and `.jsx` as the compiler does (Flow dialect: the
  // oxc front end parses them as JavaScript and guards Flow-only shapes).
  let flow = args.iter().any(|a| a == "--flow");
  let iters: usize = args
    .iter()
    .skip(1)
    .find_map(|v| v.parse().ok())
    .unwrap_or(5);
  let globals = Globals::new();
  GLOBALS.set(&globals, || {
    let marks = bind.then(|| (Mark::new(), Mark::new()));
    let (mut t_parse, mut t_tokens, mut t_lower, mut t_swc) = (0u128, 0u128, 0u128, 0u128);
    let (mut t_drop, mut t_binder, mut t_cold) = (0u128, 0u128, 0u128);
    let mut phases = stylex_frontend_oxc::Phases::default();
    let (mut n, mut bytes, mut swc_bound) = (0usize, 0usize, 0usize);
    for path in list.lines().filter(|l| !l.is_empty()) {
      let Ok(src) = std::fs::read_to_string(path) else {
        continue;
      };
      let cm: Lrc<SourceMap> = Default::default();
      let file = cm.new_source_file(FileName::Real(path.into()).into(), src.clone());
      let dialect = dialect_for(path, flow);
      if oxc_only {
        let r = stylex_frontend_oxc::parse_module(
          &file,
          &SingleThreadedComments::default(),
          dialect,
          stylex_frontend_oxc::SourceType::Module,
          marks,
        );
        std::hint::black_box(&r.is_ok());
        continue;
      }
      // Skip files either side rejects.
      let Ok((_, _, bound)) = stylex_frontend_oxc::parse_module(
        &file,
        &SingleThreadedComments::default(),
        dialect,
        stylex_frontend_oxc::SourceType::Module,
        marks,
      ) else {
        continue;
      };
      if bind && !bound {
        swc_bound += 1;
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
      t_parse += best(iters, || oxc_parse(&src, dialect, false));
      t_tokens += best(iters, || oxc_parse(&src, dialect, true));
      // The same parse right after a full front-end run, whose lowering and
      // IR drop evict the parser's code and data from the caches.
      let mut b = u128::MAX;
      for _ in 0..iters {
        let c = SingleThreadedComments::default();
        let r = stylex_frontend_oxc::parse_module(
          &file,
          &c,
          dialect,
          stylex_frontend_oxc::SourceType::Module,
          marks,
        );
        drop(r);
        let t = Instant::now();
        oxc_parse(&src, dialect, true);
        b = b.min(t.elapsed().as_nanos());
      }
      t_cold += b;
      t_lower += best(iters, || {
        let c = SingleThreadedComments::default();
        let r = stylex_frontend_oxc::parse_module(
          &file,
          &c,
          dialect,
          stylex_frontend_oxc::SourceType::Module,
          marks,
        );
        std::hint::black_box(&r.is_ok());
      });
      if let Some((unresolved, top_level)) = marks {
        // The binder's own walk (parse excluded).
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
        let typescript = !matches!(dialect, stylex_frontend_oxc::Dialect::JavaScript);
        t_binder += best(iters, || {
          let binder =
            stylex_frontend_oxc::bind::Binder::new(&ret.program, unresolved, top_level, typescript);
          std::hint::black_box(&binder);
        });
      }
      // Each phase of the front end, best of `iters`.
      let mut file_best: Option<stylex_frontend_oxc::Phases> = None;
      for _ in 0..iters {
        let mut p = stylex_frontend_oxc::Phases::default();
        let c = SingleThreadedComments::default();
        let r = stylex_frontend_oxc::parse_module_timed(
          &file,
          &c,
          dialect,
          stylex_frontend_oxc::SourceType::Module,
          marks,
          Some(&mut p),
        );
        std::hint::black_box(&r.is_ok());
        file_best = Some(match file_best {
          None => p,
          Some(b) => stylex_frontend_oxc::Phases {
            parse: b.parse.min(p.parse),
            bind: b.bind.min(p.bind),
            lower: b.lower.min(p.lower),
            comments: b.comments.min(p.comments),
            flow: b.flow.min(p.flow),
          },
        });
      }
      if let Some(b) = file_best {
        phases.parse += b.parse;
        phases.bind += b.bind;
        phases.lower += b.lower;
        phases.comments += b.comments;
        phases.flow += b.flow;
      }
      // Dropping the IR is part of every measurement above; time it alone.
      let mut drop_best = u128::MAX;
      for _ in 0..iters {
        let c = SingleThreadedComments::default();
        let r = stylex_frontend_oxc::parse_module(
          &file,
          &c,
          dialect,
          stylex_frontend_oxc::SourceType::Module,
          marks,
        );
        let t = Instant::now();
        drop(r);
        drop_best = drop_best.min(t.elapsed().as_nanos());
      }
      t_drop += drop_best;
      t_swc += best(iters, || {
        let c = SingleThreadedComments::default();
        let r = swc_ecma_parser::parse_file_as_module(
          &file,
          syntax,
          Default::default(),
          Some(&c),
          &mut vec![],
        );
        if let (Some((unresolved, top_level)), Ok(module)) = (marks, r) {
          use swc_core::ecma::visit::VisitMutWith;
          let mut module = module;
          module.visit_mut_with(&mut swc_core::ecma::transforms::base::resolver(
            unresolved,
            top_level,
            syntax.typescript(),
          ));
          std::hint::black_box(&module);
        }
      });
    }
    let what = if bind { "+bind" } else { "" };
    println!(
      "files {n} bytes {bytes} | oxc parse {:.1} ms | oxc parse with tokens {:.1} ms | oxc parse+lower+comments{what} {:.1} ms | swc parse+comments{} {:.1} ms",
      ms(t_parse),
      ms(t_tokens),
      ms(t_lower),
      if bind { "+resolver" } else { "" },
      ms(t_swc),
    );
    println!("of which dropping the oxc IR {:.1} ms", ms(t_drop));
    println!("oxc parse with tokens right after a front-end run {:.1} ms", ms(t_cold));
    println!(
      "front-end phases (best per file): parse {:.1} ms | bind {:.1} ms | lower {:.1} ms | comments {:.1} ms",
      phases.parse.as_secs_f64() * 1e3,
      phases.bind.as_secs_f64() * 1e3,
      phases.lower.as_secs_f64() * 1e3,
      phases.comments.as_secs_f64() * 1e3,
    );
    if bind {
      println!("of which the binder's walk {:.1} ms", ms(t_binder));
      println!("files the binder left to SWC's resolver: {swc_bound}");
    }
  });
}
