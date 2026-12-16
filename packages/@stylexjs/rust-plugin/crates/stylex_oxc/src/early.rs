//! Early errors Babel's parser raises on code that otherwise parses, at Babel's line and column.

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_diagnostics::OxcDiagnostic;
use oxc_semantic::SemanticBuilder;
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;

use crate::fx::HashMap;

/// What an error is, where a rule depends on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
  Other,
  /// Raised only in strict code (`with`, legacy octals, assigning to `eval`, ...).
  Strict,
  /// A strict-mode reserved word used as a name.
  Reserved,
  ReservedLet,
  Proto,
  DefaultExport,
  DuplicateExport,
  ExportUndefined,
  ArgumentClash,
  FunctionInStatement,
  Redeclared,
  /// Declared as a Flow enum and as something else. Babel's Flow plugin allows it.
  RedeclaredEnum,
  DuplicateConstructor,
  /// A plain unexpected token, which Babel and the other parser may place differently.
  Unexpected,
  /// A missing semicolon or an unterminated string or template.
  Unterminated,
}

/// An early error message (no position) and the byte offset Babel reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Early {
  pub msg: String,
  pub at: u32,
  pub kind: Kind,
}

impl Early {
  fn new(msg: &str, at: u32, kind: Kind) -> Option<Early> {
    Some(Early {
      msg: msg.to_string(),
      at,
      kind,
    })
  }
}

/// The file kind, which decides which rules apply.
#[derive(Clone, Copy)]
pub(crate) struct Mode {
  /// A Flow file. Babel reads it with hermes-parser, which skips strict-mode and module checks.
  pub hermes: bool,
  pub ts_file: bool,
}

/// Returns the error Babel would raise first, if any. `original` is the pre-blanking source.
pub(crate) fn check(program: &Program<'_>, mode: Mode, original: &str) -> Option<Early> {
  let mut extra = extra(program, mode.ts_file);
  // `gate` is a cheap walk that rules out most files before the semantic checker runs.
  let diagnostics = if gate(program) {
    // Capacity hints from the source length, so the builder skips its counting pass.
    let n = program.source_text.len() as u32;
    let ret = SemanticBuilder::new()
      .with_check_syntax_error(true)
      .with_stats(oxc_semantic::Stats::new(
        n / 6 + 16,
        n / 256 + 4,
        n / 128 + 8,
        n / 32 + 8,
      ))
      .build(program);
    // TypeScript, or JS that only the TSX parser read: oxc leaves these rules to TypeScript.
    if program.source_type.is_typescript() {
      ts_checks(program, &ret.semantic, &mut extra);
    }
    ret.diagnostics
  } else {
    oxc_diagnostics::Diagnostics::new()
  };
  let text = program.source_text;
  if diagnostics.is_empty() && extra.is_empty() {
    return None;
  }
  let sloppy = program.source_type.is_script()
    && !program
      .directives
      .iter()
      .any(|d| d.directive.as_str() == "use strict");
  first(
    diagnostics
      .iter()
      .filter_map(|d| locate(d, text, Some(program)))
      .chain(extra)
      // Babel's TypeScript plugin does not check duplicate constructors (overloads).
      .filter(|e| !(mode.ts_file && e.kind == Kind::DuplicateConstructor))
      .filter(|e| !(!mode.ts_file && e.kind == Kind::RedeclaredEnum))
      .filter(|e| !(mode.hermes && hermes_skips(e, text)))
      .filter(|e| !(sloppy && matches!(e.kind, Kind::Strict | Kind::Reserved | Kind::ReservedLet)))
      // `export { T }` of a blanked Flow type: an error only when `T` appears nowhere else.
      .filter(|e| {
        e.kind != Kind::ExportUndefined
          || original == text
          || quoted(&e.msg, '\'', '\'').is_none_or(|name| word_count(original, name) == 1)
      }),
  )
}

/// Early errors hermes-parser does not raise (it applies no strict-mode or module checks).
pub(crate) fn hermes_skips(e: &Early, text: &str) -> bool {
  let before = &text[..skip_ws_back(text, e.at as usize)];
  match e.kind {
    Kind::Strict
    | Kind::Reserved
    | Kind::Proto
    | Kind::DefaultExport
    | Kind::DuplicateExport
    | Kind::ExportUndefined => true,
    Kind::ReservedLet => !(before.ends_with("let") || before.ends_with("const")),
    Kind::ArgumentClash => !arrow_param(text, e.at as usize),
    // `if (x) function f() {}` (hermes raises its own error for a labeled function).
    Kind::FunctionInStatement => !before.ends_with(':'),
    // A function declared twice at the top level (sloppy-mode rules).
    Kind::Redeclared => before.ends_with("function"),
    _ => false,
  }
}

/// Whether `=>` follows the parameter list holding `at`.
fn arrow_param(text: &str, at: usize) -> bool {
  let mut depth = 0i32;
  for (i, b) in text.bytes().enumerate().skip(at) {
    match b {
      b'(' | b'[' | b'{' => depth += 1,
      b')' | b']' | b'}' if depth > 0 => depth -= 1,
      b')' => return text[skip_ws(text, i + 1)..].starts_with("=>"),
      _ => {},
    }
  }
  false
}

/// The early error for an oxc parse error, when Babel raises it at a known place.
pub(crate) fn from_parse_error(d: &OxcDiagnostic, text: &str) -> Option<Early> {
  locate(d, text, None)
}

/// The error Babel reports first. Undefined exports come last, redeclarations before duplicates.
pub(crate) fn first(it: impl Iterator<Item = Early>) -> Option<Early> {
  it.min_by_key(|e| {
    (
      e.kind == Kind::ExportUndefined,
      e.at,
      e.kind == Kind::DuplicateExport,
    )
  })
}

/// The text between `open` and `close` in a message.
fn quoted(msg: &str, open: char, close: char) -> Option<&str> {
  let s = msg.find(open)? + open.len_utf8();
  let e = s + msg[s..].find(close)?;
  Some(&msg[s..e])
}

/// Where Babel reports a malformed number literal starting at `start`, read as its tokenizer does.
fn number_error(text: &str, start: usize) -> Option<u32> {
  let b = text.as_bytes();
  let digit = |i: usize, radix: u32| b.get(i).is_some_and(|&c| (c as char).is_digit(radix));
  let ident = |i: usize| text[i..].starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$');
  // Digits and separators from `i`. A separator not between two digits is an error there.
  let digits = |mut i: usize, radix: u32| -> Result<usize, u32> {
    while digit(i, radix) || b.get(i) == Some(&b'_') {
      if b[i] == b'_' && !(i > 0 && digit(i - 1, radix) && digit(i + 1, radix)) {
        return Err(i as u32);
      }
      i += 1;
    }
    Ok(i)
  };
  let read = || -> Result<(), u32> {
    let radix = match (b[start], b.get(start + 1).map(u8::to_ascii_lowercase)) {
      (b'0', Some(b'x')) => 16,
      (b'0', Some(b'o')) => 8,
      (b'0', Some(b'b')) => 2,
      _ => 10,
    };
    let mut i = digits(if radix == 10 { start } else { start + 2 }, radix)?;
    let legacy = radix == 10 && b[start] == b'0' && i > start + 1;
    if radix != 10 && (i == start + 2 || (radix < 10 && digit(i, 10))) {
      return Err(i as u32);
    }
    let mut float = false;
    if radix == 10 && b.get(i) == Some(&b'.') {
      float = true;
      i = digits(i + 1, 10)?;
    }
    if radix == 10 && matches!(b.get(i), Some(b'e' | b'E')) {
      float = true;
      i += 1 + usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
      i = if digit(i, 10) {
        digits(i, 10)?
      } else {
        return Err(start as u32);
      };
    }
    let bigint = b.get(i) == Some(&b'n');
    if legacy && (bigint || float) || bigint && float {
      return Err(start as u32);
    }
    i += usize::from(bigint);
    if ident(i) { Err(i as u32) } else { Ok(()) }
  };
  let number = digit(start, 10) || (b.get(start) == Some(&b'.') && digit(start + 1, 10));
  if number { read().err() } else { None }
}

fn number_start(text: &str, p: usize) -> usize {
  // An exponent sign belongs to the number.
  let q = if text[..p].ends_with(['+', '-']) && text[..p - 1].ends_with(['e', 'E']) {
    p - 1
  } else {
    p
  };
  text[..q]
    .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_'))
    .map_or(0, |i| i + 1)
}

/// The start of `let` in `let = ` right before `pos`, where `let` begins a statement.
fn let_before_assign(text: &str, pos: u32) -> Option<u32> {
  let eq = skip_ws_back(text, (pos as usize).min(text.len()));
  if !text[..eq].ends_with('=') || text[..eq - 1].ends_with(|c| "=!<>+-*/%&|^".contains(c)) {
    return None;
  }
  let end = skip_ws_back(text, eq - 1);
  let start = end.checked_sub(3)?;
  if text.get(start..end) != Some("let")
    || text[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || "_$.".contains(c))
  {
    return None;
  }
  let prev = skip_ws_back(text, start);
  let statement =
    prev == 0 || b";{}".contains(&text.as_bytes()[prev - 1]) || text[prev..start].contains('\n');
  statement.then_some(start as u32)
}

fn keyword_before(text: &str, pos: u32, kw: &str) -> Option<u32> {
  text[..(pos as usize).min(text.len())]
    .rfind(kw)
    .map(|k| k as u32)
}

fn skip_ws_back(text: &str, mut i: usize) -> usize {
  while i > 0 && text.as_bytes()[i - 1].is_ascii_whitespace() {
    i -= 1;
  }
  i
}

fn skip_ws(text: &str, mut i: usize) -> usize {
  while i < text.len() && text.as_bytes()[i].is_ascii_whitespace() {
    i += 1;
  }
  i
}

/// The oxc diagnostics Babel also raises, at Babel's position. Others are dropped.
fn locate(d: &OxcDiagnostic, text: &str, program: Option<&Program<'_>>) -> Option<Early> {
  use Kind::*;
  let m = d.message.as_ref();
  let s = d.labels.first()?.offset();
  let e = s + d.labels.first()?.len();
  let last = d.labels.last()?.offset();
  let at = |at: u32, kind: Kind| Early::new(m, at, kind);
  match m {
    "Multiple constructor implementations are not allowed." => at(last, DuplicateConstructor),
    "Super calls are not permitted outside constructors or in nested functions inside constructors."
    | "'super' can only be referenced in a derived class."
    | "'super' can only be referenced in members of derived classes or object literal expressions."
    | "Illegal break statement"
    | "Cannot assign to 'eval' in strict mode"
    | "Cannot assign to 'arguments' in strict mode"
    | "`await` is only allowed within async functions and at the top levels of modules"
    | "for-of loop variable declaration may not have an initializer"
    | "for-in loop variable declaration may not have an initializer"
    | "'arguments' is not allowed in class field initializer" => at(
      s,
      if m.contains("strict mode") {
        Strict
      } else {
        Other
      },
    ),
    "'with' statements are not allowed" => at(s, Strict),
    "Invalid function declaration" => at(s, FunctionInStatement),
    "Illegal continue statement: no surrounding iteration statement"
    | "A `continue` statement can only jump to a label of an enclosing `for`, `while` or `do while` statement." =>
    {
      let k = d
        .labels
        .iter()
        .map(|l| l.offset())
        .find(|&k| text[k as usize..].starts_with("continue"));
      at(k.or_else(|| keyword_before(text, last, "continue"))?, Other)
    },
    "Use of undefined label" => {
      let b = keyword_before(text, s, "break");
      let c = keyword_before(text, s, "continue");
      at(if c > b { c } else { b }?, Other)
    },
    "Missing initializer in const declaration" => at(e, Other),
    "Delete of an unqualified identifier in strict mode." => {
      at(keyword_before(text, s, "delete")?, Strict)
    },
    "The operand of a 'delete' operator cannot be a private identifier." => {
      at(keyword_before(text, s, "delete")?, Other)
    },
    "'0'-prefixed octal literals and octal escape sequences are deprecated" => {
      let src = &text[s as usize..e as usize];
      // In a string Babel points at the digit after the backslash.
      let k = if src.starts_with(['\'', '"']) {
        src
          .as_bytes()
          .windows(2)
          .position(|w| w[0] == b'\\' && w[1].is_ascii_digit())? as u32
          + 1
      } else {
        0
      };
      at(s + k, Strict)
    },
    "A module cannot have multiple default exports." => {
      at(keyword_before(text, last, "export")?, DefaultExport)
    },
    "A 'get' accessor must not have any formal parameters." => {
      at(accessor_start(text, s, "get")?, Other)
    },
    "A 'set' accessor must have exactly one parameter." => {
      at(accessor_start(text, s, "set")?, Other)
    },
    "Illegal 'use strict' directive in function with non-simple parameter list" => {
      at(enclosing_function_start(program?, s)?, Other)
    },
    // `let = ;`: Babel rejects `let` as an identifier in module code first.
    "Unexpected token" => match let_before_assign(text, s) {
      Some(k) => at(k, ReservedLet),
      None => at(s, Unexpected),
    },
    // Inside a number: a digit outside its radix, a bad separator or suffix, no exponent digits.
    m if m.starts_with("Invalid Character `") || m == "Invalid characters after number" => {
      let p = s as usize;
      let start = number_start(text, p);
      if let Some(k) = number_error(text, start) {
        return at(k, Other);
      }
      // `1n2`: Babel ends the number at the suffix and reads another.
      (m == "Invalid characters after number"
        && text[p..].starts_with(|c: char| c.is_ascii_digit()))
      .then(|| at(s, Unterminated))?
    },
    // `if (x) let y = 1;`: `let` in a single-statement context, else a missing semicolon.
    "Expected a semicolon or an implicit semicolon after a statement, but found none" => {
      let end = skip_ws_back(text, s as usize);
      let word = text[..end]
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .map_or(0, |i| i + 1);
      let before = &text[..skip_ws_back(text, word)];
      let single = before.ends_with(')')
        || ["else", "do"].iter().any(|k| {
          before.ends_with(k)
            && !before[..before.len() - k.len()]
              .ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        });
      if &text[word..end] == "let" && single {
        at(word as u32, Other)
      } else {
        at(s, Unterminated)
      }
    },
    "Unterminated string" if text.as_bytes().get(s as usize) == Some(&b'`') => {
      at(s + 1, Unterminated)
    },
    "Unterminated string" => at(s, Unterminated),
    m if m.starts_with("Flag ")
      && m.ends_with(" is mentioned twice in regular expression literal") =>
    {
      // Babel points just past the regex.
      let k = e as usize
        + text[e as usize..]
          .find(|c: char| !c.is_ascii_alphabetic())
          .unwrap_or(text.len() - e as usize);
      at(k as u32, Other)
    },
    m if m.starts_with("Identifier `") && m.ends_with("` has already been declared") => {
      let name = quoted(m, '`', '`')?;
      let last_end = (d.labels.last()?.offset() + d.labels.last()?.len()) as usize;
      if name == "__proto__" && text[last_end..].trim_start().starts_with(':') {
        return at(last, Proto);
      }
      if name.starts_with('#') {
        return at(last, Other);
      }
      let found = program.map(|p| find(p, last));
      if found.as_ref().is_some_and(|f| f.param) {
        return at(last, ArgumentClash);
      }
      // oxc's TypeScript rules reject a repeated class member. Babel does not.
      if found.is_some_and(|f| f.member) {
        return None;
      }
      if [s, last]
        .iter()
        .any(|&k| text[..skip_ws_back(text, k as usize)].ends_with("enum"))
      {
        return at(last, RedeclaredEnum);
      }
      // A parameter redeclared in the function body: Babel points at the parameter.
      at(
        if program.is_some_and(|p| find(p, s).param) {
          s
        } else {
          last
        },
        Redeclared,
      )
    },
    m if m.starts_with("Label `") && m.ends_with("` has already been declared") => at(last, Other),
    m if m.starts_with("The keyword '") && m.ends_with("' is reserved") => {
      let word = quoted(m, '\'', '\'')?;
      let kind = match word {
        "let" => ReservedLet,
        "implements" | "interface" | "package" | "private" | "protected" | "public" | "static"
        | "yield" => Reserved,
        _ => Other,
      };
      at(s, kind)
    },
    m if m.starts_with("Export '") && m.ends_with("' is not defined") => at(s, ExportUndefined),
    m if m.starts_with("Duplicated export '") => at(last, DuplicateExport),
    m if m.starts_with("Expected `") && m.contains("` but found `") => {
      // `class A { constructor = 1 }`: Babel points at the key.
      let key = skip_ws_back(text, s as usize);
      if m.starts_with("Expected `(`")
        && text[s as usize..].starts_with('=')
        && text[..key].ends_with("constructor")
      {
        return at((key - "constructor".len()) as u32, Other);
      }
      at(s, Other)
    },
    m if m.starts_with("Private field '")
      && m.ends_with("' must be declared in an enclosing class") =>
    {
      at(s, Other)
    },
    _ => None,
  }
}

fn accessor_start(text: &str, params: u32, kw: &str) -> Option<u32> {
  let k = keyword_before(text, params, kw)?;
  let before = skip_ws_back(text, k as usize);
  Some(if text[..before].ends_with("static") {
    (before - "static".len()) as u32
  } else {
    k
  })
}

/// Finds whether `at` is in a parameter or starts a member key, and its innermost function.
#[derive(Default)]
struct Finder {
  at: u32,
  param: bool,
  member: bool,
  fn_start: Option<u32>,
}

impl<'a> Visit<'a> for Finder {
  fn visit_class_element(&mut self, it: &ClassElement<'a>) {
    let key = match it {
      ClassElement::MethodDefinition(m) => Some(&m.key),
      ClassElement::PropertyDefinition(p) => Some(&p.key),
      _ => None,
    };
    self.member |= key.is_some_and(|k| k.span().start == self.at);
    walk::walk_class_element(self, it);
  }
  fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
    let s = it.pattern.span();
    self.param |= s.start <= self.at && self.at < s.end;
    walk::walk_formal_parameter(self, it);
  }
  fn visit_formal_parameter_rest(&mut self, it: &FormalParameterRest<'a>) {
    let s = it.rest.argument.span();
    self.param |= s.start <= self.at && self.at < s.end;
    walk::walk_formal_parameter_rest(self, it);
  }
  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    self.note(it.span);
    walk::walk_function(self, it, flags);
  }
  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    self.note(it.span);
    walk::walk_arrow_function_expression(self, it);
  }
}

impl Finder {
  fn note(&mut self, s: oxc_span::Span) {
    // The innermost function wins: later visits are nested.
    if s.start <= self.at && self.at < s.end {
      self.fn_start = Some(s.start);
    }
  }
}

fn find(program: &Program<'_>, at: u32) -> Finder {
  let mut f = Finder {
    at,
    ..Default::default()
  };
  f.visit_program(program);
  f
}

fn enclosing_function_start(program: &Program<'_>, at: u32) -> Option<u32> {
  find(program, at).fn_start
}

fn word_count(text: &str, word: &str) -> usize {
  let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80;
  let b = text.as_bytes();
  text
    .match_indices(word)
    .filter(|(i, _)| {
      (*i == 0 || !ident(b[i - 1])) && b.get(i + word.len()).is_none_or(|&c| !ident(c))
    })
    .count()
}

/// The early error for a Flow parser error at `at`, when Babel raises one. Keeps Flow's message.
pub(crate) fn from_flow_error(msg: &str, at: u32, text: &str) -> Option<Early> {
  let early = |at: u32, kind: Kind| Early::new(msg, at, kind);
  if let Some(name) = msg
    .strip_prefix("Duplicate export for `")
    .and_then(|r| r.strip_suffix('`'))
  {
    return if name == "default" {
      early(keyword_before(text, at, "export")?, Kind::DefaultExport)
    } else {
      early(at, Kind::DuplicateExport)
    };
  }
  match msg {
    // Flow's lexer rejects a malformed number as a whole.
    "Unexpected token ILLEGAL" => early(number_error(text, at as usize)?, Kind::Other),
    "Classes may only have one constructor" => early(at, Kind::DuplicateConstructor),
    // Flow points at the name, Babel just past it.
    "Const must be initialized" => {
      let n =
        text[at as usize..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'));
      early(
        n.map_or(text.len(), |n| at as usize + n) as u32,
        Kind::Other,
      )
    },
    "Classes may not have fields named `constructor`." | "Invalid left-hand side in assignment" => {
      early(at, Kind::Other)
    },
    "Unexpected token `.`"
      if text[at as usize..].starts_with(".target")
        && text[..skip_ws_back(text, at as usize)].ends_with("new") =>
    {
      early((skip_ws_back(text, at as usize) - 3) as u32, Kind::Other)
    },
    _ if msg.starts_with("Unexpected token `")
      && msg.ends_with('`')
      && !msg.contains(", expected") =>
    {
      early(at, Kind::Unexpected)
    },
    _ => None,
  }
}

/// Early errors Babel raises that oxc's checker does not (strict `'\8'` and `08`, ...).
fn extra(program: &Program<'_>, ts: bool) -> Vec<Early> {
  let text = program.source_text;
  let b = text.as_bytes();
  let class = memchr::memmem::find_iter(b, b"class").any(|i| {
    b.get(i + 5)
      .is_some_and(|c| c.is_ascii_whitespace() || *c == b'{')
  });
  // A `0` that starts a number and has a digit after it. memchr jumps between the `0`s.
  let zero = b.len() > 2
    && memchr::memchr_iter(b'0', &b[1..b.len() - 1]).any(|k| {
      let i = k + 1;
      b[i + 1].is_ascii_digit() && !(b[i - 1].is_ascii_alphanumeric() || b"_$.".contains(&b[i - 1]))
    });
  if !class && !zero && !text.contains("\\8") && !text.contains("\\9") {
    return vec![];
  }
  struct V<'t> {
    text: &'t str,
    ts: bool,
    out: Vec<Early>,
  }
  impl<'a> Visit<'a> for V<'_> {
    fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
      let Some(raw) = it.raw else { return };
      let b = raw.as_bytes();
      let mut i = 0;
      while i + 1 < b.len() {
        if b[i] == b'\\' && matches!(b[i + 1], b'8' | b'9') {
          self.out.extend(Early::new(
            "\\8 and \\9 are not allowed in strict mode",
            it.span.start + i as u32 + 1,
            Kind::Strict,
          ));
          return;
        }
        i += if b[i] == b'\\' { 2 } else { 1 };
      }
    }
    fn visit_numeric_literal(&mut self, it: &NumericLiteral<'a>) {
      if it
        .raw
        .is_some_and(|r| r.len() > 1 && r.starts_with('0') && r.as_bytes()[1].is_ascii_digit())
      {
        self.out.extend(Early::new(
          "Decimals with leading zeros are not allowed in strict mode",
          it.span.start,
          Kind::Strict,
        ));
      }
    }
    fn visit_declaration(&mut self, it: &Declaration<'a>) {
      // `class {}` as a statement: only `export default` may leave the name out.
      if let Declaration::ClassDeclaration(c) = it
        && c.id.is_none()
        && !c.declare
      {
        let start = c.span.start as usize;
        let k = self.text[start..]
          .find("class")
          .map_or(start, |k| skip_ws(self.text, start + k + 5));
        self.out.extend(Early::new(
          "A class name is required",
          k as u32,
          Kind::Other,
        ));
      }
      walk::walk_declaration(self, it);
    }
    fn visit_class(&mut self, it: &Class<'a>) {
      let mut seen: Vec<(&str, MethodDefinitionKind, bool)> = vec![];
      for e in it.body.body.iter().filter(|_| self.ts) {
        let ClassElement::MethodDefinition(m) = e else {
          continue;
        };
        let PropertyKey::PrivateIdentifier(id) = &m.key else {
          continue;
        };
        let pair = |k| {
          matches!(
            (k, m.kind),
            (MethodDefinitionKind::Get, MethodDefinitionKind::Set)
              | (MethodDefinitionKind::Set, MethodDefinitionKind::Get)
          )
        };
        if seen
          .iter()
          .any(|&(n, k, st)| n == id.name.as_str() && pair(k) && st != m.r#static)
        {
          self.out.extend(Early::new(
            "Duplicate private name",
            id.span.start,
            Kind::Other,
          ));
        }
        seen.push((id.name.as_str(), m.kind, m.r#static));
      }
      walk::walk_class(self, it);
    }
  }
  let mut v = V {
    text,
    ts,
    out: vec![],
  };
  v.visit_program(program);
  v.out
}

/// Errors oxc leaves to TypeScript that Babel's TS plugin raises.
fn ts_checks(program: &Program<'_>, semantic: &oxc_semantic::Semantic<'_>, out: &mut Vec<Early>) {
  use oxc_syntax::symbol::SymbolFlags as F;
  let scoping = semantic.scoping();
  // Names declared without a value (overloads, `declare`, `import x = require()`) never clash.
  let mut ambient: Option<Vec<u32>> = None;
  for id in scoping.symbol_ids() {
    let decls = scoping.symbol_redeclarations(id);
    if decls.is_empty() {
      continue;
    }
    let ambient = ambient.get_or_insert_with(|| {
      #[derive(Default)]
      struct A(Vec<u32>, u32);
      impl A {
        fn inside(&mut self, yes: bool, walk: impl FnOnce(&mut Self)) {
          self.1 += u32::from(yes);
          walk(self);
          self.1 -= u32::from(yes);
        }
      }
      impl<'a> Visit<'a> for A {
        fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
          if self.1 > 0 {
            self.0.push(it.span.start);
          }
        }
        fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
          self.inside(it.body.is_none() || it.declare, |a| {
            walk::walk_function(a, it, flags)
          });
        }
        fn visit_class(&mut self, it: &Class<'a>) {
          self.inside(it.declare, |a| walk::walk_class(a, it));
        }
        fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
          self.inside(it.declare, |a| walk::walk_variable_declaration(a, it));
        }
        fn visit_ts_namespace_declaration(&mut self, it: &TSNamespaceDeclaration<'a>) {
          self.inside(it.declare, |a| walk::walk_ts_namespace_declaration(a, it));
        }
        fn visit_ts_external_module_declaration(&mut self, it: &TSExternalModuleDeclaration<'a>) {
          self.inside(true, |a| walk::walk_ts_external_module_declaration(a, it));
        }
        fn visit_ts_global_declaration(&mut self, it: &TSGlobalDeclaration<'a>) {
          self.inside(true, |a| walk::walk_ts_global_declaration(a, it));
        }
        fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
          self.inside(true, |a| walk::walk_ts_import_equals_declaration(a, it));
        }
      }
      let mut a = A::default();
      a.visit_program(program);
      a.0
    });
    let flags = scoping.scope_flags(scoping.symbol_scope_id(id));
    // At the top of a function body (or a script) functions are var-like.
    let var_like = flags.is_function() || (flags.is_top() && !program.source_type.is_module());
    let kind = |i: usize| {
      let r = &decls[i];
      if ambient.contains(&r.span.start) {
        None
      } else if r
        .flags
        .intersects(F::Import | F::BlockScopedVariable | F::Class)
      {
        Some(false)
      } else if r.flags.contains(F::Function) {
        Some(true)
      } else {
        None
      }
    };
    let clash = |i: usize, j: usize| match (kind(i), kind(j)) {
      (Some(true), Some(true)) => !var_like,
      (Some(_), Some(_)) => true,
      _ => false,
    };
    if let Some(i) = (1..decls.len()).find(|&i| (0..i).any(|j| clash(i, j))) {
      let msg = format!(
        "Identifier `{}` has already been declared",
        scoping.symbol_name(id)
      );
      out.extend(Early::new(&msg, decls[i].span.start, Kind::Redeclared));
    }
  }
  let root = scoping.root_scope_id();
  for stmt in &program.body {
    let Statement::ExportNamedDeclaration(e) = stmt else {
      continue;
    };
    if e.export_kind.is_type() {
      continue;
    }
    for s in &e.specifiers {
      let name = s.local.name();
      if !s.export_kind.is_type() && scoping.get_binding(root, name.as_str().into()).is_none() {
        out.extend(Early::new(
          &format!("Export '{name}' is not defined"),
          s.local.span().start,
          Kind::ExportUndefined,
        ));
      }
    }
  }
}

/// A cheap walk that says whether oxc's semantic checker may raise an error `locate` keeps.
/// It may say yes for valid code, never no for code with such an error.
fn gate(program: &Program<'_>) -> bool {
  let mut g = Gate {
    module: program.source_type.is_module(),
    ..Gate::default()
  };
  g.push(true);
  g.visit_program(program);
  g.hit
    || g
      .exports
      .iter()
      .any(|e| !g.names.has(e, 0, u8::MAX) && !g.vars.has(e, 0, LEX))
}

const LEX: u8 = 1;
const TYPE: u8 = 2;
const PARAM: u8 = 4;

/// Tracks visible bindings in declaration order across nested scopes.
#[derive(Default)]
struct OpenBindings<'a> {
  stack: Vec<(&'a str, u8)>,
  // Large scopes link each shadow to its previous binding, including bindings of another kind.
  last: HashMap<&'a str, usize>,
  prev: Vec<usize>,
}

impl<'a> OpenBindings<'a> {
  fn len(&self) -> usize {
    self.stack.len()
  }

  fn has(&self, name: &str, start: usize, mask: u8) -> bool {
    if self.prev.is_empty() {
      return self.stack[start..]
        .iter()
        .any(|&(n, k)| k & mask != 0 && n == name);
    }
    let Some(mut i) = self.last.get(name).copied() else {
      return false;
    };
    while i != usize::MAX && i >= start {
      if self.stack[i].1 & mask != 0 {
        return true;
      }
      i = self.prev[i];
    }
    false
  }

  fn push(&mut self, name: &'a str, kind: u8) {
    self.stack.push((name, kind));
    if !self.prev.is_empty() || self.stack.len() >= 32 {
      for i in self.prev.len()..self.stack.len() {
        self
          .prev
          .push(self.last.insert(self.stack[i].0, i).unwrap_or(usize::MAX));
      }
    }
  }

  fn truncate(&mut self, len: usize) {
    while self.prev.len() > len {
      let prev = self.prev.pop().unwrap();
      let name = self.stack[self.prev.len()].0;
      if prev == usize::MAX {
        self.last.remove(name);
      } else {
        self.last.insert(name, prev);
      }
    }
    self.stack.truncate(len);
  }
}

#[derive(Default)]
struct Gate<'a> {
  hit: bool,
  module: bool,
  /// Names declared in the open scopes, innermost last: (name, LEX | TYPE | PARAM).
  names: OpenBindings<'a>,
  /// `var` names (and var-like functions) of the open functions.
  vars: OpenBindings<'a>,
  /// Open scopes as (names start, vars start, is a function or module scope).
  scopes: Vec<(usize, usize, bool)>,
  loops: u32,
  breakable: u32,
  fn_depth: u32,
  class_depth: u32,
  /// `super()` and `super.x` allowed here; `pending` is what the next function gets.
  super_call: bool,
  super_prop: bool,
  pending: Option<(bool, bool)>,
  derived: Vec<bool>,
  privates: Vec<&'a str>,
  exports: Vec<&'a str>,
}

impl<'a> Gate<'a> {
  fn push(&mut self, func: bool) {
    let vars = if func {
      self.vars.len()
    } else {
      self.scopes.last().map_or(0, |s| s.1)
    };
    self.scopes.push((self.names.len(), vars, func));
  }
  fn pop(&mut self) {
    let (names, vars, func) = self.scopes.pop().unwrap();
    self.names.truncate(names);
    if func {
      self.vars.truncate(vars);
    }
  }
  fn func_start(&self) -> usize {
    self.scopes.iter().rev().find(|s| s.2).map_or(0, |s| s.0)
  }
  fn declare(&mut self, name: &'a str, kind: u8) {
    let &(start, vars, _) = self.scopes.last().unwrap();
    let conflicts = if kind & (LEX | PARAM) != 0 {
      kind | LEX | PARAM
    } else {
      kind
    };
    if self.names.has(name, start, conflicts) || (kind & LEX != 0 && self.vars.has(name, vars, LEX))
    {
      self.hit = true;
    }
    self.names.push(name, kind);
  }
  fn declare_var(&mut self, name: &'a str) {
    let start = self.func_start();
    if self.names.has(name, start, LEX) {
      self.hit = true;
    }
    self.vars.push(name, LEX);
  }
  fn bind(&mut self, p: &BindingPattern<'a>, kind: Option<u8>) {
    match p {
      BindingPattern::BindingIdentifier(id) => match kind {
        Some(k) => self.declare(id.name.as_str(), k),
        None => self.declare_var(id.name.as_str()),
      },
      BindingPattern::ObjectPattern(o) => {
        for prop in &o.properties {
          self.bind(&prop.value, kind);
        }
        if let Some(r) = &o.rest {
          self.bind(&r.argument, kind);
        }
      },
      BindingPattern::ArrayPattern(a) => {
        for e in a.elements.iter().flatten() {
          self.bind(e, kind);
        }
        if let Some(r) = &a.rest {
          self.bind(&r.argument, kind);
        }
      },
      BindingPattern::AssignmentPattern(a) => self.bind(&a.left, kind),
    }
  }
  /// Walks a loop: a function declaration as its body is an error.
  fn in_loop(&mut self, body: &Statement<'a>, walk: impl FnOnce(&mut Self)) {
    self.hit |= matches!(body, Statement::FunctionDeclaration(_));
    self.loops += 1;
    self.breakable += 1;
    self.push(false);
    walk(self);
    self.pop();
    self.loops -= 1;
    self.breakable -= 1;
  }
}

fn reserved(name: &str) -> bool {
  matches!(
    name,
    "await"
      | "implements"
      | "interface"
      | "let"
      | "package"
      | "private"
      | "protected"
      | "public"
      | "static"
      | "yield"
      | "eval"
  )
}

impl<'a> Visit<'a> for Gate<'a> {
  fn visit_statement(&mut self, it: &Statement<'a>) {
    if !self.hit {
      walk::walk_statement(self, it);
    }
  }
  fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
    self.push(false);
    walk::walk_block_statement(self, it);
    self.pop();
  }
  fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
    let kind = (it.kind != VariableDeclarationKind::Var).then_some(LEX);
    for d in &it.declarations {
      self.bind(&d.id, kind);
    }
    walk::walk_variable_declaration(self, it);
  }
  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    if it.is_declaration()
      && let Some(id) = &it.id
    {
      let name = id.name.as_str();
      let at_top = self.scopes.last().is_some_and(|s| s.2);
      if at_top && !(self.fn_depth == 0 && self.module) {
        self.declare_var(name);
      } else {
        self.declare(name, LEX);
        if !at_top {
          self.vars.push(name, LEX);
        }
      }
    }
    let saved = (self.loops, self.breakable, self.super_call, self.super_prop);
    (self.super_call, self.super_prop) = self.pending.take().unwrap_or((false, false));
    (self.loops, self.breakable) = (0, 0);
    self.fn_depth += 1;
    self.push(true);
    for p in &it.params.items {
      self.bind(&p.pattern, Some(PARAM));
    }
    if let Some(r) = &it.params.rest {
      self.bind(&r.rest.argument, Some(PARAM));
    }
    walk::walk_function(self, it, flags);
    self.pop();
    self.fn_depth -= 1;
    (self.loops, self.breakable, self.super_call, self.super_prop) = saved;
  }
  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    let saved = (self.loops, self.breakable);
    (self.loops, self.breakable) = (0, 0);
    self.fn_depth += 1;
    self.push(true);
    for p in &it.params.items {
      self.bind(&p.pattern, Some(PARAM));
    }
    if let Some(r) = &it.params.rest {
      self.bind(&r.rest.argument, Some(PARAM));
    }
    walk::walk_arrow_function_expression(self, it);
    self.pop();
    self.fn_depth -= 1;
    (self.loops, self.breakable) = saved;
  }
  fn visit_directive(&mut self, it: &Directive<'a>) {
    self.hit |= self.fn_depth > 0 && it.directive.as_str() == "use strict";
    self.visit_string_literal(&it.expression);
  }
  fn visit_class(&mut self, it: &Class<'a>) {
    if it.is_declaration()
      && let Some(id) = &it.id
    {
      self.declare(id.name.as_str(), LEX | TYPE);
    }
    let privates = self.privates.len();
    let mut constructors = 0;
    for e in &it.body.body {
      let key = match e {
        ClassElement::MethodDefinition(m) => {
          constructors += u32::from(m.kind == MethodDefinitionKind::Constructor);
          &m.key
        },
        ClassElement::PropertyDefinition(p) => &p.key,
        ClassElement::AccessorProperty(p) => &p.key,
        _ => continue,
      };
      if let PropertyKey::PrivateIdentifier(p) = key {
        let name = p.name.as_str();
        self.hit |= self.privates[privates..].contains(&name);
        self.privates.push(name);
      }
    }
    self.hit |= constructors > 1;
    self.derived.push(it.heritage.is_some());
    self.class_depth += 1;
    walk::walk_class(self, it);
    self.class_depth -= 1;
    self.derived.pop();
    self.privates.truncate(privates);
  }
  fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
    if !it.computed && it.decorators.is_empty() {
      let ctor = it.kind == MethodDefinitionKind::Constructor;
      self.pending = Some((ctor && self.derived.last() == Some(&true), true));
    }
    walk::walk_method_definition(self, it);
  }
  fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
    self.hit |= !it.computed && it.key.static_name().is_some_and(|n| n == "__proto__");
    if !it.computed && (it.method || it.kind != PropertyKind::Init) {
      self.pending = Some((false, true));
    }
    walk::walk_object_property(self, it);
  }
  fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
    let saved = (self.super_call, self.super_prop);
    (self.super_call, self.super_prop) = (false, true);
    walk::walk_property_definition(self, it);
    (self.super_call, self.super_prop) = saved;
  }
  fn visit_static_block(&mut self, it: &StaticBlock<'a>) {
    let saved = (self.loops, self.breakable, self.super_call, self.super_prop);
    (self.loops, self.breakable, self.super_call, self.super_prop) = (0, 0, false, true);
    self.push(true);
    walk::walk_static_block(self, it);
    self.pop();
    (self.loops, self.breakable, self.super_call, self.super_prop) = saved;
  }
  fn visit_super(&mut self, _: &Super) {
    self.hit |= !self.super_prop;
  }
  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    self.hit |= matches!(it.callee, Expression::Super(_)) && !self.super_call;
    walk::walk_call_expression(self, it);
  }
  fn visit_private_identifier(&mut self, it: &PrivateIdentifier<'a>) {
    self.hit |= !self.privates.contains(&it.name.as_str());
  }
  fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
    self.push(false);
    if let Some(p) = &it.param {
      self.bind(&p.pattern, Some(LEX));
      self.visit_catch_parameter(p);
    }
    for s in &it.body.body {
      self.visit_statement(s);
    }
    self.pop();
  }
  fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
    self.breakable += 1;
    self.push(false);
    walk::walk_switch_statement(self, it);
    self.pop();
    self.breakable -= 1;
  }
  fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
    self.in_loop(&it.body, |g| walk::walk_for_statement(g, it));
  }
  fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
    self.hit |= matches!(&it.left, ForStatementLeft::VariableDeclaration(d) if d.declarations.iter().any(|d| d.init.is_some()));
    self.in_loop(&it.body, |g| walk::walk_for_in_statement(g, it));
  }
  fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
    self.hit |= matches!(&it.left, ForStatementLeft::VariableDeclaration(d) if d.declarations.iter().any(|d| d.init.is_some()));
    self.in_loop(&it.body, |g| walk::walk_for_of_statement(g, it));
  }
  fn visit_while_statement(&mut self, it: &WhileStatement<'a>) {
    self.in_loop(&it.body, |g| walk::walk_while_statement(g, it));
  }
  fn visit_do_while_statement(&mut self, it: &DoWhileStatement<'a>) {
    self.in_loop(&it.body, |g| walk::walk_do_while_statement(g, it));
  }
  fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
    self.hit |= matches!(it.consequent, Statement::FunctionDeclaration(_))
      || matches!(it.alternate, Some(Statement::FunctionDeclaration(_)));
    walk::walk_if_statement(self, it);
  }
  fn visit_break_statement(&mut self, it: &BreakStatement<'a>) {
    self.hit |= it.label.is_some() || self.breakable == 0;
  }
  fn visit_continue_statement(&mut self, it: &ContinueStatement<'a>) {
    self.hit |= it.label.is_some() || self.loops == 0;
  }
  fn visit_labeled_statement(&mut self, _: &LabeledStatement<'a>) {
    self.hit = true;
  }
  fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
    self.hit = true;
  }
  fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
    self.hit |= it.operator == UnaryOperator::Delete
      && !matches!(
        it.argument.without_parentheses(),
        Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_)
      );
    walk::walk_unary_expression(self, it);
  }
  fn visit_numeric_literal(&mut self, it: &NumericLiteral<'a>) {
    self.hit |= it
      .raw
      .is_some_and(|r| r.len() > 1 && r.starts_with('0') && r.as_bytes()[1].is_ascii_digit());
  }
  fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
    let Some(raw) = it.raw else { return };
    let b = raw.as_bytes();
    let mut i = memchr::memchr(b'\\', b).unwrap_or(b.len());
    while i + 1 < b.len() {
      if b[i] == b'\\' {
        let d = b[i + 1];
        if d.is_ascii_digit() && (d != b'0' || b.get(i + 2).is_some_and(u8::is_ascii_digit)) {
          self.hit = true;
          return;
        }
        i += 2;
      } else {
        i += 1;
      }
    }
  }
  fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
    self.hit |= reserved(&it.name) || it.name == "arguments";
  }
  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    self.hit |= reserved(&it.name) || (it.name == "arguments" && self.class_depth > 0);
  }
  fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
    self.hit |= matches!(it, SimpleAssignmentTarget::AssignmentTargetIdentifier(id) if id.name == "arguments");
    walk::walk_simple_assignment_target(self, it);
  }
  fn visit_assignment_target_property_identifier(
    &mut self,
    it: &AssignmentTargetPropertyIdentifier<'a>,
  ) {
    self.hit |= it.binding.name == "arguments";
    walk::walk_assignment_target_property_identifier(self, it);
  }
  fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
    for s in it.specifiers.iter().flatten() {
      let (local, ty) = match s {
        ImportDeclarationSpecifier::ImportSpecifier(s) => (&s.local, s.import_kind.is_type()),
        ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => (&s.local, false),
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => (&s.local, false),
      };
      let kind = if ty || it.import_kind.is_type() {
        TYPE
      } else {
        LEX | TYPE
      };
      self.declare(local.name.as_str(), kind);
    }
    walk::walk_import_declaration(self, it);
  }
  fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
    if !it.export_kind.is_type() {
      for s in it.specifiers.iter().filter(|s| !s.export_kind.is_type()) {
        if let ModuleExportName::IdentifierReference(r) = &s.local {
          self.exports.push(r.name.as_str());
        } else {
          self.hit = true;
        }
      }
    }
    walk::walk_export_named_declaration(self, it);
  }
  fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
    self.declare(it.id.name.as_str(), TYPE);
    walk::walk_ts_type_alias_declaration(self, it);
  }
  fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
    self.declare(it.id.name.as_str(), TYPE);
    walk::walk_ts_interface_declaration(self, it);
  }
  fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
    self.declare(it.id.name.as_str(), LEX | TYPE);
    walk::walk_ts_enum_declaration(self, it);
  }
  fn visit_ts_namespace_declaration(&mut self, it: &TSNamespaceDeclaration<'a>) {
    self.declare(it.id.name.as_str(), LEX | TYPE);
    walk::walk_ts_namespace_declaration(self, it);
  }
  fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
    self.declare(it.id.name.as_str(), LEX | TYPE);
    walk::walk_ts_import_equals_declaration(self, it);
  }
  fn visit_ts_module_block(&mut self, it: &TSModuleBlock<'a>) {
    self.fn_depth += 1;
    self.push(true);
    walk::walk_ts_module_block(self, it);
    self.pop();
    self.fn_depth -= 1;
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn popping_an_indexed_scope_restores_outer_bindings_and_their_kinds() {
    let mut names = OpenBindings::default();
    names.push("x", LEX);
    for _ in 0..40 {
      names.push("other", PARAM);
    }
    let start = names.len();
    names.push("x", TYPE);
    assert!(names.has("x", 0, LEX));
    assert!(!names.has("x", start, LEX));
    assert!(names.has("x", start, TYPE));
    names.truncate(start);
    assert!(!names.has("x", 0, TYPE));
    assert!(names.has("x", 0, LEX));
    names.truncate(0);
    assert!(!names.has("x", 0, LEX));
    assert!(!names.has("other", 0, PARAM));
  }
}
