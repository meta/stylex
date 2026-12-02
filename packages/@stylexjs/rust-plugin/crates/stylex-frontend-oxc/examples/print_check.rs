//! Replays a print corpus (JSONL lines `{"kind", "node", "code"}` captured
//! from `emit_owned_node` with `STYLEX_CAPTURE_PRINT`) through the oxc front
//! end's printer and compares with SWC's output.
//!
//! cargo run --release -p stylex_frontend_oxc --example print_check -- <corpus.jsonl>... \
//!   [--show N] [--layout] [--time]
//!
//! `--layout` prints with the SWC-layout rules only (no `oxc_codegen`), to
//! tell a difference in the oxc part from one in the layout part. `--time`
//! also times SWC's codegen and this printer on every node.

use std::any::Any;
use std::time::Instant;

use serde_json::Value;
use stylex_frontend_oxc::print::{Mode, oxc_prints, print_any_with};
use swc_core::common::{SourceMap, sync::Lrc};
use swc_core::ecma::ast::Number;
use swc_core::ecma::ast::{Decl, Expr, JSXAttrOrSpread, ModuleItem, Pat, Stmt};
use swc_core::ecma::codegen::{Config, Emitter, Node, text_writer::JsWriter};
use swc_core::ecma::visit::{VisitMut, VisitMutWith};

enum Parsed {
  Expr(Expr),
  Stmt(Stmt),
  ModuleItem(ModuleItem),
  Decl(Decl),
  Jsx(JSXAttrOrSpread),
  Pat(Pat),
}

impl Parsed {
  fn parse(kind: &str, node: Value) -> Result<Self, String> {
    let e = |e: serde_json::Error| e.to_string();
    Ok(match kind {
      "Expr" => Self::Expr(serde_json::from_value(node).map_err(e)?),
      "Stmt" => Self::Stmt(serde_json::from_value(node).map_err(e)?),
      "ModuleItem" => Self::ModuleItem(serde_json::from_value(node).map_err(e)?),
      "Decl" => Self::Decl(serde_json::from_value(node).map_err(e)?),
      "JSXAttrOrSpread" => Self::Jsx(serde_json::from_value(node).map_err(e)?),
      "Pat" => Self::Pat(serde_json::from_value(node).map_err(e)?),
      _ => return Err(format!("unknown kind {kind}")),
    })
  }

  fn restore(&mut self) {
    match self {
      Self::Expr(n) => n.visit_mut_with(&mut RestoreNonFinite),
      Self::Stmt(n) => n.visit_mut_with(&mut RestoreNonFinite),
      Self::ModuleItem(n) => n.visit_mut_with(&mut RestoreNonFinite),
      Self::Decl(n) => n.visit_mut_with(&mut RestoreNonFinite),
      Self::Jsx(n) => n.visit_mut_with(&mut RestoreNonFinite),
      Self::Pat(n) => n.visit_mut_with(&mut RestoreNonFinite),
    }
  }

  fn any(&self) -> &dyn Any {
    match self {
      Self::Expr(n) => n,
      Self::Stmt(n) => n,
      Self::ModuleItem(n) => n,
      Self::Decl(n) => n,
      Self::Jsx(n) => n,
      Self::Pat(n) => n,
    }
  }

  fn swc(&self) -> String {
    match self {
      Self::Expr(n) => swc_print(n),
      Self::Stmt(n) => swc_print(n),
      Self::ModuleItem(n) => swc_print(n),
      Self::Decl(n) => swc_print(n),
      Self::Jsx(n) => swc_print(n),
      Self::Pat(n) => swc_print(n),
    }
  }
}

/// `emit_owned_node`'s SWC path (the node is already normalized).
fn swc_print<N: Node>(node: &N) -> String {
  let cm = Lrc::new(SourceMap::default());
  let mut out = Vec::new();
  {
    let mut emitter = Emitter {
      cfg: Config::default(),
      cm: cm.clone(),
      comments: None,
      wr: JsWriter::new(cm, "\n", &mut out, None),
    };
    node.emit_with(&mut emitter).unwrap();
  }
  String::from_utf8(out).unwrap()
}

/// JSON has no non-finite numbers (serde writes `null`): take the value from
/// `raw` (`1e999`), else assume `Infinity`.
fn restore_non_finite(node: &mut Value) {
  match node {
    Value::Object(map) => {
      if map.get("type").and_then(Value::as_str) == Some("NumericLiteral")
        && map.get("value").is_some_and(Value::is_null)
      {
        let value = map
          .get("raw")
          .and_then(Value::as_str)
          .and_then(|raw| raw.replace('_', "").parse::<f64>().ok())
          .unwrap_or(f64::INFINITY);
        // serde_json cannot hold it either: deserialize a sentinel and fix it
        // up afterwards (`RestoreNonFinite`).
        let sentinel = if value.is_nan() {
          NAN_SENTINEL
        } else if value > 0.0 {
          INF_SENTINEL
        } else {
          NEG_INF_SENTINEL
        };
        map.insert("value".into(), serde_json::json!(sentinel));
      }
      for value in map.values_mut() {
        restore_non_finite(value);
      }
    },
    Value::Array(items) => items.iter_mut().for_each(restore_non_finite),
    _ => {},
  }
}

const INF_SENTINEL: f64 = 1.234_567_890_123e-300;
const NEG_INF_SENTINEL: f64 = -1.234_567_890_123e-300;
const NAN_SENTINEL: f64 = 2.345_678_901_234e-300;

struct RestoreNonFinite;

impl VisitMut for RestoreNonFinite {
  fn visit_mut_number(&mut self, n: &mut Number) {
    if n.value == INF_SENTINEL {
      n.value = f64::INFINITY;
    } else if n.value == NEG_INF_SENTINEL {
      n.value = f64::NEG_INFINITY;
    } else if n.value == NAN_SENTINEL {
      n.value = f64::NAN;
    }
  }
}

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let show: usize = args
    .iter()
    .position(|a| a == "--show")
    .and_then(|i| args.get(i + 1))
    .and_then(|v| v.parse().ok())
    .unwrap_or(10);
  let mode = if args.iter().any(|a| a == "--layout") {
    Mode::Layout
  } else {
    Mode::Oxc
  };
  let time = args.iter().any(|a| a == "--time");
  let files: Vec<&String> = args
    .iter()
    .enumerate()
    .filter(|(i, a)| !a.starts_with("--") && (*i == 0 || args[i - 1] != "--show"))
    .map(|(_, a)| a)
    .collect();

  let mut nodes = Vec::new();
  let mut unreadable = 0;
  for file in files {
    let text = std::fs::read_to_string(file).expect("read corpus");
    for line in text.lines().filter(|l| !l.is_empty()) {
      let mut record: Value = serde_json::from_str(line).expect("json line");
      let kind = record["kind"].as_str().unwrap_or("").to_owned();
      let code = record["code"].as_str().unwrap_or("").to_owned();
      let mut node = record["node"].take();
      restore_non_finite(&mut node);
      match Parsed::parse(&kind, node) {
        Ok(mut node) => {
          node.restore();
          nodes.push((kind, node, code))
        },
        Err(error) => {
          if unreadable < show {
            println!("--- UNREADABLE ({kind}): {error}\n  swc: {code:?}");
          }
          unreadable += 1;
        },
      }
    }
  }

  let (mut same, mut differ, mut failed, mut shown) = (0, 0, 0, 0);
  let (mut with_oxc, prints_before) = (0, oxc_prints());
  for (kind, node, code) in &nodes {
    let before = oxc_prints();
    let printed = print_any_with(node.any(), mode);
    with_oxc += usize::from(oxc_prints() > before);
    match printed {
      Ok(text) if &text == code => same += 1,
      Ok(text) => {
        differ += 1;
        if shown < show {
          shown += 1;
          println!("--- DIFF ({kind})\n  swc: {code:?}\n  oxc: {text:?}");
        }
      },
      Err(error) => {
        failed += 1;
        if shown < show {
          shown += 1;
          println!("--- FAIL ({kind}): {error}\n  swc: {code:?}");
        }
      },
    }
  }
  println!(
    "nodes {} identical {same} different {differ} failed {failed} unreadable {unreadable}",
    nodes.len()
  );
  println!(
    "oxc_codegen printed part of {with_oxc} nodes ({} subtrees)",
    oxc_prints() - prints_before
  );

  if time {
    // Warm up, then time several passes over the whole corpus.
    let passes = 20;
    let mut sink = 0usize;
    for (_, node, _) in &nodes {
      sink += node.swc().len() + print_any_with(node.any(), mode).map_or(0, |s| s.len());
    }
    let start = Instant::now();
    for _ in 0..passes {
      for (_, node, _) in &nodes {
        sink += node.swc().len();
      }
    }
    let swc = start.elapsed();
    let start = Instant::now();
    for _ in 0..passes {
      for (_, node, _) in &nodes {
        sink += print_any_with(node.any(), mode).map_or(0, |s| s.len());
      }
    }
    let ours = start.elapsed();
    let per = |d: std::time::Duration| d.as_nanos() as f64 / (passes * nodes.len()) as f64;
    println!(
      "per node: swc {:.0} ns, oxc printer ({mode:?}) {:.0} ns (sink {sink})",
      per(swc),
      per(ours)
    );
  }
  // A gate: a different, failed or unreadable node fails.
  if differ + failed + unreadable > 0 {
    std::process::exit(1);
  }
}
