//! A digest of what the Flow front end makes of each file, to compare two
//! builds: the rewrite (`flow::to_javascript`: text, offset map and facts,
//! or the error) and `parse_program` (the oxc program, or the error), then
//! `flow_ast::apply` and `FlowSource::unrestorable` on it.
//!
//! cargo run --release -p stylex_frontend_oxc --example flow_digest -- <list-file> > digest.tsv

use std::hash::{DefaultHasher, Hash, Hasher};

use stylex_frontend_oxc::{Dialect, SourceType};

fn digest(text: &str) -> String {
  let mut hasher = DefaultHasher::new();
  text.hash(&mut hasher);
  format!("{:016x}:{}", hasher.finish(), text.len())
}

fn main() {
  let list = std::env::args().nth(1).expect("list file");
  let files: Vec<String> = std::fs::read_to_string(list)
    .expect("list")
    .lines()
    .filter(|l| !l.trim().is_empty())
    .map(str::to_owned)
    .collect();
  std::thread::Builder::new()
    .stack_size(512 << 20)
    .spawn(move || {
      for path in &files {
        let Ok(source) = std::fs::read_to_string(path) else {
          println!("{path}\tunreadable");
          continue;
        };
        let rewrite = match stylex_frontend_oxc::flow::to_javascript(&source) {
          Ok(flow) => digest(&format!("{flow:?}")),
          Err(error) => format!("error {:?} {}", error.range(), error.message()),
        };
        let allocator = oxc_allocator::Allocator::default();
        let parsed = match stylex_frontend_oxc::parse_program(
          &allocator,
          &source,
          Dialect::Flow,
          SourceType::Unambiguous,
        ) {
          Ok(parsed) => {
            let before = format!(
              "{:?}{:?}{:?}{:?}",
              parsed.program, parsed.source_type, parsed.past_bounds, parsed.flow
            );
            // The facts applied as the compiler applies them, and what a
            // reprint would lose.
            let applied = match &parsed.flow {
              Some(flow) => {
                let mut program = parsed.program;
                let restored =
                  stylex_frontend_oxc::flow_ast::apply(&mut program, &allocator, &source, flow);
                let lost = flow.unrestorable(&source, &restored);
                format!("{program:?}{restored:?}{lost:?}")
              },
              None => String::new(),
            };
            format!("{}\t{}", digest(&before), digest(&applied))
          },
          Err(error) => format!("error {}..{} {}", error.start, error.end, error.message),
        };
        println!("{path}\t{rewrite}\t{parsed}");
      }
    })
    .unwrap()
    .join()
    .unwrap();
}
