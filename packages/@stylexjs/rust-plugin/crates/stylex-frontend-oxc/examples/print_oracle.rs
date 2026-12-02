//! A wider check than the captured corpus: parses source files with SWC and
//! prints every expression, statement, module item, declaration, pattern
//! and JSX attribute in them with SWC's codegen and with this printer.
//! Each node is checked as parsed (authored: `raw` text, real spans) and
//! with spans and `raw` removed (generated: SWC's own spellings).
//!
//! cargo run --release -p stylex_frontend_oxc --example print_oracle -- <list-file> [--show N] [--layout]
//!
//! The list file has one path per line (`.js`, `.jsx`, `.mjs`, `.ts`,
//! `.tsx`); a `.jsonl` line `{"source": ...}` file (from
//! `extract_babel_sources`) is read as one source per line.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};

use stylex_frontend_oxc::print::{Mode, print_any_with};
use swc_core::common::{DUMMY_SP, FileName, SourceMap, Span, sync::Lrc};
use swc_core::ecma::ast::*;
use swc_core::ecma::codegen::{Config, Emitter, Node, text_writer::JsWriter};
use swc_core::ecma::visit::{Visit, VisitMut, VisitMutWith, VisitWith};
use swc_ecma_parser::{EsSyntax, FlowSyntax, Lexer, Parser, StringInput, Syntax, TsSyntax};

fn swc_print<N: Node>(node: &N) -> Option<String> {
  catch_unwind(AssertUnwindSafe(|| {
    let cm = Lrc::new(SourceMap::default());
    let mut out = Vec::new();
    {
      let mut emitter = Emitter {
        cfg: Config::default(),
        cm: cm.clone(),
        comments: None,
        wr: JsWriter::new(cm, "\n", &mut out, None),
      };
      node.emit_with(&mut emitter).ok()?;
    }
    String::from_utf8(out).ok()
  }))
  .ok()
  .flatten()
}

#[derive(Default)]
struct Stats {
  checked: usize,
  same: usize,
  differ: usize,
  failed: usize,
  shown: usize,
  show: usize,
  diffs: Vec<(String, String, String)>,
}

impl Stats {
  fn check<N: Node + Any>(&mut self, kind: &str, node: &N, mode: Mode) {
    let Some(expected) = swc_print(node) else {
      return;
    };
    self.checked += 1;
    let ours = catch_unwind(AssertUnwindSafe(|| print_any_with(node as &dyn Any, mode)));
    match ours {
      Ok(Ok(text)) if text == expected => self.same += 1,
      Ok(Ok(text)) => {
        self.differ += 1;
        self.diffs.push((kind.to_owned(), expected, text));
      },
      Ok(Err(error)) => {
        self.failed += 1;
        self
          .diffs
          .push((kind.to_owned(), expected, format!("<error: {error}>")));
      },
      Err(_) => {
        self.failed += 1;
        self
          .diffs
          .push((kind.to_owned(), expected, "<panic>".to_owned()));
      },
    }
  }
}

struct Collect<'s> {
  stats: &'s mut Stats,
  mode: Mode,
}

impl Visit for Collect<'_> {
  fn visit_expr(&mut self, n: &Expr) {
    self.stats.check("Expr", n, self.mode);
    n.visit_children_with(self);
  }
  fn visit_stmt(&mut self, n: &Stmt) {
    self.stats.check("Stmt", n, self.mode);
    n.visit_children_with(self);
  }
  fn visit_module_item(&mut self, n: &ModuleItem) {
    self.stats.check("ModuleItem", n, self.mode);
    n.visit_children_with(self);
  }
  fn visit_decl(&mut self, n: &Decl) {
    self.stats.check("Decl", n, self.mode);
    n.visit_children_with(self);
  }
  fn visit_pat(&mut self, n: &Pat) {
    self.stats.check("Pat", n, self.mode);
    n.visit_children_with(self);
  }
  fn visit_jsx_attr_or_spread(&mut self, n: &JSXAttrOrSpread) {
    self.stats.check("JSXAttrOrSpread", n, self.mode);
    n.visit_children_with(self);
  }
}

/// Generated nodes: dummy spans, no `raw` on strings and numbers.
struct Generate;

impl VisitMut for Generate {
  fn visit_mut_span(&mut self, span: &mut Span) {
    *span = DUMMY_SP;
  }
  fn visit_mut_str(&mut self, n: &mut Str) {
    n.raw = None;
    n.span = DUMMY_SP;
  }
  fn visit_mut_number(&mut self, n: &mut Number) {
    n.raw = None;
    n.span = DUMMY_SP;
  }
  fn visit_mut_big_int(&mut self, n: &mut BigInt) {
    n.raw = None;
    n.span = DUMMY_SP;
  }
}

/// Parentheses removed: shapes only generated code has (SWC prints no
/// parentheses of its own, so the output need not reparse the same).
struct Unparen;

impl VisitMut for Unparen {
  fn visit_mut_expr(&mut self, e: &mut Expr) {
    while let Expr::Paren(p) = e {
      *e = *p.expr.clone();
    }
    e.visit_mut_children_with(self);
  }
}

fn parse(source: &str, name: &str) -> Option<Module> {
  let syntaxes: Vec<Syntax> = if name.ends_with(".tsx") {
    vec![Syntax::Typescript(TsSyntax {
      tsx: true,
      decorators: true,
      ..Default::default()
    })]
  } else if name.ends_with(".ts") || name.ends_with(".mts") {
    vec![Syntax::Typescript(TsSyntax {
      decorators: true,
      ..Default::default()
    })]
  } else {
    vec![
      Syntax::Es(EsSyntax {
        jsx: true,
        decorators: true,
        ..Default::default()
      }),
      Syntax::Flow(FlowSyntax {
        jsx: true,
        all: true,
        enums: true,
        ..Default::default()
      }),
      Syntax::Typescript(TsSyntax {
        tsx: true,
        ..Default::default()
      }),
    ]
  };
  for syntax in syntaxes {
    let cm: Lrc<SourceMap> = Default::default();
    let fm = cm.new_source_file(Lrc::new(FileName::Anon), source.to_owned());
    let lexer = Lexer::new(syntax, EsVersion::latest(), StringInput::from(&*fm), None);
    let mut parser = Parser::new_from(lexer);
    if let Ok(module) = catch_unwind(AssertUnwindSafe(|| parser.parse_module())).ok()?
      && parser.take_errors().is_empty()
    {
      return Some(module);
    }
  }
  None
}

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let list = args.first().expect("list file");
  let show: usize = args
    .iter()
    .position(|a| a == "--show")
    .and_then(|i| args.get(i + 1))
    .and_then(|v| v.parse().ok())
    .unwrap_or(20);
  let mode = if args.iter().any(|a| a == "--layout") {
    Mode::Layout
  } else {
    Mode::Oxc
  };
  let mut sources = Vec::new();
  for path in std::fs::read_to_string(list)
    .expect("read list")
    .lines()
    .filter(|l| !l.is_empty())
  {
    let Ok(text) = std::fs::read_to_string(path) else {
      continue;
    };
    if path.ends_with(".jsonl") {
      for line in text.lines() {
        let record: serde_json::Value = serde_json::from_str(line).expect("json");
        if let Some(source) = record["source"].as_str() {
          sources.push((source.to_owned(), "input.js".to_owned()));
        }
      }
    } else {
      sources.push((text, path.to_owned()));
    }
  }
  let (mut parsed, mut unparsed) = (0, 0);
  let mut authored = Stats {
    show,
    ..Default::default()
  };
  let mut generated = Stats {
    show,
    ..Default::default()
  };
  let mut unparenthesized = Stats {
    show,
    ..Default::default()
  };
  for (source, name) in &sources {
    let Some(mut module) = parse(source, name) else {
      unparsed += 1;
      continue;
    };
    parsed += 1;
    module.visit_with(&mut Collect {
      stats: &mut authored,
      mode,
    });
    module.visit_mut_with(&mut Generate);
    module.visit_with(&mut Collect {
      stats: &mut generated,
      mode,
    });
    module.visit_mut_with(&mut Unparen);
    module.visit_with(&mut Collect {
      stats: &mut unparenthesized,
      mode,
    });
  }
  println!(
    "sources {} parsed {parsed} unparsed {unparsed}",
    sources.len()
  );
  for (label, stats) in [
    ("authored", &mut authored),
    ("generated", &mut generated),
    ("unparenthesized", &mut unparenthesized),
  ] {
    println!(
      "{label}: nodes {} identical {} different {} failed {}",
      stats.checked, stats.same, stats.differ, stats.failed
    );
    stats.diffs.sort_by_key(|(_, expected, _)| expected.len());
    stats.diffs.dedup_by(|a, b| a.1 == b.1);
    for (kind, expected, ours) in stats.diffs.iter().take(stats.show) {
      stats.shown += 1;
      println!("--- {label} {kind}\n  swc: {expected:?}\n  oxc: {ours:?}");
    }
  }
  // A gate: a different or failed node, or an unparsed source, fails.
  if unparsed > 0
    || [&authored, &generated, &unparenthesized]
      .iter()
      .any(|s| s.differ + s.failed > 0)
  {
    std::process::exit(1);
  }
}
