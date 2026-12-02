//! Differential test of the oxc-node printer (`stylex_frontend_oxc::print_oxc`):
//! printing an oxc node directly must give the bytes of lowering it to the IR
//! and printing that (`print::print_*`, as the emitter does), and of SWC's
//! codegen on the lowered IR.
//!
//! cargo run --release -p stylex_frontend_oxc --example print_oxc_check -- \
//!   [--corpus <list-file>] [--captures <corpus.jsonl>...] [--show N]
//!
//! - `--corpus`: every expression, statement, object member and JSX
//!   attribute of each listed file (one path per line) that the front end
//!   accepts.
//! - `--captures`: every node captured from the emitter with
//!   `STYLEX_CAPTURE_PRINT` (`{"kind", "node", "code"}`), reparsed from SWC's
//!   `code` with oxc and printed directly; also the captured IR raised to oxc
//!   (generated shapes: no `raw` on numbers, dummy spans) when every node
//!   kind in it can be raised (`support/raise_ir.rs`).
//!
//! Exits nonzero on any difference.

#[path = "support/raise_ir.rs"]
mod raise_ir;

use std::collections::BTreeMap;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use serde_json::Value;
use stylex_frontend_oxc::print::{self as ir_print};
use stylex_frontend_oxc::print_oxc::{self, PrintOptions};
use stylex_frontend_oxc::{Dialect, SourceType, testing};
use swc_core::common::{SourceMap, comments::SingleThreadedComments, sync::Lrc};
use swc_core::ecma::ast as ir;
use swc_core::ecma::codegen::{Config, Emitter, Node, text_writer::JsWriter};

#[derive(Default)]
struct Tally {
  checked: usize,
  same: usize,
  same_swc: usize,
  lower_failed: usize,
  print_failed: BTreeMap<String, usize>,
  differ: BTreeMap<&'static str, usize>,
  shown: usize,
  show: usize,
}

impl Tally {
  fn record(
    &mut self,
    kind: &'static str,
    direct: anyhow::Result<String>,
    ir: String,
    swc: Option<String>,
  ) {
    self.checked += 1;
    match direct {
      Ok(text) => {
        let same_ir = text == ir;
        let same_swc = swc.as_ref().is_none_or(|s| *s == text);
        if same_ir {
          self.same += 1;
        }
        if same_swc {
          self.same_swc += 1;
        }
        if !same_ir || !same_swc {
          *self.differ.entry(kind).or_default() += 1;
          if self.shown < self.show {
            self.shown += 1;
            println!("--- DIFF ({kind})\n  ir:   {ir:?}\n  swc:  {swc:?}\n  oxc:  {text:?}");
          }
        }
      },
      Err(error) => {
        *self
          .print_failed
          .entry(format!("{kind}: {error}"))
          .or_default() += 1;
        if self.shown < self.show {
          self.shown += 1;
          println!("--- FAIL ({kind}): {error}\n  ir: {ir:?}");
        }
      },
    }
  }

  fn failures(&self) -> usize {
    self.differ.values().sum::<usize>() + self.print_failed.values().sum::<usize>()
  }

  fn report(&self, label: &str) {
    println!(
      "{label}: checked {} | same as IR printer {} | same as SWC codegen {} | different {:?} | print failed {} | lowering refused {}",
      self.checked,
      self.same,
      self.same_swc,
      self.differ,
      self.print_failed.values().sum::<usize>(),
      self.lower_failed,
    );
    for (error, count) in self.print_failed.iter().take(10) {
      println!("  print failed x{count}: {error}");
    }
  }
}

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

fn dialect_for(path: &str) -> Dialect {
  if path.ends_with(".tsx") {
    Dialect::Tsx
  } else if path.ends_with(".ts") || path.ends_with(".mts") || path.ends_with(".cts") {
    Dialect::TypeScript
  } else {
    Dialect::JavaScript
  }
}

struct Checker<'s, 't> {
  source: &'s str,
  /// The file's comments, for exact trivia (`PrintOptions::comments`).
  comments: Option<&'s [std::ops::Range<usize>]>,
  tokens: &'s [oxc_parser::Token],
  dialect: Dialect,
  tally: &'t mut Tally,
  swc: bool,
}

impl Checker<'_, '_> {
  fn options(&self) -> PrintOptions<'_> {
    PrintOptions {
      source: Some(self.source),
      reuse: None,
      comments: self.comments,
    }
  }
}

impl<'a> Visit<'a> for Checker<'_, '_> {
  fn visit_expression(&mut self, it: &Expression<'a>) {
    match testing::lower_expression(self.source, self.tokens, self.dialect, it) {
      Ok(lowered) => {
        let ir =
          ir_print::print_expr(&lowered).unwrap_or_else(|e| format!("<ir print failed: {e}>"));
        let swc = self.swc.then(|| swc_print(&lowered));
        let direct = print_oxc::print_expression_with(it, self.options());
        self.tally.record("expression", direct, ir, swc);
      },
      Err(_) => self.tally.lower_failed += 1,
    }
    walk::walk_expression(self, it);
  }

  fn visit_statement(&mut self, it: &Statement<'a>) {
    match testing::lower_statement(self.source, self.tokens, self.dialect, it) {
      Ok(lowered) => {
        let ir = ir_print::print_module_item(&lowered)
          .unwrap_or_else(|e| format!("<ir print failed: {e}>"));
        let swc = self.swc.then(|| swc_print(&lowered));
        let direct = print_oxc::print_statement_with(it, self.options());
        self.tally.record("statement", direct, ir, swc);
      },
      Err(_) => self.tally.lower_failed += 1,
    }
    walk::walk_statement(self, it);
  }

  fn visit_object_expression(&mut self, it: &ObjectExpression<'a>) {
    if let Ok(lowered) = testing::lower_object(self.source, self.tokens, self.dialect, it) {
      for (prop, lowered) in it.properties.iter().zip(&lowered.props) {
        let ir = ir_print::print_any(lowered).unwrap_or_else(|e| format!("<ir print failed: {e}>"));
        let direct = print_oxc::print_object_property_with(prop, self.options());
        self.tally.record("object member", direct, ir, None);
      }
    }
    walk::walk_object_expression(self, it);
  }

  fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
    if let Ok(lowered) = testing::lower_jsx_element(self.source, self.tokens, self.dialect, it) {
      for (attr, lowered) in it
        .opening_element
        .attributes
        .iter()
        .zip(&lowered.opening.attrs)
      {
        let ir = ir_print::print_any(lowered).unwrap_or_else(|e| format!("<ir print failed: {e}>"));
        let swc = self.swc.then(|| swc_print(lowered));
        let direct = print_oxc::print_jsx_attribute_item_with(attr, self.options());
        self.tally.record("JSX attribute", direct, ir, swc);
      }
    }
    walk::walk_jsx_element(self, it);
  }
}

fn front_end_accepts(source: &str, dialect: Dialect) -> bool {
  let cm: Lrc<SourceMap> = Default::default();
  let file = cm.new_source_file(swc_core::common::FileName::Anon.into(), source.to_owned());
  stylex_frontend_oxc::parse_module(
    &file,
    &SingleThreadedComments::default(),
    dialect,
    SourceType::Unambiguous,
    None,
  )
  .is_ok()
}

fn corpus(list: &str, tally: &mut Tally) -> (usize, usize) {
  let paths = std::fs::read_to_string(list).expect("read list");
  let (mut files, mut skipped) = (0, 0);
  for path in paths.lines().filter(|l| !l.is_empty()) {
    let Ok(source) = std::fs::read_to_string(path) else {
      skipped += 1;
      continue;
    };
    let dialect = dialect_for(path);
    if !front_end_accepts(&source, dialect) {
      skipped += 1;
      continue;
    }
    let allocator = Allocator::default();
    let ret = oxc_parser::Parser::new(
      &allocator,
      &source,
      testing::source_type(dialect, SourceType::Unambiguous),
    )
    .with_options(testing::parse_options())
    .with_config(oxc_parser::config::TokensParserConfig)
    .parse();
    files += 1;
    let comments: Vec<_> = ret
      .program
      .comments
      .iter()
      .map(|c| c.span.start as usize..c.span.end as usize)
      .collect();
    let mut checker = Checker {
      source: &source,
      comments: Some(&comments),
      tokens: &ret.tokens,
      dialect,
      tally,
      swc: true,
    };
    checker.visit_program(&ret.program);
  }
  (files, skipped)
}

/// Parses `code` (SWC's output for a captured node) with oxc and prints the
/// node directly. `None` when oxc does not read it as one node of the kind.
fn reparse_print(kind: &str, code: &str) -> Option<anyhow::Result<String>> {
  for dialect in [Dialect::Tsx, Dialect::TypeScript, Dialect::JavaScript] {
    let allocator = Allocator::default();
    let wrapped = match kind {
      "Expr" => format!("({code}\n)"),
      "JSXAttrOrSpread" => format!("<x {code}/>;"),
      "Pat" => format!("({code})=>0;"),
      _ => code.to_owned(),
    };
    let ret = oxc_parser::Parser::new(
      &allocator,
      &wrapped,
      testing::source_type(dialect, SourceType::Module),
    )
    .with_options(testing::parse_options())
    .parse();
    if !ret.diagnostics.is_empty() || !ret.program.directives.is_empty() {
      continue;
    }
    let options = PrintOptions {
      source: Some(&wrapped),
      reuse: None,
      comments: None,
    };
    let [stmt] = ret.program.body.as_slice() else {
      continue;
    };
    let printed = match (kind, stmt) {
      ("Expr", Statement::ExpressionStatement(s)) => match &s.expression {
        Expression::ParenthesizedExpression(p) => {
          print_oxc::print_expression_with(&p.expression, options)
        },
        _ => continue,
      },
      ("JSXAttrOrSpread", Statement::ExpressionStatement(s)) => match &s.expression {
        Expression::JSXElement(e) if e.opening_element.attributes.len() == 1 => {
          print_oxc::print_jsx_attribute_item_with(&e.opening_element.attributes[0], options)
        },
        _ => continue,
      },
      ("Pat", Statement::ExpressionStatement(s)) => match &s.expression {
        Expression::ArrowFunctionExpression(a)
          if a.params.items.len() == 1 && a.params.rest.is_none() =>
        {
          let p = &a.params.items[0];
          if p.initializer.is_some() {
            continue;
          }
          print_oxc::print_binding_pattern(&p.pattern, p.type_annotation.as_deref(), p.optional)
        },
        _ => continue,
      },
      ("Decl", stmt) if stmt.is_declaration() => {
        print_oxc::print_declaration_with(stmt.to_declaration(), options)
      },
      ("Stmt" | "ModuleItem", stmt) => print_oxc::print_statement_with(stmt, options),
      _ => continue,
    };
    return Some(printed);
  }
  None
}

fn captures(files: &[String], reparsed: &mut Tally, raised: &mut Tally) -> (usize, usize, usize) {
  let (mut records, mut unreadable, mut not_raised) = (0, 0, 0);
  for file in files {
    let text = std::fs::read_to_string(file).expect("read captures");
    for line in text.lines().filter(|l| !l.is_empty()) {
      let mut record: Value = serde_json::from_str(line).expect("json line");
      records += 1;
      let kind = record["kind"].as_str().unwrap_or("").to_owned();
      let code = record["code"].as_str().unwrap_or("").to_owned();
      match reparse_print(&kind, &code) {
        Some(printed) => reparsed.record("captured (reparsed)", printed, code.clone(), None),
        None => unreadable += 1,
      }
      let node = record["node"].take();
      match raise_ir::raise_and_print(&kind, node) {
        Some(printed) => raised.record("captured (raised)", printed, code, None),
        None => not_raised += 1,
      }
    }
  }
  (records, unreadable, not_raised)
}

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let show: usize = args
    .iter()
    .position(|a| a == "--show")
    .and_then(|i| args.get(i + 1))
    .and_then(|v| v.parse().ok())
    .unwrap_or(10);
  let mut failures = 0;
  if let Some(i) = args.iter().position(|a| a == "--corpus") {
    let mut tally = Tally {
      show,
      ..Tally::default()
    };
    let (files, skipped) = corpus(&args[i + 1], &mut tally);
    println!("corpus: files {files} (skipped, not accepted or unreadable: {skipped})");
    tally.report("corpus nodes");
    failures += tally.failures();
  }
  if let Some(i) = args.iter().position(|a| a == "--captures") {
    let files: Vec<String> = args[i + 1..]
      .iter()
      .take_while(|a| !a.starts_with("--"))
      .cloned()
      .collect();
    let mut reparsed = Tally {
      show,
      ..Tally::default()
    };
    let mut raised = Tally {
      show,
      ..Tally::default()
    };
    let (records, unreadable, not_raised) = captures(&files, &mut reparsed, &mut raised);
    println!(
      "captures: records {records} (not reparsed as one node: {unreadable}; not raised: {not_raised})"
    );
    reparsed.report("captured nodes, reparsed by oxc");
    raised.report("captured nodes, IR raised to oxc");
    failures += reparsed.failures() + raised.failures();
  }
  let _ = ir::EsVersion::default();
  if failures > 0 {
    std::process::exit(1);
  }
}

#[allow(dead_code)]
fn span_of(e: &Expression<'_>) -> oxc_span::Span {
  e.span()
}
