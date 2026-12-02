//! oxc front end for the StyleX compiler.
//!
//! Parses with `oxc_parser` and lowers the oxc AST to the compiler core's IR
//! (`swc_ecma_ast` used as plain data). The contract, shared with the SWC front
//! end, is in `docs/oxc-front-end.md`:
//!
//! - spans are byte positions in `file` (`file.start_pos + offset`), the same
//!   coordinates the SWC parser produces;
//! - `raw` text is filled in where the SWC parser fills it in;
//! - comments land in `SingleThreadedComments` as leading or trailing at the
//!   positions the SWC lexer uses;
//! - identifiers carry the contexts SWC's `resolver` would give them when the
//!   caller passes marks to `parse_module` (`bind`), else
//!   `SyntaxContext::empty()`.

use oxc_allocator::Allocator;
use swc_core::common::{SourceFile, comments::SingleThreadedComments};
use swc_core::ecma::ast as ir;

pub mod bind;
mod comments;
mod lower;
pub mod print;

/// The grammar a file is parsed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
  /// JavaScript with JSX.
  JavaScript,
  /// Flow is not parsed by oxc. Input must be stripped to JavaScript first;
  /// the front end parses it as JavaScript with JSX and reports Flow syntax as
  /// a parse error.
  Flow,
  TypeScript,
  Tsx,
}

/// How a file's top level is parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceType {
  Module,
  Script,
  /// Module if the file has `import`/`export`, else script.
  Unambiguous,
}

/// A parse failure: the first diagnostic and its byte range in the source.
#[derive(Clone, Debug)]
pub struct ParseError {
  pub message: String,
  pub start: usize,
  pub end: usize,
}

impl std::fmt::Display for ParseError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for ParseError {}

pub(crate) fn oxc_source_type(dialect: Dialect, source_type: SourceType) -> oxc_span::SourceType {
  let base = match dialect {
    Dialect::JavaScript | Dialect::Flow => oxc_span::SourceType::jsx(),
    Dialect::TypeScript => oxc_span::SourceType::ts(),
    Dialect::Tsx => oxc_span::SourceType::tsx(),
  };
  match source_type {
    SourceType::Module => base.with_module(true),
    SourceType::Script => base.with_script(true),
    SourceType::Unambiguous => base.with_unambiguous(true),
  }
}

fn parse_options() -> oxc_parser::ParseOptions {
  oxc_parser::ParseOptions {
    // The SWC AST keeps `Paren` nodes; so does the IR.
    preserve_parens: true,
    ..oxc_parser::ParseOptions::default()
  }
}

/// Parses `file` as a module or script and lowers it to the IR. Returns the
/// resolved source type (`Unambiguous` becomes `Module` or `Script`) and
/// whether identifiers carry binding contexts.
///
/// With `bind` (`unresolved_mark`, `top_level_mark`, created in the caller's
/// `GLOBALS`, which must be set) identifiers get the contexts SWC's
/// `resolver` would give them (see `bind`), unless the file needs SWC's
/// TypeScript namespace pass: then, as without `bind`, contexts are empty and
/// the third value is `false`, and the caller binds the IR itself.
pub fn parse_module(
  file: &SourceFile,
  comments: &SingleThreadedComments,
  dialect: Dialect,
  source_type: SourceType,
  bind: Option<(swc_core::common::Mark, swc_core::common::Mark)>,
) -> Result<(ir::Module, SourceType, bool), ParseError> {
  let allocator = Allocator::default();
  let source: &str = &file.src;
  let ret = oxc_parser::Parser::new(&allocator, source, oxc_source_type(dialect, source_type))
    .with_options(parse_options())
    .parse();
  if let Some(error) = ret.diagnostics.first() {
    return Err(lower::parse_error(error, source.len()));
  }
  let resolved = if ret.program.source_type.is_module() {
    SourceType::Module
  } else {
    SourceType::Script
  };
  let typescript = matches!(dialect, Dialect::TypeScript | Dialect::Tsx);
  let binder = bind
    .map(|(unresolved, top_level)| {
      bind::Binder::new(&ret.program, unresolved, top_level, typescript)
    })
    .filter(|binder| !binder.needs_swc_resolver());
  let mut lowerer = match &binder {
    Some(binder) => lower::Lowerer::with_binder(file, dialect, binder),
    None => lower::Lowerer::new(file, dialect),
  };
  let module = lowerer.lower_program(&ret.program)?;
  comments::attach(file, &ret.program, comments);
  Ok((module, resolved, binder.is_some()))
}

/// Parses `file` as one expression (the whole input) and lowers it.
pub fn parse_expr(
  file: &SourceFile,
  comments: &SingleThreadedComments,
  dialect: Dialect,
) -> Result<Box<ir::Expr>, ParseError> {
  let allocator = Allocator::default();
  let source: &str = &file.src;
  let expr = oxc_parser::Parser::new(
    &allocator,
    source,
    oxc_source_type(dialect, SourceType::Module),
  )
  .with_options(parse_options())
  .parse_expression()
  .map_err(|errors| lower::parse_error(&errors[0], source.len()))?;
  let mut lowerer = lower::Lowerer::new(file, dialect);
  let lowered = lowerer.lower_expr(&expr)?;
  comments::attach_source(file, source, comments);
  Ok(Box::new(lowered))
}
