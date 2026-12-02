//! Parses each file in a list with the oxc front end and reports failures
//! (parse errors and lowering gaps), for parity work.
//!
//! cargo run --release -p stylex_frontend_oxc --example oxc_check -- <list-file>

use std::fs;

use stylex_frontend_oxc::{Dialect, SourceType, parse_module};
use swc_core::common::{FileName, SourceMap, comments::SingleThreadedComments, sync::Lrc};

fn dialect(path: &str) -> Dialect {
  if path.ends_with(".tsx") {
    Dialect::Tsx
  } else if [".ts", ".mts", ".cts"].iter().any(|e| path.ends_with(e)) {
    Dialect::TypeScript
  } else {
    Dialect::Flow
  }
}

fn main() {
  let list = std::env::args().nth(1).expect("list file");
  let (mut ok, mut failed) = (0, 0);
  for path in fs::read_to_string(list).expect("read list").lines() {
    let Ok(source) = fs::read_to_string(path) else {
      continue;
    };
    let cm: Lrc<SourceMap> = Lrc::default();
    let file = cm.new_source_file(FileName::Real(path.into()).into(), source.clone());
    let comments = SingleThreadedComments::default();
    match parse_module(&file, &comments, dialect(path), SourceType::Module, None) {
      Ok(_) => ok += 1,
      Err(error) => {
        failed += 1;
        let line = source[..error.start.min(source.len())]
          .matches('\n')
          .count()
          + 1;
        let snippet: String = source[error.start.min(source.len())..]
          .chars()
          .take(60)
          .collect();
        println!("{path}:{line}: {} | {snippet:?}", error.message);
      },
    }
  }
  println!("oxc parsed {ok}, failed {failed}");
}
