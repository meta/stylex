//! Printing IR nodes the core generated (stage A2), byte-identical to what
//! `emit_owned_node` gets from SWC's codegen (`Config::default()`, no
//! comments, after `GeneratedStrings`).
//!
//! Two parts:
//!
//! - `raise`: the expression operators, calls, member access and simple
//!   statements are raised to `oxc_ast` (built with `AstBuilder` in an arena)
//!   and printed with `oxc_codegen`, whose output for those kinds is SWC's.
//! - `emit`: everything `oxc_codegen` lays out differently is printed by
//!   SWC's layout rules: literals (SWC prints `raw` text; oxc reprints the
//!   value), objects (SWC breaks every non-empty object over lines; oxc
//!   keeps one property inline), arrays (one element per line in SWC),
//!   arrows (`(a)=>b` and an indented expression body), parentheses (kept
//!   from the IR in SWC; oxc recomputes them), templates, functions,
//!   classes, JSX, TypeScript, and statements with bodies (`while(x)`,
//!   `switch(x){`, `finally{`).
//!
//! Each part hands the other finished text for the subtrees it does not
//! print (see `raise`), so a node prints in one pass.

mod emit;
mod raise;
pub(crate) mod writer;

use std::any::Any;

use anyhow::{Result, bail};
use swc_core::ecma::ast as ir;

use emit::Emitter;

/// Which printer handles the operator subset. `Oxc` is the front end's
/// printer; `Layout` prints everything with the SWC-layout rules (used to
/// tell the two parts apart when checking).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
  Oxc,
  Layout,
}

/// How many subtrees this thread printed with `oxc_codegen` so far.
pub fn oxc_prints() -> usize {
  raise::oxc_prints()
}

fn run(mode: Mode, print: impl FnOnce(&mut Emitter) -> emit::R) -> Result<String> {
  let mut emitter = Emitter::new(mode == Mode::Oxc);
  print(&mut emitter)?;
  Ok(emitter.w.out)
}

pub fn print_expr(node: &ir::Expr) -> Result<String> {
  print_expr_with(node, Mode::Oxc)
}

pub fn print_stmt(node: &ir::Stmt) -> Result<String> {
  print_stmt_with(node, Mode::Oxc)
}

pub fn print_module_item(node: &ir::ModuleItem) -> Result<String> {
  print_module_item_with(node, Mode::Oxc)
}

pub fn print_expr_with(node: &ir::Expr, mode: Mode) -> Result<String> {
  run(mode, |e| e.expr(node))
}

pub fn print_stmt_with(node: &ir::Stmt, mode: Mode) -> Result<String> {
  run(mode, |e| e.stmt(node))
}

pub fn print_module_item_with(node: &ir::ModuleItem, mode: Mode) -> Result<String> {
  run(mode, |e| e.module_item(node))
}

/// The other node kinds the emitter prints: `Decl` and `JSXAttrOrSpread`.
pub fn print_any(node: &dyn Any) -> Result<String> {
  print_any_with(node, Mode::Oxc)
}

pub fn print_any_with(node: &dyn Any, mode: Mode) -> Result<String> {
  if let Some(n) = node.downcast_ref::<ir::Expr>() {
    print_expr_with(n, mode)
  } else if let Some(n) = node.downcast_ref::<ir::Stmt>() {
    print_stmt_with(n, mode)
  } else if let Some(n) = node.downcast_ref::<ir::ModuleItem>() {
    print_module_item_with(n, mode)
  } else if let Some(n) = node.downcast_ref::<ir::Decl>() {
    run(mode, |e| e.decl(n))
  } else if let Some(n) = node.downcast_ref::<ir::JSXAttrOrSpread>() {
    run(mode, |e| e.jsx_attr_or_spread(n))
  } else if let Some(n) = node.downcast_ref::<ir::Pat>() {
    run(mode, |e| e.pat(n))
  } else if let Some(n) = node.downcast_ref::<ir::PropOrSpread>() {
    run(mode, |e| match n {
      ir::PropOrSpread::Spread(s) => {
        e.p("...");
        e.expr(&s.expr)
      },
      ir::PropOrSpread::Prop(p) => e.prop(p),
    })
  } else {
    bail!("the printer does not print this node kind")
  }
}
