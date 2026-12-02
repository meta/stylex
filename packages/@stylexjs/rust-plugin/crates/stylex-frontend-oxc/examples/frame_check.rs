//! Compares the oxc code-frame port (`stylex_frontend_oxc::frame`) with
//! `stylex-diagnostics` on the frames the suites locate, captured with
//! `STYLEX_CAPTURE_FRAMES=<file>` (see the root crate's
//! `src/utils/frame_capture.rs`).
//!
//! For each record: parse the quoted text with `FrameModule`, raise the
//! fault expression from its IR JSON, find it, and compare the span and
//! line; for a reported error also compare the rendered frame bytes.
//!
//! cargo run --release -p stylex_frontend_oxc --example frame_check -- <frames.jsonl>

use oxc_allocator::Allocator;
use oxc_ast::builder::AstBuilder;
use serde_json::Value;
use stylex_frontend_oxc::frame::{FrameModule, FrameSource, stylex_error};
use stylex_frontend_oxc::raise_ir::Raise;
use stylex_frontend_oxc::{Dialect, SourceType};
use swc_core::ecma::ast as ir;

fn dialect(file: &str) -> Dialect {
  if file.ends_with(".tsx") {
    Dialect::Tsx
  } else if file.ends_with(".ts") || file.ends_with(".mts") || file.ends_with(".cts") {
    Dialect::TypeScript
  } else {
    Dialect::JavaScript
  }
}

fn urls(message: &str) -> Vec<&str> {
  // StyleX's URL_REGEX: `https?://` up to whitespace.
  let mut out = Vec::new();
  let mut rest = message;
  while let Some(i) = rest.find("http") {
    let tail = &rest[i..];
    if tail.starts_with("http://") || tail.starts_with("https://") {
      let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
      out.push(&tail[..end]);
      rest = &tail[end..];
    } else {
      rest = &tail[4..];
    }
  }
  out
}

fn main() {
  let path = std::env::args().nth(1).expect("frames.jsonl");
  let text = std::fs::read_to_string(path).expect("read");
  let mut seen = std::collections::HashSet::new();
  let (mut records, mut same_span, mut differ_span, mut not_raised, mut parse_failed) =
    (0, 0, 0, 0, 0);
  let (mut rendered_same, mut rendered_differ) = (0, 0);
  for line in text.lines() {
    if !seen.insert(line.to_owned()) {
      continue;
    }
    records += 1;
    let record: Value = serde_json::from_str(line).expect("json");
    let file = record["file"].as_str().unwrap_or("");
    let source = record["source"].as_str().unwrap_or("");
    let target: ir::Expr = match serde_json::from_value(record["target"].clone()) {
      Ok(target) => target,
      Err(_) => {
        not_raised += 1;
        continue;
      },
    };
    let allocator = Allocator::default();
    let module = match FrameModule::parse(&allocator, source, dialect(file), SourceType::Module) {
      Ok(module) => module,
      Err(error) => {
        parse_failed += 1;
        eprintln!("PARSE {file}: {error}");
        continue;
      },
    };
    let raise = Raise {
      ast: AstBuilder::new(&allocator),
      alloc: &allocator,
      base: 0,
      contexts: None,
    };
    let Some(target) =
      std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| raise.expr(&target)))
        .ok()
        .flatten()
    else {
      not_raised += 1;
      continue;
    };
    // A refusal about a binding frames its declaration, else the fault.
    let declared = record["declaration"]
      .as_str()
      .and_then(|name| module.find_declaration(name));
    let found = declared
      .or_else(|| module.find_expression(&allocator, &target))
      .filter(|s| !(s.start == 0 && s.end == 0))
      .map(|s| (s.start, s.end));
    let old: Option<(u32, u32)> = serde_json::from_value(record["span"].clone()).unwrap_or(None);
    let old_line = record["line"].as_u64().map(|l| l as usize);
    let new_line = found.map(|(lo, _)| module.index.line(lo));
    if found == old && new_line == old_line {
      same_span += 1;
    } else {
      differ_span += 1;
      if differ_span <= 10 {
        eprintln!("SPAN {file}: old {old:?} line {old_line:?}, new {found:?} line {new_line:?}");
      }
    }
    if let (Some(message), Some(rendered)) =
      (record["message"].as_str(), record["rendered"].as_str())
    {
      let frame = stylex_error(
        FrameSource {
          name: file,
          text: source,
          index: &module.index,
        },
        found,
        message,
        &urls(message),
      );
      if frame == rendered {
        rendered_same += 1;
      } else {
        rendered_differ += 1;
        if rendered_differ <= 5 {
          eprintln!("RENDER {file}\n--- old\n{rendered}\n--- new\n{frame}");
        }
      }
    }
  }
  println!(
    "records {records} span+line same {same_span} differ {differ_span} not-raised {not_raised} parse-failed {parse_failed}; rendered same {rendered_same} differ {rendered_differ}"
  );
  if differ_span + rendered_differ + not_raised + parse_failed > 0 {
    std::process::exit(1);
  }
}
