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
      // Babel's JSX grammar takes a sequence in an attribute's expression.
      | "JSX expressions may not use the comma operator"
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
/// in the file. A match refuses the file as Flow the compiler cannot read (a
/// false positive refuses valid input; Flow input is stripped first).
fn flow_type_argument_tokens(tokens: &[oxc_parser::Token]) -> Option<oxc_span::Span> {
  use oxc_parser::Kind;
  // `new C<T>` (Flow allows constructor type arguments without parentheses):
  // `new`, a callee (a name, `(...)`, `.name` or `[...]` links), then `<`.
  for (index, token) in tokens.iter().enumerate() {
    if token.kind() != Kind::New {
      continue;
    }
    let mut at = index + 1;
    let mut callee = false;
    while let Some(next) = tokens.get(at) {
      match next.kind() {
        Kind::LParen | Kind::LBrack if !callee || next.kind() == Kind::LBrack => {
          // A balanced group: the parenthesized callee, or a computed link.
          let (open, close) = if next.kind() == Kind::LParen {
            (Kind::LParen, Kind::RParen)
          } else {
            (Kind::LBrack, Kind::RBrack)
          };
          let mut depth = 0usize;
          while let Some(t) = tokens.get(at) {
            if t.kind() == open {
              depth += 1;
            } else if t.kind() == close {
              depth -= 1;
              if depth == 0 {
                break;
              }
            }
            at += 1;
          }
          at += 1;
          callee = true;
        },
        Kind::Dot if callee => {
          if !tokens
            .get(at + 1)
            .is_some_and(|t| t.kind().is_identifier_name())
          {
            break;
          }
          at += 2;
        },
        kind if !callee && kind.is_identifier_name() => {
          at += 1;
          callee = true;
        },
        Kind::LAngle if callee => {
          return Some(oxc_span::Span::new(token.start(), next.end()));
        },
        _ => break,
      }
    }
  }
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
  /// The tokens, recorded only where the Flow guards read them (a `.js` file
  /// oxc reads as it is); empty for TypeScript, rewritten Flow and printed
  /// programs.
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

/// The first comment, when oxc failed the parse and reported only that the
/// comment says `@flow` (see `oxc_parser`'s `flow_error`).
fn flow_pragma_comment(ret: &oxc_parser::ParserReturn<'_>, source: &str) -> Option<oxc_span::Span> {
  let [error] = &ret.diagnostics[..] else {
    return None;
  };
  if error.message != "Flow is not supported" {
    return None;
  }
  let comment = ret.program.comments.first()?.span;
  source
    .get(comment.start as usize..comment.end as usize)?
    .contains("@flow")
    .then_some(comment)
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
/// `tokens`: also return the token list (only the Flow guards read it; the
/// parser records no tokens otherwise).
pub(crate) fn parse_source<'a>(
  allocator: &'a Allocator,
  source: &'a str,
  source_type: oxc_span::SourceType,
  options: oxc_parser::ParseOptions,
  tokens: bool,
) -> oxc_parser::ParserReturn<'a> {
  let parse = |allocator: &'a Allocator, text: &'a str| {
    let parser = oxc_parser::Parser::new(allocator, text, source_type).with_options(options);
    if tokens {
      parser
        .with_config(oxc_parser::config::TokensParserConfig)
        .parse()
    } else {
      parser.parse()
    }
  };
  let mut ret = parse(allocator, source);
  // oxc reports any error in a file whose first comment says `@flow` as only
  // "Flow is not supported". The text is parsed again with the pragma
  // spelled otherwise, for the real errors (and the raw characters below).
  let mut text = source;
  if let Some(pragma) = flow_pragma_comment(&ret, source) {
    let mut unflagged = source.to_owned();
    let comment = &source[pragma.start as usize..pragma.end as usize];
    for (at, _) in comment.match_indices("@flow") {
      let at = pragma.start as usize + at + 1;
      unflagged.replace_range(at..at + 1, "F");
    }
    text = allocator.alloc_str(&unflagged);
    ret = parse(allocator, text);
    ret.program.source_text = source;
  }
  if !source_type.is_jsx() {
    return ret;
  }
  let Some(first) = ret
    .diagnostics
    .iter()
    .find_map(|error| raw_jsx_text_char(error, text))
  else {
    return ret;
  };
  // Each raw character found masks one byte and the parse runs again (one
  // parse per such character), in a scratch arena reset between attempts, so
  // memory stays that of one parse; the masked text is then parsed for real.
  let mut masked = text.to_owned();
  masked.replace_range(first..first + 1, "x");
  let mut scratch = Allocator::default();
  loop {
    scratch.reset();
    let attempt = oxc_parser::Parser::new(&scratch, &masked, source_type)
      .with_options(options)
      .parse();
    let Some(at) = attempt
      .diagnostics
      .iter()
      .find_map(|error| raw_jsx_text_char(error, &masked))
    else {
      break;
    };
    drop(attempt);
    masked.replace_range(at..at + 1, "x");
  }
  let text: &'a str = allocator.alloc_str(&masked);
  let mut ret = parse(allocator, text);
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
  ret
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
  match flow::to_javascript_cached(source) {
    Ok(rewritten) => {
      let text: &'a str = allocator.alloc_str(&rewritten.text);
      let map = rewritten.map.clone();
      // `export type` makes a file a module; blanked, it no longer shows.
      let source_type = match source_type {
        SourceType::Unambiguous if rewritten.facts.type_only_module_syntax => SourceType::Module,
        other => other,
      };
      parse_checked(allocator, text, dialect, source_type, Some(rewritten)).map_err(|mut error| {
        if let Some(map) = &map {
          error.start = map.original(error.start as u32) as usize;
          error.end = map.original(error.end as u32) as usize;
        }
        error
      })
    },
    // Input Flow's parser rejects may still be JavaScript it does not know
    // (newer syntax); oxc's error on the original is the file's error. A
    // guard's error stands too: the JavaScript reading may be wrong.
    Err(flow::FlowError::Parse { .. }) => Err(fast_error),
    Err(flow::FlowError::TooDeep { at }) => {
      Err(ParseError::resource_limit(at as usize, at as usize))
    },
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

/// The guards' errors: oxc read Flow input as JavaScript, but Flow may read
/// it otherwise (see `flow_type_argument_tokens` and
/// `flow_keyword_before_line_break`). If Flow's parser rejects the file, the
/// guard's error is the file's error.
const FLOW_TYPE_ARGUMENTS: &str = "Flow type arguments read as comparisons in JavaScript";
const GUARD_KEYWORD: &str = "a Flow declaration keyword reads as an identifier in JavaScript";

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
  // The Flow guards below read the token list; nothing else does.
  let guarded = dialect == Dialect::Flow && flow.is_none();
  let ret = parse_source(
    allocator,
    source,
    oxc_source_type(dialect, source_type),
    parse_options(true),
    guarded,
  );
  if let Some(error) = ret.diagnostics.iter().find(|error| !tolerated(error)) {
    return Err(parse_error(error, source.len()));
  }
  if source_type == SourceType::Script
    && let Some(error) = module_syntax_in_script(&ret.program)
  {
    return Err(error);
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
  if guarded {
    if let Some(span) = flow_keyword_before_line_break(&ret.tokens, source) {
      return Err(ParseError {
        message: GUARD_KEYWORD.into(),
        start: span.start as usize,
        end: span.end as usize,
      });
    }
    if let Some(span) = flow_type_argument_tokens(&ret.tokens) {
      return Err(ParseError {
        message: FLOW_TYPE_ARGUMENTS.into(),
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

/// The error for an import or export in a program the caller asked to read
/// as a script, as Babel reports it for an explicit script source type: an
/// import or export declaration, or a TypeScript `import x = ...`, at the top
/// level or inside a namespace or module declaration. oxc's JavaScript parser
/// reports the top-level ones itself; its TypeScript parser makes such a file
/// a module instead, as `tsc` does. The message is oxc's JavaScript one.
fn module_syntax_in_script(program: &oxc_ast::ast::Program<'_>) -> Option<ParseError> {
  use oxc_ast::ast::{Statement, TSNamespaceDeclaration, TSNamespaceDeclarationBody};
  fn in_namespace<'b, 'a>(namespace: &'b TSNamespaceDeclaration<'a>) -> Option<&'b Statement<'a>> {
    match &namespace.body {
      TSNamespaceDeclarationBody::TSNamespaceDeclaration(inner) => in_namespace(inner),
      TSNamespaceDeclarationBody::TSModuleBlock(block) => find(&block.body),
    }
  }
  fn find<'b, 'a>(statements: &'b [Statement<'a>]) -> Option<&'b Statement<'a>> {
    statements.iter().find_map(|statement| match statement {
      statement if statement.is_module_declaration() => Some(statement),
      Statement::TSImportEqualsDeclaration(_) => Some(statement),
      Statement::TSNamespaceDeclaration(namespace) => in_namespace(namespace),
      Statement::TSExternalModuleDeclaration(module) => {
        module.body.as_ref().and_then(|block| find(&block.body))
      },
      Statement::TSGlobalDeclaration(global) => find(&global.body.body),
      _ => None,
    })
  }
  let statement = find(&program.body)?;
  let keyword = match statement {
    Statement::ImportDeclaration(_) | Statement::TSImportEqualsDeclaration(_) => "import",
    _ => "export",
  };
  let span = oxc_span::GetSpan::span(statement);
  Some(ParseError {
    message: format!("Cannot use {keyword} statement outside a module"),
    start: span.start as usize,
    end: span.end as usize,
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
    false,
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

/// The comment ranges of code the emitter produced from a program of
/// `source_type`, read as the compiler reads input: tolerated diagnostics
/// pass, and JavaScript with Flow syntax goes through Flow's parser.
pub(crate) fn emitted_comments(
  code: &str,
  source_type: oxc_span::SourceType,
) -> Result<Vec<std::ops::Range<usize>>, String> {
  let comments = |program: &oxc_ast::ast::Program<'_>, map: Option<&flow::OffsetMap>| {
    program
      .comments
      .iter()
      .map(|c| {
        let (start, end) = match map {
          Some(map) => (map.original(c.span.start), map.original(c.span.end)),
          None => (c.span.start, c.span.end),
        };
        start as usize..end as usize
      })
      .collect::<Vec<_>>()
  };
  let allocator = Allocator::default();
  let ret = parse_source(&allocator, code, source_type, parse_options(false), false);
  let first_error = match ret.diagnostics.iter().find(|error| !tolerated(error)) {
    None => return Ok(comments(&ret.program, None)),
    Some(error) => error.message.to_string(),
  };
  if source_type.is_typescript() {
    return Err(first_error);
  }
  let Ok(rewritten) = flow::to_javascript(code) else {
    return Err(first_error);
  };
  let allocator = Allocator::default();
  let ret = parse_source(
    &allocator,
    &rewritten.text,
    source_type,
    parse_options(false),
    false,
  );
  match ret.diagnostics.iter().find(|error| !tolerated(error)) {
    None => {
      let mut ranges = comments(&ret.program, rewritten.map.as_ref());
      // Comments the rewrite blanked (`FlowFacts::hidden_comments`), already
      // at original offsets.
      ranges.extend(
        rewritten
          .facts
          .hidden_comments
          .iter()
          .map(|&(start, end, _)| start as usize..end as usize),
      );
      ranges.sort_by_key(|range| (range.start, range.end));
      Ok(ranges)
    },
    Some(_) => Err(first_error),
  }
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
