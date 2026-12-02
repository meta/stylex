//! Flow rewrite check over a corpus: for each file, Flow's parser accepts it,
//! the rewrite succeeds, and oxc accepts the rewritten text.
//!
//! cargo run --release -p stylex_frontend_oxc --example flow_check -- <list-file> [--show N] [--dump DIR] [--plain]
//!
//! The list file has one path per line. Prints counts by outcome and, for
//! the first N oxc failures, the message and the rewritten line. `--plain`
//! parses the files as they are, without the rewrite.

use std::collections::BTreeMap;

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let list = args.first().expect("list file");
  let show: usize = args
    .iter()
    .position(|a| a == "--show")
    .and_then(|i| args.get(i + 1))
    .and_then(|v| v.parse().ok())
    .unwrap_or(10);
  let dump = args
    .iter()
    .position(|a| a == "--dump")
    .and_then(|i| args.get(i + 1))
    .cloned();
  let files: Vec<String> = std::fs::read_to_string(list)
    .expect("read list")
    .lines()
    .filter(|l| !l.trim().is_empty())
    .map(str::to_owned)
    .collect();
  let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
  let mut shown = 0;
  for path in &files {
    let Ok(source) = std::fs::read_to_string(path) else {
      *outcomes.entry("unreadable".into()).or_default() += 1;
      continue;
    };
    let rewritten = if args.iter().any(|a| a == "--plain") {
      Ok(stylex_frontend_oxc::flow::FlowSource {
        text: source.clone(),
        map: None,
        facts: Default::default(),
      })
    } else {
      stylex_frontend_oxc::flow::to_javascript(&source)
    };
    match rewritten {
      Err(stylex_frontend_oxc::flow::FlowError::Parse { message, .. }) => {
        *outcomes
          .entry(format!("flow parse error: {message}"))
          .or_default() += 1;
      },
      Err(
        error @ (stylex_frontend_oxc::flow::FlowError::Unsupported { .. }
        | stylex_frontend_oxc::flow::FlowError::Invalid { .. }
        | stylex_frontend_oxc::flow::FlowError::TooDeep { .. }),
      ) => {
        *outcomes.entry(error.message()).or_default() += 1;
      },
      Ok(out) => {
        if let Some(dir) = &dump {
          let name = path.replace('/', "_");
          std::fs::write(format!("{dir}/{name}"), &out.text).unwrap();
        }
        // oxc reports any error in a file with an `@flow` pragma as "Flow is
        // not supported"; hide the pragma to see the real error.
        let text = out.text.replace("@flow", "@flo_");
        let allocator = oxc_allocator::Allocator::default();
        let ret = oxc_parser::Parser::new(
          &allocator,
          &text,
          oxc_span::SourceType::jsx().with_module(true),
        )
        .parse();
        if let Some(error) = ret.diagnostics.first() {
          *outcomes.entry("oxc rejects rewrite".into()).or_default() += 1;
          if shown < show {
            shown += 1;
            let at = error
              .labels
              .first()
              .map_or(0, |label| label.offset() as usize);
            let line_start = out.text[..at].rfind('\n').map_or(0, |i| i + 1);
            let line_end = out.text[at..].find('\n').map_or(out.text.len(), |i| at + i);
            let orig_end = source[line_start..]
              .find('\n')
              .map_or(source.len(), |i| line_start + i);
            println!("{path}: {}", error.message);
            println!(
              "  flow: {}",
              &source[line_start..orig_end.min(source.len())]
            );
            println!("  js:   {}", &out.text[line_start..line_end]);
          }
        } else {
          *outcomes
            .entry(if out.map.is_some() {
              "ok (offset map)".into()
            } else if out.text == source {
              "ok (no Flow syntax)".into()
            } else {
              "ok".into()
            })
            .or_default() += 1;
        }
      },
    }
  }
  println!("files {}", files.len());
  for (outcome, count) in outcomes {
    println!("{count:6} {outcome}");
  }
}
