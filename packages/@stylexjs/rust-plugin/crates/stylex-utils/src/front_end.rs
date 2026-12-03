//! Printing the core needs from the front end.
//!
//! The core reads oxc's AST and parses with oxc itself where a diagnostic
//! needs to (a code frame reparses the module's text). Printing is different:
//! an evaluated value is serialized by printing it, and the text must match
//! what the compiler emits, which the front end's printer (SWC's layout)
//! decides. A front end installs [`FrontEndHooks`] for that. Without hooks the
//! core prints with `oxc_codegen`, which is right in content but not in layout.

use std::sync::OnceLock;

use stylex_oxc_ast::{
  allocator::Allocator,
  ast::{Expression, Program},
  codegen::{Codegen, CodegenOptions},
};

/// How a node is printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintStyle {
  /// The printer's defaults (a module synthesized to quote one expression).
  Default,
  /// Readable, as authored code is laid out (a module quoted back from its
  /// AST).
  Readable,
  /// Minified, without the last semicolon (a serialized value).
  Minified,
}

/// The front end's printer, as the core uses it.
#[derive(Clone, Copy, Debug)]
pub struct FrontEndHooks {
  /// Prints `program`; spans may belong to any source and are ignored.
  pub print_program: for<'a> fn(program: &Program<'a>, style: PrintStyle) -> Result<String, String>,
  /// Prints `expr` as the only statement of a module would print, without
  /// the statement's semicolon.
  pub print_expression:
    for<'a> fn(expr: &Expression<'a>, style: PrintStyle) -> Result<String, String>,
  /// Reads Flow input JavaScript cannot (a code frame's reparse of a `.js`
  /// file that oxc rejects), as the compiler read it: spans are offsets in
  /// `text`, and types are kept only as opaque ones. `None` when the front
  /// end cannot read it either.
  pub parse_flow:
    Option<for<'a> fn(allocator: &'a Allocator, text: &'a str) -> Option<Program<'a>>>,
}

/// Reads `text` as Flow with the installed front end (see
/// [`FrontEndHooks::parse_flow`]).
pub fn parse_flow<'a>(allocator: &'a Allocator, text: &'a str) -> Option<Program<'a>> {
  (hooks()?.parse_flow?)(allocator, text)
}

static HOOKS: OnceLock<FrontEndHooks> = OnceLock::new();

/// Installs the process's hooks. The first installation wins; returns whether
/// this one did.
pub fn install(hooks: FrontEndHooks) -> bool {
  HOOKS.set(hooks).is_ok()
}

/// The installed hooks, if any.
pub fn hooks() -> Option<&'static FrontEndHooks> {
  HOOKS.get()
}

fn codegen_options(style: PrintStyle) -> CodegenOptions {
  match style {
    PrintStyle::Minified => CodegenOptions::minify(),
    PrintStyle::Default | PrintStyle::Readable => CodegenOptions::default(),
  }
}

/// Prints `program` with the installed printer, or with `oxc_codegen`.
pub fn print_program(program: &Program<'_>, style: PrintStyle) -> Result<String, String> {
  match hooks() {
    Some(hooks) => (hooks.print_program)(program, style),
    None => Ok(
      Codegen::new()
        .with_options(codegen_options(style))
        .build(program)
        .code,
    ),
  }
}

/// Prints `expr` with the installed printer, or with `oxc_codegen`.
pub fn print_expression(expr: &Expression<'_>, style: PrintStyle) -> Result<String, String> {
  match hooks() {
    Some(hooks) => (hooks.print_expression)(expr, style),
    None => {
      let mut codegen = Codegen::new().with_options(codegen_options(style));
      codegen.print_expression(expr);
      Ok(codegen.into_source_text())
    },
  }
}
