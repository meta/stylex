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
mod early_errors;
pub mod flow;
mod limits;
mod lower;
pub mod print;

/// The grammar a file is parsed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
  /// JavaScript with JSX.
  JavaScript,
  /// Flow with JSX. oxc does not parse Flow: Flow's parser reads the file,
  /// its Flow-only syntax is blanked, and oxc parses the JavaScript left
  /// (`flow`). Spans index the original text.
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
  /// Flow input: Flow's parser and the blanking (`flow`).
  pub flow: std::time::Duration,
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
  let parse_as_is = |phases: Option<&mut Phases>| {
    parse_text(
      file,
      &file.src,
      None,
      comments,
      dialect,
      source_type,
      bind,
      checks,
      true,
      phases,
    )
  };
  if dialect != Dialect::Flow {
    return parse_as_is(phases);
  }
  // Flow, fast path: most `.js` files have no Flow syntax, and oxc reads them
  // as they are, guarded against `f<T>(x)` (which JavaScript reads as
  // comparisons). Any other Flow syntax makes JavaScript fail to parse, so a
  // file oxc accepts here has none and reads the same as through Flow's
  // parser. A failed parse leaves nothing in `comments`.
  match parse_as_is(phases.as_deref_mut()) {
    Ok(parsed) => Ok(parsed),
    Err(error) if error.is_resource_limit() => Err(error),
    Err(error) => parse_flow(
      file,
      comments,
      source_type,
      bind,
      checks,
      phases,
      Some(error),
    ),
  }
}

/// `parse_module` for Flow input without the fast path: always through
/// Flow's parser. Not part of the API (benchmarks and tests).
#[doc(hidden)]
pub fn parse_module_through_flow(
  file: &SourceFile,
  comments: &SingleThreadedComments,
  source_type: SourceType,
  bind: Option<(swc_core::common::Mark, swc_core::common::Mark)>,
) -> Result<(ir::Module, SourceType, bool), ParseError> {
  parse_flow(file, comments, source_type, bind, true, None, None)
}

/// Flow input through Flow's parser: its Flow-only syntax is blanked
/// (`flow`), then oxc parses the JavaScript that is left. `fast_error`: the
/// fast path's error, if it ran, which is the file's error if Flow's parser
/// rejects the file too.
fn parse_flow(
  file: &SourceFile,
  comments: &SingleThreadedComments,
  source_type: SourceType,
  bind: Option<(swc_core::common::Mark, swc_core::common::Mark)>,
  checks: bool,
  mut phases: Option<&mut Phases>,
  fast_error: Option<ParseError>,
) -> Result<(ir::Module, SourceType, bool), ParseError> {
  let dialect = Dialect::Flow;
  let clock = phases.as_ref().map(|_| std::time::Instant::now());
  // `to_javascript` runs the pre-parse bound itself.
  let rewritten = flow::to_javascript(&file.src);
  if let (Some(start), Some(phases)) = (clock, phases.as_deref_mut()) {
    phases.flow += start.elapsed();
  }
  match rewritten {
    Ok(flow) => {
      let input = lower::FlowInput {
        original: &file.src,
        map: flow.map.as_ref(),
        facts: &flow.facts,
      };
      // `export type` makes a file a module; blanked, it no longer shows.
      let source_type = match source_type {
        SourceType::Unambiguous if flow.facts.type_only_module_syntax => SourceType::Module,
        other => other,
      };
      parse_text(
        file,
        &flow.text,
        Some(input),
        comments,
        dialect,
        source_type,
        bind,
        checks,
        true,
        phases,
      )
    },
    // Input Flow's parser rejects may still be JavaScript it does not know
    // (newer syntax). oxc reads it as JavaScript, refusing what Flow would
    // read as call type arguments; its error is the file's error. When oxc
    // read it and only a guard (which errs on the side of Flow) refused it,
    // the JavaScript reading stands.
    Err(flow::FlowError::Parse { .. }) => match fast_error {
      Some(error) if is_guard_error(&error) => parse_text(
        file,
        &file.src,
        None,
        comments,
        dialect,
        source_type,
        bind,
        checks,
        false,
        phases,
      ),
      Some(error) => Err(error),
      None => parse_text(
        file,
        &file.src,
        None,
        comments,
        dialect,
        source_type,
        bind,
        checks,
        true,
        phases,
      ),
    },
    Err(flow::FlowError::TooDeep { at }) => {
      Err(ParseError::resource_limit(at as usize, at as usize))
    },
    Err(error @ (flow::FlowError::Unsupported { .. } | flow::FlowError::Invalid { .. })) => {
      let (start, end) = error.range();
      Err(ParseError {
        message: error.message(),
        start: start as usize,
        end: end as usize,
      })
    },
  }
}

/// The guards' errors: oxc read Flow input as JavaScript, but Flow may read
/// it otherwise (see `flow_type_argument_tokens` and
/// `flow_keyword_before_line_break`).
const GUARD_TYPE_ARGUMENTS: &str = "Flow type arguments read as comparisons in JavaScript";
const GUARD_KEYWORD: &str = "a Flow declaration keyword reads as an identifier in JavaScript";

fn is_guard_error(error: &ParseError) -> bool {
  error.message == GUARD_TYPE_ARGUMENTS || error.message == GUARD_KEYWORD
}

/// Parses `source` (the file's text, or Flow input rewritten as JavaScript
/// with `flow`) with oxc and lowers it with spans in `file`.
#[allow(clippy::too_many_arguments)]
fn parse_text(
  file: &SourceFile,
  source: &str,
  flow: Option<lower::FlowInput<'_>>,
  comments: &SingleThreadedComments,
  dialect: Dialect,
  source_type: SourceType,
  bind: Option<(swc_core::common::Mark, swc_core::common::Mark)>,
  checks: bool,
  guard: bool,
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
  let map = flow.and_then(|flow| flow.map);
  let to_original = |error: ParseError| match map {
    Some(map) => ParseError {
      start: map.original(error.start as u32) as usize,
      end: map.original(error.end as u32) as usize,
      ..error
    },
    None => error,
  };
  // Flow input oxc reads as is gets the call type argument guard; rewritten
  // Flow input has no type arguments left.
  let flow_guard = guard && dialect == Dialect::Flow && flow.is_none();
  let allocator = Allocator::default();
  if checks {
    limits::scan(source, has_jsx(dialect))
      .map_err(|at| to_original(ParseError::resource_limit(at, at)))?;
  }
  let ret = oxc_parser::Parser::new(&allocator, source, oxc_source_type(dialect, source_type))
    .with_options(parse_options(bind.is_some()))
    .with_config(oxc_parser::config::TokensParserConfig)
    .parse();
  if let Some(error) = ret.diagnostics.iter().find(|error| !swc_accepts(error)) {
    return Err(to_original(lower::parse_error(error, source.len())));
  }
  if flow_guard {
    if let Some(span) = flow_keyword_before_line_break(&ret.tokens, source) {
      return Err(ParseError {
        message: GUARD_KEYWORD.into(),
        start: span.start as usize,
        end: span.end as usize,
      });
    }
    if let Some(span) = flow_type_argument_tokens(&ret.tokens) {
      return Err(ParseError {
        message: GUARD_TYPE_ARGUMENTS.into(),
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
      return Err(to_original(ParseError::resource_limit(
        span.start as usize,
        span.end as usize,
      )));
    }
    if let Some((message, span)) = early.error {
      return Err(to_original(ParseError {
        message,
        start: span.start as usize,
        end: span.end as usize,
      }));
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
  lowerer.flow = flow;
  // Flow call type arguments (`f<T>(x)`) are valid JavaScript with another
  // meaning (`(f < T) > (x)`), so oxc accepts them silently. For Flow input
  // oxc reads as is, the lowering refuses that shape.
  lowerer.flow_guard = flow_guard;
  let mut module = lowerer.lower_program(&ret.program).map_err(to_original)?;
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
      map,
    },
    comments,
  );
  if let Some(flow) = flow {
    add_hidden_comments(flow, file.start_pos.0, comments);
  }
  lap(|p| &mut p.comments, &mut phases);
  Ok((module, resolved, binder.is_some()))
}

/// Adds the comments the Flow rewrite blanked (`FlowFacts::hidden_comments`)
/// as leading comments of the next token, where SWC has them.
fn add_hidden_comments(flow: lower::FlowInput<'_>, base: u32, comments: &SingleThreadedComments) {
  use swc_core::common::{
    BytePos, Span,
    comments::{Comment, CommentKind, Comments},
  };
  for &(start, end, block) in &flow.facts.hidden_comments {
    let text = if block {
      &flow.original[start as usize + 2..end as usize - 2]
    } else {
      &flow.original[start as usize + 2..end as usize]
    };
    let rest = &flow.original[end as usize..];
    let next = end as usize + (rest.len() - rest.trim_start().len());
    comments.add_leading(
      BytePos(base + next as u32),
      Comment {
        kind: if block {
          CommentKind::Block
        } else {
          CommentKind::Line
        },
        span: Span::new(BytePos(base + start), BytePos(base + end)),
        text: text.into(),
      },
    );
  }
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
        message: GUARD_TYPE_ARGUMENTS.into(),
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
      map: None,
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

  /// The first statement's expression, unwrapped from its expression
  /// statement.
  fn first_expr(source: &str, dialect: Dialect) -> Option<ir::Expr> {
    let cm: Lrc<SourceMap> = Default::default();
    let file = cm.new_source_file(FileName::Anon.into(), source.to_owned());
    let (module, _, _) = parse_module(
      &file,
      &SingleThreadedComments::default(),
      dialect,
      SourceType::Module,
      None,
    )
    .ok()?;
    match module.body.into_iter().next()? {
      ir::ModuleItem::Stmt(ir::Stmt::Expr(stmt)) => Some(*stmt.expr),
      _ => None,
    }
  }

  #[test]
  fn flow_call_type_arguments_are_calls() {
    // Flow reads `f<T>(x)` as a call with type arguments, JavaScript as
    // comparisons. Flow input is read by Flow's parser, so the type
    // arguments are blanked and oxc sees the call.
    for source in [
      "t.color<string>(value);",
      "f<A, B>(x);",
      "f<T>(x)(y);",
      "f<Array<T>>(x);",
      "f<T> (x).y;",
      "f<T>\n(x).y;",
      "f<T> /* c */ (x).y;",
    ] {
      let flow = first_expr(source, Dialect::Flow).expect(source);
      assert!(
        !matches!(flow, ir::Expr::Bin(_) | ir::Expr::Seq(_)),
        "{source}: Flow input read as comparisons"
      );
      let js = first_expr(source, Dialect::JavaScript).expect(source);
      assert!(
        matches!(js, ir::Expr::Bin(_) | ir::Expr::Seq(_)),
        "{source}"
      );
    }
    assert!(matches!(
      first_expr("f<T>`x`;", Dialect::Flow),
      Some(ir::Expr::TaggedTpl(_))
    ));
    assert!(parse(
      "const v = stylex.create<T>({root: {color: 'red'}}).root;",
      Dialect::Flow
    ));
    assert!(parse("a < b; c > d;", Dialect::Flow));
  }
}

/// `component` or `declare` followed by a name on the next line
/// (`component\nC() {}` split as `component\nC()\n{}`, `declare\nvar x`)
/// is also valid JavaScript: an identifier statement, then the rest. Flow
/// (like the SWC Flow parser and Babel) reads a declaration, so the fast
/// path leaves such a file to Flow's parser.
fn flow_keyword_before_line_break(
  tokens: &[oxc_parser::Token],
  source: &str,
) -> Option<oxc_span::Span> {
  use oxc_parser::Kind;
  (0..tokens.len().saturating_sub(1)).find_map(|i| {
    let (a, b) = (tokens[i], tokens[i + 1]);
    // At the start of a statement: first, on a new line, or after `;`, `{`
    // or `}` (not a property name after `.`).
    let statement_start = match i.checked_sub(1).map(|p| tokens[p].kind()) {
      None => true,
      Some(Kind::Dot | Kind::QuestionDot) => false,
      Some(Kind::Semicolon | Kind::LCurly | Kind::RCurly) => true,
      Some(_) => a.is_on_new_line(),
    };
    (statement_start
      && a.kind().is_identifier_name()
      && b.is_on_new_line()
      && b.kind().is_identifier_name()
      && matches!(
        source.get(a.start() as usize..a.end() as usize),
        Some("component" | "declare")
      ))
    .then(|| oxc_span::Span::new(a.start(), b.end()))
  })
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
