//! Golden check of `stylex_frontend_oxc::bind::Bindings`.
//!
//! The binder replays SWC's resolver. Its partitions were checked against
//! SWC's resolver by a differential test while the compiler still linked SWC;
//! the partitions it gave then are the goldens here (`tests/goldens/binder`,
//! one file per case, keyed by a hash of the file name and source). Set
//! `STYLEX_UPDATE_GOLDENS=1` to write missing or changed goldens.
//!
//! A partition lists every identifier the binder records (by offset) and every
//! node that carries a scope context, each with its context renumbered by
//! first appearance; empty, unresolved and top-level contexts keep their
//! names.

#![allow(dead_code)]

use std::collections::HashMap;
use std::fmt::Write as _;

use oxc_allocator::Allocator;
use oxc_ast::ast as oxc;
use oxc_ast_visit::{Visit, walk};
use stylex_frontend_oxc::bind::{Bindings, Ctxt};
use stylex_frontend_oxc::{Dialect, SourceType, parse_program};

/// Counts of empty, unresolved, top-level and other contexts in one partition.
pub struct Checked {
  pub items: usize,
  pub roles: [usize; 4],
  /// Whether the binder ran its TypeScript namespace pass.
  pub namespace_lookup: bool,
}

fn dialect(path: &str) -> Dialect {
  if path.ends_with(".tsx") {
    Dialect::Tsx
  } else if path.ends_with(".ts") {
    Dialect::TypeScript
  } else {
    Dialect::Flow
  }
}

struct Labels {
  names: HashMap<u32, usize>,
  roles: [usize; 4],
}

impl Labels {
  fn label(&mut self, ctxt: Ctxt) -> String {
    let role = match ctxt {
      Ctxt::EMPTY => 0,
      Ctxt::UNRESOLVED => 1,
      Ctxt::TOP_LEVEL => 2,
      _ => 3,
    };
    self.roles[role] += 1;
    match role {
      0 => "empty".into(),
      1 => "unresolved".into(),
      2 => "top".into(),
      _ => {
        let next = self.names.len();
        format!("s{}", self.names.entry(ctxt.as_u32()).or_insert(next))
      },
    }
  }
}

struct Scopes<'b> {
  bindings: &'b Bindings,
  out: Vec<(u32, &'static str, Ctxt)>,
}

impl<'a> Visit<'a> for Scopes<'_> {
  fn visit_block_statement(&mut self, it: &oxc::BlockStatement<'a>) {
    self
      .out
      .push((it.span.start, "block", self.bindings.block(it)));
    walk::walk_block_statement(self, it);
  }

  fn visit_function(&mut self, it: &oxc::Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
    self
      .out
      .push((it.span.start, "function", self.bindings.function(it)));
    walk::walk_function(self, it, flags);
  }

  fn visit_arrow_function_expression(&mut self, it: &oxc::ArrowFunctionExpression<'a>) {
    self
      .out
      .push((it.span.start, "arrow", self.bindings.arrow(it)));
    walk::walk_arrow_function_expression(self, it);
  }

  fn visit_switch_statement(&mut self, it: &oxc::SwitchStatement<'a>) {
    self
      .out
      .push((it.span.start, "switch", self.bindings.switch_body(it)));
    walk::walk_switch_statement(self, it);
  }

  fn visit_static_block(&mut self, it: &oxc::StaticBlock<'a>) {
    self
      .out
      .push((it.span.start, "static", self.bindings.static_block(it)));
    walk::walk_static_block(self, it);
  }
}

/// The binder's partition of `src`, as text.
pub fn partition(path: &str, src: &str) -> (String, Checked) {
  let allocator = Allocator::default();
  let parsed = parse_program(&allocator, src, dialect(path), SourceType::Module)
    .unwrap_or_else(|error| panic!("{path}: does not parse: {error}\n{src}"));
  let typescript = path.ends_with(".ts") || path.ends_with(".tsx");
  let bindings = Bindings::new(&parsed.program, typescript);
  let mut items: Vec<(u32, &'static str, Ctxt)> = bindings
    .idents()
    .map(|(offset, ctxt)| (offset, "ident", ctxt))
    .collect();
  let mut scopes = Scopes {
    bindings: &bindings,
    out: Vec::new(),
  };
  scopes.visit_program(&parsed.program);
  items.extend(scopes.out);
  items.sort_by_key(|(offset, kind, _)| (*offset, *kind));
  let mut labels = Labels {
    names: HashMap::new(),
    roles: [0; 4],
  };
  let mut text = String::new();
  for (offset, kind, ctxt) in &items {
    let end = src[*offset as usize..]
      .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
      .map_or(src.len(), |n| *offset as usize + n);
    let word = &src[*offset as usize..end.max(*offset as usize)];
    writeln!(text, "{offset} {kind} {word} {}", labels.label(*ctxt)).unwrap();
  }
  (
    text,
    Checked {
      items: items.len(),
      roles: labels.roles,
      namespace_lookup: bindings.namespace_pass(),
    },
  )
}

fn key(path: &str, src: &str) -> String {
  // FNV-1a, stable across runs and platforms.
  let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
  for byte in path.bytes().chain([0]).chain(src.bytes()) {
    hash ^= u64::from(byte);
    hash = hash.wrapping_mul(0x0100_0000_01b3);
  }
  format!("{hash:016x}")
}

/// Checks `src`'s partition against its golden.
pub fn check(path: &str, src: &str) -> Checked {
  let (actual, checked) = partition(path, src);
  assert!(checked.items > 0, "{path}: nothing to compare");
  let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
    .join("tests/goldens/binder")
    .join(format!("{}.txt", key(path, src)));
  let header = format!("// {path}\n");
  let update = std::env::var_os("STYLEX_UPDATE_GOLDENS").is_some();
  match std::fs::read_to_string(&file) {
    Ok(expected) if expected == header.clone() + &actual => {},
    Ok(expected) if !update => panic!(
      "{path}: binder partition differs from its golden {}\n{src}\n{}",
      file.display(),
      pretty_assertions::StrComparison::new(&expected, &(header + &actual))
    ),
    Err(_) if !update => panic!(
      "{path}: no golden at {} (run with STYLEX_UPDATE_GOLDENS=1)\n{src}",
      file.display()
    ),
    _ => std::fs::write(&file, header + &actual).expect("writable golden"),
  }
  checked
}
