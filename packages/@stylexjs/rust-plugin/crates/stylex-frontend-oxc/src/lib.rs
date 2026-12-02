//! oxc front end for the StyleX compiler: parsing (with the checks the
//! compiler's parser made), binding, printing, splice emission and code frames
//! over oxc's AST. The contract is in `docs/oxc-front-end.md`:
//!
//! - spans are 0-based byte offsets into the source text;
//! - identifiers carry name hashes, and the binder's contexts in their
//!   `reference_id`/`symbol_id` cells (`bind::write_contexts`);
//! - the compiler core rewrites the program in place and records its edits,
//!   which `emit` splices into the authored text.

use oxc_allocator::Allocator;

pub mod bind;
pub mod comment_map;
mod comments;
pub mod ctxt;
mod early_errors;
pub mod emit;
pub mod flow;
pub mod flow_ast;
pub mod frame;
mod limits;
pub mod line_index;
pub mod print_oxc;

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
  /// The error for input past the front end's stack bounds.
  pub fn resource_limit(start: usize, end: usize) -> Self {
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

/// oxc parser checks the compiler's earlier parser (SWC) did not make, so
/// input it accepted still compiles. They do not change the tree.
pub(crate) fn tolerated(error: &oxc_diagnostics::OxcDiagnostic) -> bool {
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
    // The core sees parentheses as nodes, as it did on SWC's AST.
    preserve_parens: true,
    enable_ident_hashes: ident_hashes,
    ..oxc_parser::ParseOptions::default()
  }
}

/// The parser settings the front end uses, for its tests. Not part of the API.
#[doc(hidden)]
pub mod testing {
  pub fn parse_options() -> oxc_parser::ParseOptions {
    super::parse_options(false)
  }

  pub fn source_type(
    dialect: super::Dialect,
    source_type: super::SourceType,
  ) -> oxc_span::SourceType {
    super::oxc_source_type(dialect, source_type)
  }
}

/// Flow call and tagged-template type arguments (`f<T>(x)`, `f<A, B>(x).y`,
/// `` f<T>`x` ``) are also valid JavaScript (`(f < T) > (x)`, a sequence of
/// comparisons, ...), so oxc accepts them with another meaning. Conservative
/// token check for Flow input: a `>`, `>>` or `>>>` followed by `(` or a
/// template (whitespace and comments allowed between), after some `<` earlier
/// in the file. A match refuses the file as Flow the compiler cannot read (a
/// false positive refuses valid input; Flow input is stripped first).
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
  /// Flow input read through Flow's parser: the JavaScript oxc parsed, how its
  /// offsets map back, and what the rewrite removed (`flow::FlowFacts`).
  /// Apply it to the program with `flow_ast::apply`.
  pub flow: Option<flow::FlowSource>,
}

/// The offset of a raw `>` or `}` in JSX text that oxc refused (Babel 7 accepts them as text).
fn raw_jsx_text_char(error: &oxc_diagnostics::OxcDiagnostic, text: &str) -> Option<usize> {
  if !error
    .message
    .starts_with("Unexpected token. Did you mean `{'")
  {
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
  loop {
    let ret = oxc_parser::Parser::new(allocator, text, source_type)
      .with_options(options)
      .with_config(oxc_parser::config::TokensParserConfig)
      .parse();
    // Each raw character found masks one byte of `source` and the parse runs
    // again, so the loop ends (it costs one parse per such character).
    if source_type.is_jsx()
      && let Some(at) = ret
        .diagnostics
        .iter()
        .find_map(|error| raw_jsx_text_char(error, text))
    {
      let buffer = masked.get_or_insert_with(|| source.to_owned());
      buffer.replace_range(at..at + 1, "x");
      text = allocator.alloc_str(buffer);
      continue;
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

/// Parses `source` into `allocator` with the compiler's checks: resource
/// bounds, the errors its earlier parser reported, early errors and the Flow
/// guard. Identifiers carry name hashes; contexts come from
/// [`bind::Bindings`] and [`bind::write_contexts`].
pub fn parse_program<'a>(
  allocator: &'a Allocator,
  source: &'a str,
  dialect: Dialect,
  source_type: SourceType,
) -> Result<ParsedProgram<'a>, ParseError> {
  if dialect != Dialect::Flow {
    return parse_checked(allocator, source, dialect, source_type, None);
  }
  // Flow, fast path: most `.js` files have no Flow syntax, and oxc reads them
  // as they are, guarded against `f<T>(x)` (which JavaScript reads as
  // comparisons). Any other Flow syntax makes JavaScript fail to parse, so a
  // file oxc accepts here has none and reads the same as through Flow's
  // parser.
  let fast_error = match parse_checked(allocator, source, dialect, source_type, None) {
    Ok(parsed) => return Ok(parsed),
    Err(error) if error.is_resource_limit() => return Err(error),
    Err(error) => error,
  };
  // Through Flow's parser: its Flow-only syntax is blanked (`flow`), then oxc
  // parses the JavaScript that is left.
  match flow::to_javascript(source) {
    Ok(rewritten) => {
      let text: &'a str = allocator.alloc_str(&rewritten.text);
      let map = rewritten.map.clone();
      parse_checked(allocator, text, dialect, source_type, Some(rewritten)).map_err(|mut error| {
        if let Some(map) = &map {
          error.start = map.original(error.start as u32) as usize;
          error.end = map.original(error.end as u32) as usize;
        }
        error
      })
    },
    // Input Flow's parser rejects may still be JavaScript it does not know
    // (newer syntax); oxc's error on the original is the file's error.
    Err(flow::FlowError::Parse { .. }) => Err(fast_error),
    Err(flow::FlowError::TooDeep) => Err(ParseError::resource_limit(0, 0)),
    Err(error) => {
      let (start, end) = error.range();
      Err(ParseError {
        message: error.message(),
        start: start as usize,
        end: end as usize,
      })
    },
  }
}

/// Parses `source` with oxc and the compiler's checks. `flow`: the Flow
/// rewrite `source` came from, if any (its type arguments are already gone,
/// so the call guard does not run).
fn parse_checked<'a>(
  allocator: &'a Allocator,
  source: &'a str,
  dialect: Dialect,
  source_type: SourceType,
  flow: Option<flow::FlowSource>,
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
  if let Some(error) = ret.diagnostics.iter().find(|error| !tolerated(error)) {
    return Err(parse_error(error, source.len()));
  }
  if past_bounds {
    return Ok(ParsedProgram {
      program: ret.program,
      tokens: ret.tokens,
      source_type: SourceType::Module,
      past_bounds,
      flow,
    });
  }
  if dialect == Dialect::Flow
    && flow.is_none()
    && let Some(span) = flow_type_argument_tokens(&ret.tokens)
  {
    return Err(ParseError {
      message: "Flow type arguments read as comparisons in JavaScript".into(),
      start: span.start as usize,
      end: span.end as usize,
    });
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
        flow,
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
    flow,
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
  if let Some(error) = ret.diagnostics.iter().find(|error| !tolerated(error)) {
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
    flow: None,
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

#[cfg(test)]
mod flow_ambiguity_tests {
  use super::*;

  /// The first statement's expression kind, and whether Flow's parser read the file.
  fn first_expr(source: &str, dialect: Dialect) -> Option<(&'static str, bool)> {
    let allocator = Allocator::default();
    let parsed = parse_program(&allocator, source, dialect, SourceType::Module).ok()?;
    let kind = match parsed.program.body.first()? {
      oxc_ast::ast::Statement::ExpressionStatement(stmt) => match &stmt.expression {
        oxc_ast::ast::Expression::BinaryExpression(_)
        | oxc_ast::ast::Expression::SequenceExpression(_) => "comparison",
        oxc_ast::ast::Expression::CallExpression(_)
        | oxc_ast::ast::Expression::StaticMemberExpression(_)
        | oxc_ast::ast::Expression::TaggedTemplateExpression(_) => "call",
        _ => "other",
      },
      _ => "statement",
    };
    Some((kind, parsed.flow.is_some()))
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
      "f<T>`x`;",
    ] {
      assert_eq!(
        first_expr(source, Dialect::Flow),
        Some(("call", true)),
        "{source}"
      );
      assert_eq!(
        first_expr(source, Dialect::JavaScript).map(|e| e.0),
        Some("comparison"),
        "{source}"
      );
    }
    assert_eq!(
      first_expr("a < b; c > d;", Dialect::Flow),
      Some(("comparison", false))
    );
  }
}
