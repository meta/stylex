//! Parsing and printing the core needs from the front end.
//!
//! The core consumes the IR (`swc_ecma_ast`) and never needs a parser or a
//! printer for its own work. Two diagnostics do: a code frame reparses the
//! module's text to find an expression's position, and an evaluated value is
//! serialized by printing it. A front end installs [`FrontEndHooks`] for
//! those. Crates built with SWC (their `swc` feature) fall back to SWC's
//! parser and codegen when nothing is installed; an oxc-only build installs
//! the oxc front end's hooks before it transforms.

use std::sync::OnceLock;

use swc_core::{
  common::{SourceFile, sync::Lrc},
  ecma::ast::Module,
};

/// How a module is printed.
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

/// The front end's parser and printer, as the core uses them.
#[derive(Clone, Copy, Debug)]
pub struct FrontEndHooks {
  /// Parses `file`, already registered in the code frames' source map, as a
  /// module with the TypeScript grammar `filename` implies (JSX unless the
  /// extension is TypeScript-only). Spans are positions in `file`;
  /// identifiers carry no contexts.
  pub parse_module: fn(file: &Lrc<SourceFile>, filename: &str) -> Result<Module, String>,
  /// Prints `module`; spans may belong to any source map and are ignored.
  pub print_module: fn(module: &Module, style: PrintStyle) -> Result<String, String>,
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
