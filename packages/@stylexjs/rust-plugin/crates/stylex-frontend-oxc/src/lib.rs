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
pub mod comment_map;
mod comments;
pub mod ctxt;
mod early_errors;
pub mod emit;
pub mod frame;
mod limits;
pub mod line_index;
mod lower;
pub mod print;
pub mod print_oxc;
#[doc(hidden)]
pub mod raise_ir;
#[doc(hidden)]
pub mod shadow;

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

impl ParseError {
  fn resource_limit(start: usize, end: usize) -> Self {
    ParseError {
      message: limits::MESSAGE.into(),
      start,
      end,
    }
  }

  /// Whether the input nests too deeply for the oxc front end to parse it
  /// within its stack bounds (see `limits`). A caller with another parser can
  /// hand such input to it.
  pub fn is_resource_limit(&self) -> bool {
    self.message == limits::MESSAGE
  }
}

/// oxc parser checks the SWC parser does not make. They do not change the
/// tree, so the parse goes on as SWC's would.
fn swc_accepts(error: &oxc_diagnostics::OxcDiagnostic) -> bool {
  matches!(
    &*error.message,
    "Initializers are not allowed in ambient contexts."
      | "Declarations with initializers cannot also have definite assignment assertions."
      | "A required parameter cannot follow an optional parameter."
      | "An export assignment cannot be used in a namespace."
      | "Import declarations in a namespace cannot reference a module."
      | "Export declarations are not permitted in a namespace."
      | "A default export can only be used in an ECMAScript-style module."
      | "Only ambient modules can use quoted names."
      | "An 'accessor' property cannot be declared optional."
      | "Type parameter list cannot be empty."
      | "An instantiation expression cannot be followed by a property access."
      | "A 'set' accessor cannot have a return type annotation."
      | "'readonly' type modifier is only permitted on array and tuple literal types."
      | "'constructor' cannot be used as a parameter property name."
      | "Generators are not allowed in an ambient context."
      | "An overload signature cannot be declared as a generator."
      | "'extends' list cannot be empty."
      | "A 'set' accessor cannot have an initializer."
      | "A 'set' accessor cannot have an optional parameter."
      | "A decorator can only decorate a method implementation, not an overload."
  )
}

fn has_jsx(dialect: Dialect) -> bool {
  !matches!(dialect, Dialect::TypeScript)
}

pub fn oxc_source_type(dialect: Dialect, source_type: SourceType) -> oxc_span::SourceType {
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

/// `ident_hashes`: whether identifiers get precomputed hashes. Only the
/// binder uses them (its scope maps hash identifiers by them); the lowering
/// reads names as text, so a parse without binding skips the hashing.
fn parse_options(ident_hashes: bool) -> oxc_parser::ParseOptions {
  oxc_parser::ParseOptions {
    // The SWC AST keeps `Paren` nodes; so does the IR.
    preserve_parens: true,
    enable_ident_hashes: ident_hashes,
    ..oxc_parser::ParseOptions::default()
  }
}

/// Parses `file` as a module or script and lowers it to the IR. Returns the
/// resolved source type (`Unambiguous` becomes `Module` or `Script`) and
/// whether identifiers carry binding contexts.
///
/// With `bind` (`unresolved_mark`, `top_level_mark`, created in the caller's
/// `GLOBALS`, which must be set) identifiers get the contexts SWC's
/// `resolver` would give them (see `bind`), and the third value is `true`.
/// Without `bind`, contexts are empty and it is `false`.
pub fn parse_module(
  file: &SourceFile,
  comments: &SingleThreadedComments,
  dialect: Dialect,
  source_type: SourceType,
  bind: Option<(swc_core::common::Mark, swc_core::common::Mark)>,
) -> Result<(ir::Module, SourceType, bool), ParseError> {
  parse_module_timed(file, comments, dialect, source_type, bind, None)
}

/// Time spent in each phase of `parse_module`, for benchmarks.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Phases {
  pub parse: std::time::Duration,
  pub bind: std::time::Duration,
  pub lower: std::time::Duration,
  pub comments: std::time::Duration,
}

/// `parse_module`, adding the time of each phase to `phases`.
#[doc(hidden)]
pub fn parse_module_timed(
  file: &SourceFile,
  comments: &SingleThreadedComments,
  dialect: Dialect,
  source_type: SourceType,
  bind: Option<(swc_core::common::Mark, swc_core::common::Mark)>,
  phases: Option<&mut Phases>,
) -> Result<(ir::Module, SourceType, bool), ParseError> {
  parse(file, comments, dialect, source_type, bind, true, phases)
}

/// `parse_module` without binding for code the compiler printed from IR that
/// passed its checks, as when it reparses its output: that code nests no
/// deeper than the checked input and has no early errors, so the stack bounds
/// and the early-error walk are skipped.
pub fn parse_printed_module(
  file: &SourceFile,
  comments: &SingleThreadedComments,
  dialect: Dialect,
  source_type: SourceType,
) -> Result<(ir::Module, SourceType), ParseError> {
  parse(file, comments, dialect, source_type, None, false, None)
    .map(|(module, source_type, _)| (module, source_type))
}

fn parse(
  file: &SourceFile,
  comments: &SingleThreadedComments,
  dialect: Dialect,
  source_type: SourceType,
  bind: Option<(swc_core::common::Mark, swc_core::common::Mark)>,
  checks: bool,
  mut phases: Option<&mut Phases>,
) -> Result<(ir::Module, SourceType, bool), ParseError> {
  let mut clock = phases.as_ref().map(|_| std::time::Instant::now());
  let mut lap = |slot: fn(&mut Phases) -> &mut std::time::Duration,
                 phases: &mut Option<&mut Phases>| {
    if let (Some(start), Some(phases)) = (clock.as_mut(), phases.as_deref_mut()) {
      let now = std::time::Instant::now();
      *slot(phases) += now - *start;
      *start = now;
    }
  };
  let allocator = Allocator::default();
  let source: &str = &file.src;
  if checks {
    limits::scan(source, has_jsx(dialect)).map_err(|at| ParseError::resource_limit(at, at))?;
  }
  let ret = oxc_parser::Parser::new(&allocator, source, oxc_source_type(dialect, source_type))
    .with_options(parse_options(bind.is_some()))
    .with_config(oxc_parser::config::TokensParserConfig)
    .parse();
  if let Some(error) = ret.diagnostics.iter().find(|error| !swc_accepts(error)) {
    return Err(lower::parse_error(error, source.len()));
  }
  if dialect == Dialect::Flow {
    if let Some(span) = flow_type_argument_tokens(&ret.tokens) {
      return Err(ParseError {
        message: "Flow type arguments read as comparisons in JavaScript".into(),
        start: span.start as usize,
        end: span.end as usize,
      });
    }
  }
  if checks {
    use oxc_ast_visit::Visit;
    let mut early =
      early_errors::EarlyErrors::new(source, dialect, ret.program.source_type.is_module());
    early.visit_program(&ret.program);
    if let Some(span) = early.depth.exceeded {
      return Err(ParseError::resource_limit(
        span.start as usize,
        span.end as usize,
      ));
    }
    if let Some((message, span)) = early.error {
      return Err(ParseError {
        message,
        start: span.start as usize,
        end: span.end as usize,
      });
    }
  }
  lap(|p| &mut p.parse, &mut phases);
  let resolved = if ret.program.source_type.is_module() {
    SourceType::Module
  } else {
    SourceType::Script
  };
  let typescript = matches!(dialect, Dialect::TypeScript | Dialect::Tsx);
  let mut binder = bind.map(|(unresolved, top_level)| {
    bind::Binder::new(&ret.program, unresolved, top_level, typescript)
  });
  lap(|p| &mut p.bind, &mut phases);
  let mut lowerer = match &binder {
    Some(binder) => {
      lower::Lowerer::with_binder(source, file.start_pos.0, dialect, &ret.tokens, binder)
    },
    None => lower::Lowerer::new(source, file.start_pos.0, dialect, &ret.tokens),
  };
  // Flow call type arguments (`f<T>(x)`) are valid JavaScript with another
  // meaning (`(f < T) > (x)`), so oxc accepts them silently. The lowering
  // refuses that shape for Flow input, so the file goes to the SWC Flow
  // parser, which reads it as Babel's Flow parser does.
  lowerer.flow_guard = dialect == Dialect::Flow;
  let mut module = lowerer.lower_program(&ret.program)?;
  let jsx_string_ends = lowerer.jsx_string_ends.take();
  lap(|p| &mut p.lower, &mut phases);
  if let Some(binder) = &mut binder {
    binder.complete_namespaces(&mut module, file.start_pos.0);
    lap(|p| &mut p.bind, &mut phases);
  }
  comments::attach(
    &comments::Input {
      source,
      base: file.start_pos.0,
      comments: &ret.program.comments,
      tokens: &ret.tokens,
      jsx_string_ends: &jsx_string_ends,
      shebang_end: ret.program.hashbang.as_ref().map(|h| h.span.end),
      start: 0,
    },
    comments,
  );
  lap(|p| &mut p.comments, &mut phases);
  Ok((module, resolved, binder.is_some()))
}

/// Lowers `program` (parsed with tokens, from text at `base`) with `binder`
/// and completes the binder's namespace lookup, as `parse_module` does. Not
/// part of the API (the binder tests, `tests/support/binder_diff.rs`).
#[doc(hidden)]
pub fn lower_bound(
  program: &oxc_ast::ast::Program<'_>,
  tokens: &[oxc_parser::Token],
  base: u32,
  dialect: Dialect,
  binder: &mut bind::Binder,
) -> Result<ir::Module, ParseError> {
  let mut module = lower::Lowerer::with_binder(program.source_text, base, dialect, tokens, binder)
    .lower_program(program)?;
  binder.complete_namespaces(&mut module, base);
  Ok(module)
}

/// Lowering of single oxc nodes, for the differential tests of the oxc
/// printer (`examples/print_oxc_check.rs`). Not part of the API.
#[doc(hidden)]
pub mod testing {
  use super::*;

  fn lowerer<'s>(
    source: &'s str,
    tokens: &'s [oxc_parser::Token],
    dialect: Dialect,
  ) -> lower::Lowerer<'s> {
    let mut lowerer = lower::Lowerer::new(source, 0, dialect, tokens);
    lowerer.flow_guard = dialect == Dialect::Flow;
    lowerer
  }

  pub fn lower_expression(
    source: &str,
    tokens: &[oxc_parser::Token],
    dialect: Dialect,
    node: &oxc_ast::ast::Expression<'_>,
  ) -> Result<ir::Expr, ParseError> {
    lowerer(source, tokens, dialect).lower_expr(node)
  }

  pub fn lower_statement(
    source: &str,
    tokens: &[oxc_parser::Token],
    dialect: Dialect,
    node: &oxc_ast::ast::Statement<'_>,
  ) -> Result<ir::ModuleItem, ParseError> {
    Ok(match lowerer(source, tokens, dialect).lower_item(node)? {
      lower::Item::Stmt(stmt) => ir::ModuleItem::Stmt(stmt),
      lower::Item::ModuleDecl(decl) => ir::ModuleItem::ModuleDecl(decl),
    })
  }

  pub fn lower_object(
    source: &str,
    tokens: &[oxc_parser::Token],
    dialect: Dialect,
    node: &oxc_ast::ast::ObjectExpression<'_>,
  ) -> Result<ir::ObjectLit, ParseError> {
    lowerer(source, tokens, dialect).lower_object(node)
  }

  pub fn lower_jsx_element(
    source: &str,
    tokens: &[oxc_parser::Token],
    dialect: Dialect,
    node: &oxc_ast::ast::JSXElement<'_>,
  ) -> Result<ir::JSXElement, ParseError> {
    lowerer(source, tokens, dialect).lower_jsx_element(node)
  }

  /// The parse options the front end uses (parentheses kept).
  pub fn parse_options() -> oxc_parser::ParseOptions {
    super::parse_options(false)
  }

  pub fn source_type(dialect: Dialect, source_type: SourceType) -> oxc_span::SourceType {
    super::oxc_source_type(dialect, source_type)
  }
}

/// Parses `file` as one expression (the whole input) and lowers it.
///
/// oxc's expression parser does not report tokens, so the text is parsed as
/// `(<text>\n)` and the parenthesized expression is unwrapped. Offsets are
/// shifted back by one.
pub fn parse_expr(
  file: &SourceFile,
  comments: &SingleThreadedComments,
  dialect: Dialect,
) -> Result<Box<ir::Expr>, ParseError> {
  let allocator = Allocator::default();
  let source: &str = &file.src;
  let wrapped = format!("({source}\n)");
  let shift = |error: ParseError| ParseError {
    start: error.start.saturating_sub(1).min(source.len()),
    end: error.end.saturating_sub(1).min(source.len()),
    ..error
  };
  limits::scan(&wrapped, has_jsx(dialect))
    .map_err(|at| shift(ParseError::resource_limit(at, at)))?;
  let ret = oxc_parser::Parser::new(
    &allocator,
    &wrapped,
    oxc_source_type(dialect, SourceType::Module),
  )
  .with_options(parse_options(false))
  .with_config(oxc_parser::config::TokensParserConfig)
  .parse();
  if let Some(error) = ret.diagnostics.first() {
    return Err(shift(lower::parse_error(error, wrapped.len())));
  }
  if dialect == Dialect::Flow {
    if let Some(span) = flow_type_argument_tokens(&ret.tokens) {
      return Err(shift(ParseError {
        message: "Flow type arguments read as comparisons in JavaScript".into(),
        start: span.start as usize,
        end: span.end as usize,
      }));
    }
  }
  {
    use oxc_ast_visit::Visit;
    // Only the depth bound counts here: an expression gets no module or
    // statement early errors.
    let mut early = early_errors::EarlyErrors::new(&wrapped, dialect, false);
    early.visit_program(&ret.program);
    if let Some(span) = early.depth.exceeded {
      return Err(shift(ParseError::resource_limit(
        span.start as usize,
        span.end as usize,
      )));
    }
  }
  let not_one_expr = || ParseError {
    message: "Expected one expression".into(),
    start: 0,
    end: source.len(),
  };
  let [oxc_ast::ast::Statement::ExpressionStatement(stmt)] = ret.program.body.as_slice() else {
    return Err(not_one_expr());
  };
  let oxc_ast::ast::Expression::ParenthesizedExpression(paren) = &stmt.expression else {
    return Err(not_one_expr());
  };
  if !ret.program.directives.is_empty()
    || paren.span.start != 0
    || paren.span.end as usize != wrapped.len()
  {
    return Err(not_one_expr());
  }
  // Drop the wrapper's `(` and `)` tokens.
  let tokens = &ret.tokens[1..ret.tokens.len().saturating_sub(1).max(1)];
  let base = file.start_pos.0 - 1;
  let mut lowerer = lower::Lowerer::new(&wrapped, base, dialect, tokens);
  lowerer.flow_guard = dialect == Dialect::Flow;
  let lowered = lowerer.lower_expr(&paren.expression).map_err(shift)?;
  let jsx_string_ends = lowerer.jsx_string_ends.take();
  comments::attach(
    &comments::Input {
      source: &wrapped,
      base,
      comments: &ret.program.comments,
      tokens,
      jsx_string_ends: &jsx_string_ends,
      shebang_end: None,
      start: 1,
    },
    comments,
  );
  Ok(Box::new(lowered))
}

#[cfg(test)]
mod flow_ambiguity_tests {
  use super::*;
  use swc_core::common::{FileName, SourceMap, sync::Lrc};

  fn parse(source: &str, dialect: Dialect) -> bool {
    let cm: Lrc<SourceMap> = Default::default();
    let file = cm.new_source_file(FileName::Anon.into(), source.to_owned());
    parse_module(
      &file,
      &SingleThreadedComments::default(),
      dialect,
      SourceType::Module,
      None,
    )
    .is_ok()
  }

  #[test]
  fn flow_call_type_arguments_go_to_the_flow_parser() {
    for source in [
      "t.color<string>(value);",
      "const v = stylex.create<T>({root: {color: 'red'}}).root;",
      "f<A, B>(x);",
      "f<T>(x)(y);",
      "f<T>(x) + y;",
      "f<Array<T>>(x);",
      "f<T>`x`;",
      "f<T> (x).y;",
      "f<T>\n(x).y;",
      "f<T> /* c */ (x).y;",
    ] {
      assert!(!parse(source, Dialect::Flow), "{source}");
      assert!(parse(source, Dialect::JavaScript), "{source}");
    }
    assert!(!parse("t.color<string>(value);", Dialect::Flow));
    assert!(parse("t.color<string>(value);", Dialect::JavaScript));
    assert!(parse("a < b; c > d;", Dialect::Flow));
  }
}

/// Flow call and tagged-template type arguments (`f<T>(x)`, `f<A, B>(x).y`,
/// `` f<T>`x` ``) are also valid JavaScript (`(f < T) > (x)`, a sequence of
/// comparisons, ...), so oxc accepts them with another meaning. Conservative
/// token check for Flow input: a `>`, `>>` or `>>>` followed by `(` or a
/// template (whitespace and comments allowed between), after some `<` earlier
/// in the file. A match sends the file to
/// the SWC Flow parser, which is the reference for Flow input, so a false
/// positive costs time, never correctness.
fn flow_type_argument_tokens(tokens: &[oxc_parser::Token]) -> Option<oxc_span::Span> {
  use oxc_parser::Kind;
  let mut seen_open = false;
  for pair in tokens.windows(2) {
    let (a, b) = (pair[0], pair[1]);
    match a.kind() {
      Kind::LAngle | Kind::ShiftLeft => seen_open = true,
      Kind::RAngle | Kind::ShiftRight | Kind::ShiftRight3
        if seen_open
          && matches!(
            b.kind(),
            Kind::LParen | Kind::NoSubstitutionTemplate | Kind::TemplateHead
          ) =>
      {
        return Some(oxc_span::Span::new(a.start(), b.end()));
      },
      _ => {},
    }
  }
  None
}

/// A program parsed into the caller's arena for the oxc core, with the
/// source type the parse resolved (`Unambiguous` becomes `Module` or
/// `Script`).
pub struct ParsedProgram<'a> {
  pub program: oxc_ast::ast::Program<'a>,
  pub tokens: oxc_allocator::Vec<'a, oxc_parser::Token>,
  pub source_type: SourceType,
  /// Past the bounds the compiler walks (`limits::scan`): parsed only so the
  /// caller can report the nesting budget it exceeds. No early-error walk ran.
  pub past_bounds: bool,
}

/// Parses `source` into `allocator` with the checks `parse_module` makes
/// (resource bounds, the errors the SWC parser reports, early errors and the
/// Flow guard), without lowering. Identifiers carry name hashes; contexts
/// come from [`bind::Bindings`] and [`bind::write_contexts`].

/// How many raw `>` or `}` characters in JSX text a parse tolerates (each costs a reparse).
const MAX_RAW_JSX_TEXT_CHARS: usize = 64;

/// The offset of a raw `>` or `}` in JSX text that oxc refused (Babel 7 accepts them as text).
fn raw_jsx_text_char(error: &oxc_diagnostics::OxcDiagnostic, text: &str) -> Option<usize> {
  if !error.message.starts_with("Unexpected token. Did you mean `{'") {
    return None;
  }
  let at = error.labels.first()?.offset() as usize;
  matches!(text.as_bytes().get(at), Some(b'>' | b'}')).then_some(at)
}

/// Parses `source` with oxc. A raw `>` or `}` in JSX text, which Babel 7 reads as text and oxc
/// refuses, is parsed as a plain text character of the same width; the JSX texts then take
/// their values back from `source`, so spans and values are the authored ones.
pub(crate) fn parse_source<'a>(
  allocator: &'a Allocator,
  source: &'a str,
  source_type: oxc_span::SourceType,
  options: oxc_parser::ParseOptions,
) -> oxc_parser::ParserReturn<'a> {
  let mut text = source;
  let mut masked: Option<String> = None;
  let mut tolerated = 0;
  loop {
    let ret = oxc_parser::Parser::new(allocator, text, source_type)
      .with_options(options)
      .with_config(oxc_parser::config::TokensParserConfig)
      .parse();
    if source_type.is_jsx() && tolerated < MAX_RAW_JSX_TEXT_CHARS {
      if let Some(at) = ret.diagnostics.iter().find_map(|error| raw_jsx_text_char(error, text)) {
        let buffer = masked.get_or_insert_with(|| source.to_owned());
        buffer.replace_range(at..at + 1, "x");
        text = allocator.alloc_str(buffer);
        tolerated += 1;
        continue;
      }
    }
    let mut ret = ret;
    if masked.is_some() {
      use oxc_ast_visit::VisitMut;
      struct Restore<'a>(&'a str);
      impl<'a> VisitMut<'a> for Restore<'a> {
        fn visit_jsx_text(&mut self, it: &mut oxc_ast::ast::JSXText<'a>) {
          let authored = &self.0[it.span.start as usize..it.span.end as usize];
          it.value = authored.into();
          it.raw = Some(authored.into());
        }
      }
      Restore(source).visit_program(&mut ret.program);
      ret.program.source_text = source;
    }
    return ret;
  }
}

pub fn parse_program<'a>(
  allocator: &'a Allocator,
  source: &'a str,
  dialect: Dialect,
  source_type: SourceType,
) -> Result<ParsedProgram<'a>, ParseError> {
  // Input past the bounds the compiler walks is still parsed when the parser
  // alone can read it, so the caller can report which nesting budget it
  // exceeds; nothing else walks it.
  let past_bounds = match limits::scan(source, has_jsx(dialect)) {
    Ok(()) => false,
    Err(_) => {
      limits::scan_parse_only(source, has_jsx(dialect))
        .map_err(|at| ParseError::resource_limit(at, at))?;
      true
    },
  };
  let ret = parse_source(
    allocator,
    source,
    oxc_source_type(dialect, source_type),
    parse_options(true),
  );
  if let Some(error) = ret.diagnostics.iter().find(|error| !swc_accepts(error)) {
    return Err(parse_error(error, source.len()));
  }
  if past_bounds {
    return Ok(ParsedProgram {
      program: ret.program,
      tokens: ret.tokens,
      source_type: SourceType::Module,
      past_bounds,
    });
  }
  if dialect == Dialect::Flow {
    if let Some(span) = flow_type_argument_tokens(&ret.tokens) {
      return Err(ParseError {
        message: "Flow type arguments read as comparisons in JavaScript".into(),
        start: span.start as usize,
        end: span.end as usize,
      });
    }
  }
  {
    use oxc_ast_visit::Visit;
    let mut early =
      early_errors::EarlyErrors::new(source, dialect, ret.program.source_type.is_module());
    early.visit_program(&ret.program);
    if early.depth.exceeded.is_some() {
      // Past the bounds of the walks after parsing: the caller reports the
      // nesting budget the program exceeds.
      return Ok(ParsedProgram {
        program: ret.program,
        tokens: ret.tokens,
        source_type: SourceType::Module,
        past_bounds: true,
      });
    }
    if let Some((message, span)) = early.error {
      return Err(ParseError {
        message,
        start: span.start as usize,
        end: span.end as usize,
      });
    }
  }
  let resolved = if ret.program.source_type.is_module() {
    SourceType::Module
  } else {
    SourceType::Script
  };
  Ok(ParsedProgram {
    program: ret.program,
    tokens: ret.tokens,
    source_type: resolved,
    past_bounds: false,
  })
}

/// Parses code the compiler emitted from a program that passed its checks
/// (the output check's reparse): no bounds or early-error walk.
pub fn parse_printed_program<'a>(
  allocator: &'a Allocator,
  source: &'a str,
  dialect: Dialect,
  source_type: SourceType,
) -> Result<ParsedProgram<'a>, ParseError> {
  let ret = parse_source(
    allocator,
    source,
    oxc_source_type(dialect, source_type),
    parse_options(true),
  );
  if let Some(error) = ret.diagnostics.iter().find(|error| !swc_accepts(error)) {
    return Err(parse_error(error, source.len()));
  }
  let resolved = if ret.program.source_type.is_module() {
    SourceType::Module
  } else {
    SourceType::Script
  };
  Ok(ParsedProgram {
    program: ret.program,
    tokens: ret.tokens,
    source_type: resolved,
    past_bounds: false,
  })
}

/// A parse diagnostic as a [`ParseError`] (its first label's range, clamped to the text).
pub(crate) fn parse_error(error: &oxc_diagnostics::OxcDiagnostic, len: usize) -> ParseError {
  let (start, end) = error
    .labels
    .first()
    .map(|label| (label.offset(), label.offset() + label.len()))
    .unwrap_or((0, 0));
  ParseError {
    message: error.message.to_string(),
    start: (start as usize).min(len),
    end: (end as usize).min(len),
  }
}
