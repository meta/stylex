//! Flow input for the oxc front end.
//!
//! oxc does not parse Flow. A Flow file is parsed with Flow's own parser
//! (`flow_parser`, vendored in `crates/flow-parser`), and the Flow-only syntax
//! it finds is replaced with spaces. The result is JavaScript of the same byte
//! length in which every other byte, line breaks and comments included, stays
//! at its offset, so oxc's spans index the original text. The emitter splices
//! edits into the original text, so the output keeps every type annotation.
//!
//! Most Flow syntax is only blanked. A few constructs are not types and are
//! rewritten in place into JavaScript of the same length that oxc reads with
//! the same bindings:
//!
//! - `enum E {A = 'a', B}` becomes `let  E=[    'a',  ]`: the name is bound
//!   where Flow binds it, and each initializer stays at its offset. The
//!   lowering turns it back into the enum the SWC Flow parser produces (see
//!   [`FlowFacts::enums`]).
//! - `component C(a: T, 'b' as b) renders R {...}` becomes
//!   `function  C(a   ,          b)           {...}`. Each prop is bound as a
//!   parameter.
//! - `hook useX(...) {...}` becomes `function useX(...) {...}`. This is the
//!   one rewrite that is longer than the original, so the text carries an
//!   [`OffsetMap`] back to the original offsets.
//! - `import type` and `import typeof` lose their keyword; the lowering marks
//!   the declaration or specifier type-only (see [`FlowFacts`]).
//!
//! What cannot be rewritten (Flow `match`, records, and a few TypeScript
//! constructs Flow's parser accepts) is reported as [`FlowError::Unsupported`].

use std::convert::Infallible;
use std::ops::Range;

use flow_parser::ast;
use flow_parser::ast_visitor::{self, AstVisitor, TypeParamsContext};
use flow_parser::loc::Loc;

/// Flow input rewritten as JavaScript for oxc.
#[derive(Debug, Clone)]
pub struct FlowSource {
  /// The JavaScript text oxc parses.
  pub text: String,
  /// Maps offsets in `text` back to the original text. `None` when every
  /// byte kept its offset (no hook declarations).
  pub map: Option<OffsetMap>,
  /// What the rewrite removed that the IR still records.
  pub facts: FlowFacts,
}

/// Flow-only facts the JavaScript text does not carry. Offsets are in the
/// original text.
#[derive(Debug, Default, Clone)]
pub struct FlowFacts {
  /// Start offsets of `import type` and `import typeof` declarations.
  pub type_only_imports: Vec<u32>,
  /// The names Flow types read as values (`typeof x`, and `a` in
  /// `typeof a.b`), decoded. The types are blanked or opaque, so the
  /// declarations these name are otherwise unreferenced.
  pub type_value_names: Vec<String>,
  /// The `hook` keywords rewritten to `function`. The AST's function
  /// declaration renders a hook as Babel prints it, so a reprint keeps it.
  pub hook_keywords: Vec<Range<u32>>,
  /// `this` parameters: the `(` of their function's parameter list, the
  /// blanked text (`this: T` and its comma) and the annotation from its colon.
  pub this_params: Vec<(u32, Range<u32>, Range<u32>)>,
  /// Specifiers written `type x` or `typeof x`: the start of the local name
  /// as oxc sees it, the start of the keyword, and whether it is `typeof`.
  pub type_only_specifiers: Vec<TypeOnlySpecifier>,
  /// Enum declarations, rewritten as `let` declarations.
  pub enums: Vec<EnumFact>,
  /// Bindings followed by a blanked annotation or `?` (`x: T`, `{a}?: T`):
  /// the binding's range and the end of the annotation. SWC spans the
  /// binding pattern (other than a name) and every node that ends with it
  /// over the annotation.
  pub binding_suffixes: Vec<Suffix>,
  /// The same for other bindings (declarators, catch parameters). SWC spans
  /// the nodes that strictly contain them over the annotation, and a
  /// declarator without an initializer (see `declarator_end`).
  pub other_binding_suffixes: Vec<Suffix>,
  /// Expressions followed by a blanked cast (`x as T`, `x satisfies T`):
  /// the expression's range (with any parentheses) and the end of the cast.
  /// SWC spans every node that ends with the expression, other than the
  /// expression itself, over the cast.
  pub cast_suffixes: Vec<Suffix>,
  /// Nodes preceded by blanked syntax that SWC spans them over (type
  /// parameters before an arrow, a variance sigil before a class property):
  /// where the node starts in the JavaScript, and where SWC starts it.
  pub prefixes: Vec<(u32, u32)>,
  /// Names SWC spans over the blanked syntax after them: an arrow
  /// parameter's name with an annotation and a `?` or a default value
  /// (SWC reads arrow parameters as expressions first). Name range and the
  /// end SWC gives it.
  pub name_spans: Vec<(u32, u32, u32)>,
  /// Type syntax the lowering keeps in the IR as opaque types (a type
  /// reference named by the original text, see `lower::flow_types`), where
  /// the SWC Flow parser keeps a type: annotations on bindings.
  pub annotations: Vec<AnnotationFact>,
  /// Return annotations (with any `%checks`): the end of the parameter list
  /// and the annotation from its colon.
  pub returns: Vec<(u32, Range<u32>)>,
  /// Type parameters of functions and arrows (keyed by the start of the
  /// parameter list) and of classes (keyed by the class start): `<...>`.
  pub type_params: Vec<(u32, Range<u32>)>,
  /// Type arguments of calls, `new`, tagged templates and JSX elements:
  /// `<...>`, sorted by start.
  pub type_args: Vec<Range<u32>>,
  /// Casts: `x as T`, `x as const`, `x satisfies T`, `(x: T)`.
  pub casts: Vec<CastFact>,
  /// The `;`s left in blanked statements so the next statement does not
  /// continue the previous one, and where that previous statement ends.
  /// oxc ends the previous statement at the `;`; SWC ends it at its last
  /// token.
  pub semicolons: Vec<(u32, u32)>,
  /// Original ranges of `match` expressions (rewritten as arrays of arrows).
  /// The lowering makes them calls the core cannot evaluate.
  pub match_expressions: Vec<(u32, u32)>,
  /// Original ranges of the case bodies of `match` expressions and
  /// statements: the authored code a reprint may write inside a match.
  pub match_bodies: Vec<(u32, u32)>,
  /// Original ranges of `match` statements (rewritten as blocks). The
  /// lowering makes the argument's statement a `%match` call, so a printed
  /// copy fails to parse instead of running the blocks.
  pub match_statements: Vec<(u32, u32)>,
  /// Comments blanked with an arrow signature they would break (a line
  /// comment, or a block comment with a line break, between the parameters
  /// and `=>`): range and whether it is a block comment. The front end adds
  /// them to the file's comments, as SWC has them.
  pub hidden_comments: Vec<(u32, u32, bool)>,
  /// Whether the file has `import` or `export` declarations only types use
  /// (blanked), which make it a module.
  pub type_only_module_syntax: bool,
  /// `;` written before a string-literal statement that would otherwise
  /// become a directive once the statement before it is blanked. It stays
  /// an empty statement, so a printed copy keeps the string a statement.
  pub prologue_guards: Vec<u32>,
  /// Class property annotations, keyed by the start of the key.
  pub property_annotations: Vec<(u32, Range<u32>)>,
  /// Component declarations, rewritten as functions with one parameter per
  /// prop. The lowering gathers the props into one object pattern, as the
  /// SWC Flow parser does.
  pub components: Vec<ComponentFact>,
}

/// A binding's annotation or `?`.
#[derive(Debug, Clone)]
pub struct AnnotationFact {
  /// The binding as the JavaScript spans it.
  pub start: u32,
  pub end: u32,
  /// The annotation, from its colon.
  pub annotation: Option<Range<u32>>,
  pub optional: bool,
}

/// What a cast is written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastKind {
  /// `x as T`, and `(x: T)` (the SWC Flow parser reads both as `as`).
  As,
  AsConst,
  Satisfies,
}

/// A Flow cast.
#[derive(Debug, Clone)]
pub struct CastFact {
  /// The operand as the JavaScript spans it (with its parentheses).
  pub start: u32,
  pub end: u32,
  pub kind: CastKind,
  /// The type (or `const`).
  pub ty: Range<u32>,
  /// The end of the cast.
  pub cast_end: u32,
}

/// A Flow component declaration.
#[derive(Debug, Clone)]
pub struct ComponentFact {
  /// Start of the declaration (the `component` keyword).
  pub start: u32,
  /// End of the parameter list (after `)`).
  pub params_end: u32,
  /// The props, in order, without the rest prop.
  pub props: Vec<PropFact>,
}

/// A component prop: its name and how it was written.
#[derive(Debug, Clone)]
pub struct PropFact {
  /// The prop name: an identifier, or a string literal (quotes included).
  pub key: Range<u32>,
  pub key_is_string: bool,
  /// `name as local`: the local pattern is not the name.
  pub renamed: bool,
}

/// A node followed by blanked syntax.
#[derive(Debug, Clone, Copy)]
pub struct Suffix {
  pub start: u32,
  pub end: u32,
  /// The end of the blanked syntax.
  pub extended: u32,
}

impl FlowSource {
  /// Byte ranges of the original text that the rewrite blanked and that
  /// `flow_ast::apply` did not put back into the oxc AST (`restored`, what it
  /// returned): type declarations, enum
  /// representation types, component syntax, `this` parameters, class
  /// heritage types and the like. A printer that reprints an authored node
  /// from the AST loses them, so a caller must not reprint a node over one.
  pub fn unrestorable(&self, original: &str, restored: &[Range<u32>]) -> Vec<Range<u32>> {
    // Which original bytes the rewrite changed: those a length-changing
    // rewrite replaced (`map`), and elsewhere those that differ from the
    // aligned rewritten byte.
    let mut changed = vec![false; original.len()];
    let (orig, text) = (original.as_bytes(), self.text.as_bytes());
    let mut shift: i64 = 0;
    let mut from = 0usize;
    let edits: &[(u32, u32, u32, u32)] = self.map.as_ref().map_or(&[], |map| &map.edits);
    for &(new_start, new_len, old_start, old_len) in
      edits
        .iter()
        .chain(std::iter::once(&(u32::MAX, 0, original.len() as u32, 0)))
    {
      let until = (old_start as usize).min(original.len());
      if from < until {
        // Bytes whose aligned rewritten byte exists compare; the others
        // (before or past the rewritten text) count as changed.
        let lo = (-shift).clamp(from as i64, until as i64) as usize;
        let hi = (text.len() as i64 - shift).clamp(lo as i64, until as i64) as usize;
        changed[from..lo].fill(true);
        let aligned = &text[(lo as i64 + shift) as usize..(hi as i64 + shift) as usize];
        for ((flag, a), b) in changed[lo..hi].iter_mut().zip(&orig[lo..hi]).zip(aligned) {
          *flag = a != b;
        }
        changed[hi..until].fill(true);
      }
      if new_start == u32::MAX {
        break;
      }
      let end = ((old_start + old_len) as usize).min(original.len());
      for flag in &mut changed[until..end] {
        *flag = true;
      }
      from = end;
      shift = i64::from(new_start + new_len) - i64::from(old_start + old_len);
    }
    let mut sorted: Vec<Range<u32>> = restored.to_vec();
    sorted.sort_by_key(|range| (range.start, range.end));
    // Touching ranges merge (`?` then `: T`).
    let mut restorable: Vec<Range<u32>> = Vec::with_capacity(sorted.len());
    for range in sorted {
      match restorable.last_mut() {
        Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
        _ => restorable.push(range),
      }
    }
    // `restorable` is sorted and its ranges are apart, so the only one that
    // can cover a run is the first that ends at or after it; runs come in
    // order, so that index only moves forward.
    let mut next = 0;
    let mut out: Vec<Range<u32>> = Vec::new();
    let mut at = 0;
    let len = original.len();
    while at < len {
      let Some(offset) = changed[at..].iter().position(|&flag| flag) else {
        break;
      };
      let start = at + offset;
      at = changed[start..]
        .iter()
        .position(|&flag| !flag)
        .map_or(len, |offset| start + offset);
      let run = start as u32..at as u32;
      while restorable.get(next).is_some_and(|range| range.end < run.end) {
        next += 1;
      }
      let covered = restorable
        .get(next)
        .is_some_and(|range| range.start <= run.start);
      if !covered {
        out.push(run);
      }
    }
    out
  }
}

impl FlowFacts {
  /// The end SWC gives the name spanning `start..end`.
  pub fn name_end(&self, start: u32, end: u32) -> u32 {
    match self
      .name_spans
      .binary_search_by_key(&(start, end), |s| (s.0, s.1))
    {
      Ok(index) => self.name_spans[index].2,
      Err(_) => end,
    }
  }

  /// The end SWC gives a declarator without an initializer spanning
  /// `start..end`: after the binding's annotation, if it has one.
  pub fn declarator_end(&self, start: u32, end: u32) -> u32 {
    let from = self.other_binding_suffixes.partition_point(|s| s.end < end);
    self.other_binding_suffixes[from..]
      .iter()
      .take_while(|s| s.end == end)
      .filter(|s| s.start == start)
      .map(|s| s.extended)
      .max()
      .unwrap_or(end)
  }

  /// The annotation fact of the binding spanning `start..end`.
  pub fn annotation(&self, start: u32, end: u32) -> Option<&AnnotationFact> {
    let index = self
      .annotations
      .binary_search_by_key(&(start, end), |a| (a.start, a.end))
      .ok()?;
    Some(&self.annotations[index])
  }

  /// The entry keyed by `key` in a sorted keyed list.
  pub fn keyed(list: &[(u32, Range<u32>)], key: u32) -> Option<Range<u32>> {
    let index = list.binary_search_by_key(&key, |e| e.0).ok()?;
    Some(list[index].1.clone())
  }

  /// The component declaration starting at `start`, if any.
  pub fn component(&self, start: u32) -> Option<&ComponentFact> {
    let index = self
      .components
      .binary_search_by_key(&start, |c| c.start)
      .ok()?;
    Some(&self.components[index])
  }

  /// The span SWC gives a node the JavaScript spans `start..end`.
  pub fn adjust(&self, mut start: u32, mut end: u32) -> (u32, u32) {
    if let Some(semicolon) = end.checked_sub(1)
      && let Ok(index) = self.semicolons.binary_search_by_key(&semicolon, |s| s.0)
    {
      end = self.semicolons[index].1;
    }
    let original = (start, end);
    if let Ok(index) = self.prefixes.binary_search_by_key(&start, |p| p.0) {
      start = self.prefixes[index].1;
    }
    let from = self
      .binding_suffixes
      .partition_point(|s| s.end < original.1);
    for suffix in &self.binding_suffixes[from..] {
      if suffix.end != original.1 {
        break;
      }
      if original.0 <= suffix.start {
        end = end.max(suffix.extended);
      }
    }
    let from = self
      .other_binding_suffixes
      .partition_point(|s| s.end < original.1);
    for suffix in &self.other_binding_suffixes[from..] {
      if suffix.end != original.1 {
        break;
      }
      if original.0 <= suffix.start && original != (suffix.start, suffix.end) {
        end = end.max(suffix.extended);
      }
    }
    let from = self.cast_suffixes.partition_point(|s| s.end < original.1);
    for suffix in &self.cast_suffixes[from..] {
      if suffix.end != original.1 {
        break;
      }
      if original.0 <= suffix.start && original != (suffix.start, suffix.end) {
        end = end.max(suffix.extended);
      }
    }
    (start, end)
  }
}

#[derive(Debug, Clone, Copy)]
pub struct TypeOnlySpecifier {
  /// Start of the specifier as oxc parses it (after the keyword).
  pub start: u32,
  /// Start of the `type` or `typeof` keyword.
  pub keyword: u32,
  pub typeof_: bool,
}

/// A Flow enum declaration.
#[derive(Debug, Clone)]
pub struct EnumFact {
  /// The declaration, from `enum` to the closing brace.
  pub span: Range<u32>,
  pub id: Range<u32>,
  pub members: Vec<EnumMemberFact>,
}

#[derive(Debug, Clone)]
pub struct EnumMemberFact {
  /// The member, name to initializer.
  pub span: Range<u32>,
  pub id: Range<u32>,
  /// The initializer literal's span, if any.
  pub init: Option<Range<u32>>,
}

/// Maps offsets in rewritten text back to the original text.
#[derive(Debug, Clone)]
pub struct OffsetMap {
  /// Each rewrite that changed the length: its start in the rewritten text,
  /// its length there, its start in the original and its length there.
  pub(crate) edits: Vec<(u32, u32, u32, u32)>,
}

impl OffsetMap {
  /// The original offset of `offset` in the rewritten text. An offset inside
  /// a rewritten keyword maps into the original keyword, clamped to its end.
  pub fn original(&self, offset: u32) -> u32 {
    // The edits are in order and apart in the rewritten text (`finish`), so
    // only the last one starting at or before `offset` can hold it, and it
    // gives the shift after it.
    let after = self.edits.partition_point(|edit| edit.0 <= offset);
    let Some(&(new_start, new_len, old_start, old_len)) = after.checked_sub(1).map(|i| &self.edits[i])
    else {
      return offset;
    };
    if offset < new_start + new_len {
      return old_start + (offset - new_start).min(old_len);
    }
    let shift = i64::from(new_start + new_len) - i64::from(old_start + old_len);
    (i64::from(offset) - shift) as u32
  }
}

/// Why Flow input was not rewritten.
#[derive(Debug, Clone)]
pub enum FlowError {
  /// Flow's parser rejected the input: the first error and its byte range.
  Parse {
    message: String,
    start: u32,
    end: u32,
  },
  /// Valid Flow the rewrite does not handle: what it was and its range.
  Unsupported {
    what: &'static str,
    start: u32,
    end: u32,
  },
  /// Input Flow's parser accepts and Babel, reading Flow through Flow's
  /// hermes parser, rejects, with its message.
  Invalid {
    message: String,
    start: u32,
    end: u32,
  },
  /// The input nests too deeply for Flow's parser or the rewrite: where.
  TooDeep { at: u32 },
}

impl FlowError {
  pub fn message(&self) -> String {
    match self {
      FlowError::Parse { message, .. } => message.clone(),
      FlowError::Unsupported { what, .. } => {
        format!("Flow {what} is not supported by the oxc front end")
      },
      FlowError::Invalid { message, .. } => message.clone(),
      FlowError::TooDeep { .. } => "syntax nests too deeply for Flow's parser".to_owned(),
    }
  }

  pub fn range(&self) -> (u32, u32) {
    match self {
      FlowError::Parse { start, end, .. }
      | FlowError::Unsupported { start, end, .. }
      | FlowError::Invalid { start, end, .. } => (*start, *end),
      FlowError::TooDeep { at } => (*at, *at),
    }
  }
}

/// The parser options: the Flow grammar the SWC Flow parser accepts for
/// `.js` files (`all`, enums, components, decorators), plus pattern matching
/// so `match` is reported as unsupported rather than misparsed. Flow comment
/// types (`/*: T */`) stay comments, as in SWC and oxc. Comments are not
/// attached to nodes: the rewrite reads only `all_comments`.
fn parse_options() -> flow_parser::ParseOptions {
  flow_parser::ParseOptions {
    components: true,
    enums: true,
    pattern_matching: true,
    records: false,
    esproposal_decorators: true,
    types: true,
    ambiguous_types: true,
    enable_types_in_comments: false,
    use_strict: false,
    module_ref_prefix: None,
    ambient: false,
    allow_return_outside_function: false,
    oxc_type_feature_parser_rules: false,
    attach_comments: false,
  }
}

/// Byte offsets of line starts, with Flow's line breaks (`\n`, `\r\n`, `\r`,
/// U+2028, U+2029).
struct Lines {
  starts: Vec<u32>,
}

impl Lines {
  fn new(source: &str) -> Self {
    let bytes = source.as_bytes();
    let mut starts = Vec::with_capacity(bytes.len() / 32 + 1);
    starts.push(0);
    // Jumps from one byte that may start a line break to the next.
    let mut i = 0;
    while let Some(found) = memchr::memchr3(b'\n', b'\r', 0xE2, &bytes[i..]) {
      i += found;
      match bytes[i] {
        b'\n' => starts.push(i as u32 + 1),
        b'\r' => {
          if bytes.get(i + 1) == Some(&b'\n') {
            i += 1;
          }
          starts.push(i as u32 + 1);
        },
        0xE2
          if bytes.get(i + 1) == Some(&0x80) && matches!(bytes.get(i + 2), Some(0xA8 | 0xA9)) =>
        {
          i += 2;
          starts.push(i as u32 + 1);
        },
        _ => {},
      }
      i += 1;
    }
    Lines { starts }
  }

  /// `line` is 1-based; `column` counts bytes.
  fn offset(&self, line: i32, column: i32) -> u32 {
    if line <= 0 {
      return 0;
    }
    self.starts.get(line as usize - 1).copied().unwrap_or(0) + column.max(0) as u32
  }
}

/// [`to_javascript`], remembering the last text it read on this thread. The
/// compiler reads a file's text through it more than once (its parse, then
/// the emitter's and the code frame's reparses of the authored text), and
/// Flow's parser is most of the cost of each read.
pub fn to_javascript_cached(source: &str) -> Result<FlowSource, FlowError> {
  thread_local! {
    static LAST: std::cell::RefCell<Option<(Box<str>, FlowSource)>> =
      const { std::cell::RefCell::new(None) };
  }
  let hit = LAST.with(|last| {
    last
      .borrow()
      .as_ref()
      .filter(|(text, _)| **text == *source)
      .map(|(_, flow)| flow.clone())
  });
  if let Some(flow) = hit {
    return Ok(flow);
  }
  let flow = to_javascript(source)?;
  LAST.with(|last| *last.borrow_mut() = Some((source.into(), flow.clone())));
  Ok(flow)
}

/// Rewrites Flow `source` as JavaScript for oxc (see the module docs).
pub fn to_javascript(source: &str) -> Result<FlowSource, FlowError> {
  // Flow's parser and the rewrite recurse per level of nesting, like oxc:
  // the same pre-parse bound applies. Past it, or with less than
  // `flow_parser::depth::RED_ZONE` of stack left in either, the input is
  // too deep.
  crate::limits::scan(source, true).map_err(|at| FlowError::TooDeep { at: at as u32 })?;
  // Flow's parser builds operator chains in loops, and the rewrite walks
  // the AST one frame per level (each level takes at least two bytes of
  // source). Run on a stack that holds that many frames. The parser and the
  // walks stop with `DepthExceeded` when less than
  // `flow_parser::depth::RED_ZONE` is left, and the AST's drop moves to a
  // fresh stack when its stack runs low, so a plan that is too small gives
  // an error, never an overflow.
  let stack = STACK_PER_BYTE * source.len() + (16 << 20);
  let rewritten = stylex_stack::maybe_grow(stack, stack, || {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rewrite(source)))
  });
  match rewritten {
    Ok(result) => result,
    Err(payload) if payload.is::<flow_parser::depth::DepthExceeded>() => {
      Err(FlowError::TooDeep { at: 0 })
    },
    Err(_) => Err(FlowError::Parse {
      message: "Flow's parser failed".into(),
      start: 0,
      end: 0,
    }),
  }
}

/// Stack to plan per byte of Flow input (see `to_javascript`). Measured:
/// 3,000,000 levels of `a&&` (9 MB) fit in 256 MiB, under 30 bytes per
/// byte; this leaves a margin.
const STACK_PER_BYTE: usize = 128;

fn rewrite(source: &str) -> Result<FlowSource, FlowError> {
  let lines = Lines::new(source);
  let (program, errors) =
    flow_parser::parse_program_without_file(false, None, Some(parse_options()), Ok(source));
  if let Some((loc, error)) = errors
    .iter()
    .min_by_key(|(loc, _)| (loc.start.line, loc.start.column))
  {
    return Err(FlowError::Parse {
      message: error.to_string(),
      start: lines.offset(loc.start.line, loc.start.column),
      end: lines.offset(loc.end.line, loc.end.column),
    });
  }
  let mut comments: Vec<(u32, u32)> = program
    .all_comments
    .iter()
    .map(|comment| {
      (
        lines.offset(comment.loc.start.line, comment.loc.start.column),
        lines.offset(comment.loc.end.line, comment.loc.end.column),
      )
    })
    .collect();
  comments.sort_unstable();
  let mut blanker = Blanker {
    source,
    lines: &lines,
    bytes: source.as_bytes().to_vec(),
    comments,
    facts: FlowFacts::default(),
    insertions: Vec::new(),
    error: None,
    prev_continues: false,
    open_enums: Vec::new(),
    in_list: false,
    in_param: false,
    class_start: None,
    directive_list: false,
  };
  let Ok(()) = blanker.program(&program);
  if let Some(error) = blanker.error {
    return Err(error);
  }
  if source.contains("typeof") {
    let mut names = TypeofNames { names: Vec::new() };
    let Ok(()) = names.program(&program);
    names.names.sort_unstable();
    names.names.dedup();
    blanker.facts.type_value_names = names.names;
  }
  blanker.finish()
}

/// Collects [`FlowFacts::type_value_names`]: every `typeof` target's leftmost
/// name, wherever a type stands.
struct TypeofNames {
  names: Vec<String>,
}

impl<'ast> AstVisitor<'ast, Loc, Loc, &'ast Loc, Infallible> for TypeofNames {
  fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
    loc
  }

  fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
    type_
  }

  fn typeof_identifier(&mut self, id: &'ast ast::Identifier<Loc, Loc>) -> Result<(), Infallible> {
    // The parser's name is decoded (`\u0073` reads `s`).
    self.names.push(id.name.to_string());
    Ok(())
  }

  // The walk checks the stack like the rewrite's.
  fn statement(
    &mut self,
    stmt: &'ast ast::statement::Statement<Loc, Loc>,
  ) -> Result<(), Infallible> {
    flow_parser::depth::check();
    ast_visitor::statement_default(self, stmt)
  }

  fn expression(
    &mut self,
    expr: &'ast ast::expression::Expression<Loc, Loc>,
  ) -> Result<(), Infallible> {
    flow_parser::depth::check();
    ast_visitor::expression_default(self, expr)
  }

  fn type_(&mut self, t: &'ast ast::types::Type<Loc, Loc>) -> Result<(), Infallible> {
    flow_parser::depth::check();
    ast_visitor::type_default(self, t)
  }

  // Qualified names (`a.b.c`) recurse here, not through `type_`.
  fn generic_identifier_type(
    &mut self,
    git: &'ast ast::types::generic::Identifier<Loc, Loc>,
  ) -> Result<(), Infallible> {
    flow_parser::depth::check();
    ast_visitor::generic_identifier_type_default(self, git)
  }

  fn typeof_expression(
    &mut self,
    git: &'ast ast::types::typeof_::Target<Loc, Loc>,
  ) -> Result<(), Infallible> {
    flow_parser::depth::check();
    ast_visitor::typeof_expression_default(self, git)
  }

  fn jsx_member_expression(
    &mut self,
    member: &'ast ast::jsx::MemberExpression<Loc, Loc>,
  ) -> Result<(), Infallible> {
    flow_parser::depth::check();
    ast_visitor::jsx_member_expression_default(self, member)
  }

  fn match_member_pattern(
    &mut self,
    pattern: &'ast ast::match_pattern::MemberPattern<Loc, Loc>,
  ) -> Result<(), Infallible> {
    flow_parser::depth::check();
    ast_visitor::match_member_pattern_default(self, pattern)
  }
}

struct Blanker<'a> {
  source: &'a str,
  lines: &'a Lines,
  /// The rewritten text, same length as `source`.
  bytes: Vec<u8>,
  /// Comment ranges, sorted. Never blanked.
  comments: Vec<(u32, u32)>,
  facts: FlowFacts,
  /// Rewrites that change the length: original range and new text.
  insertions: Vec<(Range<u32>, std::borrow::Cow<'static, str>)>,
  error: Option<FlowError>,
  /// Whether the statement before the one being visited could continue
  /// into the next line (it ends with an expression and no `;`).
  prev_continues: bool,
  /// Ends of enums rewritten with no `;` (a line break follows them): a
  /// later statement that could continue them needs a guard, as after any
  /// statement that can continue.
  open_enums: Vec<u32>,
  /// Whether the statement being visited is an item of a statement list.
  in_list: bool,
  /// Whether the pattern being visited is a function parameter.
  in_param: bool,
  /// The start of the class being visited, for its type parameters.
  class_start: Option<u32>,
  /// The next statement list is a program or function body, where leading
  /// string statements are directives.
  directive_list: bool,
}

type R = Result<(), Infallible>;

/// The byte length of the JavaScript whitespace or line terminator `bytes`
/// starts with, 0 if it starts with something else.
fn js_space_len(bytes: &[u8]) -> u32 {
  let Some(&first) = bytes.first() else {
    return 0;
  };
  if first < 0x80 {
    return u32::from(matches!(first, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C));
  }
  let len = match first {
    0xC0..=0xDF => 2,
    0xE0..=0xEF => 3,
    _ => return 0,
  };
  let Some(c) = bytes
    .get(..len)
    .and_then(|b| std::str::from_utf8(b).ok())
    .and_then(|s| s.chars().next())
  else {
    return 0;
  };
  let space = matches!(
    c,
    '\u{A0}' | '\u{FEFF}' | '\u{1680}' | '\u{2000}'
      ..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
  );
  if space { len as u32 } else { 0 }
}

impl Blanker<'_> {
  fn start(&self, loc: &Loc) -> u32 {
    self.lines.offset(loc.start.line, loc.start.column)
  }

  fn end(&self, loc: &Loc) -> u32 {
    self.lines.offset(loc.end.line, loc.end.column)
  }

  fn range(&self, loc: &Loc) -> Range<u32> {
    self.start(loc)..self.end(loc)
  }

  /// Input the SWC Flow parser rejects with `message` (at `range`).
  fn invalid(&mut self, message: String, loc: &Loc) {
    if self.error.is_none() {
      self.error = Some(FlowError::Invalid {
        message,
        start: self.start(loc),
        end: self.end(loc),
      });
    }
  }

  fn unsupported(&mut self, what: &'static str, loc: &Loc) {
    if self.error.is_none() {
      self.error = Some(FlowError::Unsupported {
        what,
        start: self.start(loc),
        end: self.end(loc),
      });
    }
  }

  /// The comment containing `offset`, if any.
  fn comment_at(&self, offset: u32) -> Option<(u32, u32)> {
    let index = self.comments.partition_point(|&(start, _)| start <= offset);
    let (start, end) = *self.comments.get(index.checked_sub(1)?)?;
    (offset < end).then_some((start, end))
  }

  /// Replaces every byte in `range` with a space, except comments and line
  /// breaks (so lines, and line-break-sensitive parsing, stay the same).
  fn blank(&mut self, range: Range<u32>) {
    let end = (range.end as usize).min(self.bytes.len());
    let mut i = range.start as usize;
    while i < end {
      if let Some((_, comment_end)) = self.comment_at(i as u32) {
        i = comment_end as usize;
        continue;
      }
      match self.bytes[i] {
        b'\n' | b'\r' => {},
        0xE2
          if self.bytes.get(i + 1) == Some(&0x80)
            && matches!(self.bytes.get(i + 2), Some(0xA8 | 0xA9)) =>
        {
          i += 3;
          continue;
        },
        _ => self.bytes[i] = b' ',
      }
      i += 1;
    }
  }

  fn blank_loc(&mut self, loc: &Loc) {
    let range = self.range(loc);
    self.blank(range);
  }

  /// Turns the line breaks in a blanked `range` into spaces. A comment that
  /// needs its line break (a line comment, or a block comment spanning lines)
  /// is blanked too and recorded in `FlowFacts::hidden_comments`.
  fn flatten(&mut self, range: Range<u32>) {
    let mut i = range.start;
    while i < range.end {
      if let Some((start, end)) = self.comment_at(i) {
        let text = &self.source.as_bytes()[start as usize..end as usize];
        let line_comment = text.starts_with(b"//");
        if line_comment
          || text.iter().any(|b| matches!(b, b'\n' | b'\r'))
          || self.source[start as usize..end as usize].contains(['\u{2028}', '\u{2029}'])
        {
          // It would put a line break before `=>`: blank it, and the front
          // end adds it back to the file's comments.
          self.facts.hidden_comments.push((start, end, !line_comment));
          let index = self.comments.binary_search(&(start, end)).ok();
          if let Some(index) = index {
            self.comments.remove(index);
          }
          self.blank(start..end);
          // No longer a comment: its line breaks are flattened below.
          continue;
        }
        i = end;
        continue;
      }
      match self.bytes[i as usize] {
        b'\n' | b'\r' => self.bytes[i as usize] = b' ',
        0xE2
          if self.bytes.get(i as usize + 1) == Some(&0x80)
            && matches!(self.bytes.get(i as usize + 2), Some(0xA8 | 0xA9)) =>
        {
          self.bytes[i as usize..i as usize + 3].copy_from_slice(b"   ");
          i += 3;
          continue;
        },
        _ => {},
      }
      i += 1;
    }
  }

  /// Writes ASCII `text` at `offset`, over bytes that are not part of a
  /// comment or a line break (the caller has checked).
  fn write(&mut self, offset: u32, text: &str) {
    let at = offset as usize;
    self.bytes[at..at + text.len()].copy_from_slice(text.as_bytes());
  }

  /// Offsets at or after `from` (and before `limit`) that are outside
  /// comments and are not whitespace in the rewritten text.
  fn next_significant(&self, from: u32, limit: u32) -> Option<u32> {
    let mut i = from;
    while i < limit {
      if let Some((_, end)) = self.comment_at(i) {
        i = end;
        continue;
      }
      match js_space_len(&self.bytes[i as usize..]) {
        0 => return Some(i),
        len => i += len,
      }
    }
    None
  }

  /// The last offset before `before` that is outside comments and not
  /// whitespace in the rewritten text: the last byte of its character.
  fn prev_significant(&self, before: u32) -> Option<u32> {
    let mut i = before;
    while i > 0 {
      i -= 1;
      if let Some((start, _)) = self.comment_at(i) {
        i = start;
        continue;
      }
      // The last byte of the character: callers add 1 for its end.
      let last = i;
      while i > 0 && self.bytes[i as usize] & 0xC0 == 0x80 {
        i -= 1;
      }
      if js_space_len(&self.bytes[i as usize..]) == 0 {
        return Some(last);
      }
    }
    None
  }

  /// Offsets in `range` a rewrite may write to: not in a comment, not a line
  /// break.
  fn writable(&self, range: Range<u32>) -> Vec<u32> {
    let mut out = Vec::new();
    let mut i = range.start;
    while i < range.end {
      if let Some((_, end)) = self.comment_at(i) {
        i = end;
        continue;
      }
      if !matches!(self.bytes[i as usize], b'\n' | b'\r') && self.bytes[i as usize] < 0x80 {
        out.push(i);
      }
      i += 1;
    }
    out
  }

  /// Blanks a whole statement. If the next statement could continue the
  /// previous one once this one is gone (it starts with `(`, `[`, a
  /// template, an operator...), a `;` is left at the start of this one.
  fn blank_statement(&mut self, loc: &Loc) {
    let range = self.range(loc);
    self.blank(range.clone());
    let len = self.bytes.len() as u32;
    let next = self
      .next_significant(range.end, len)
      .map(|i| self.bytes[i as usize]);
    let hazard = matches!(
      next,
      Some(
        b'('
          | b'['
          | b'`'
          | b'+'
          | b'-'
          | b'/'
          | b'<'
          | b'.'
          | b','
          | b'?'
          | b'='
          | b'*'
          | b'%'
          | b'&'
          | b'|'
          | b'^'
          | b'>'
          | b':'
      )
    );
    // Outside a statement list (the body of an `if` or a loop) the
    // statement must stay a statement.
    if self.in_list && !(hazard && self.prev_continues) {
      return;
    }
    if let Some(&at) = self.writable(range.clone()).first() {
      self.write(at, ";");
      if self.in_list {
        let previous_end = self
          .prev_significant_original(range.start)
          .map_or(at, |i| i + 1);
        self.facts.semicolons.push((at, previous_end));
      }
    }
  }

  /// Writes a `;` in the blanked statement at `loc` (after any `;` it has
  /// already), so the string statement after it does not become a
  /// directive.
  fn prologue_guard(&mut self, loc: &Loc) {
    let range = self.range(loc);
    let free = self
      .writable(range)
      .into_iter()
      .find(|&at| self.bytes[at as usize] == b' ');
    if let Some(at) = free {
      self.write(at, ";");
      self.facts.prologue_guards.push(at);
    }
  }

  /// Blanks `as T`, `as const` or `satisfies T` after `operand` up to the
  /// end of `whole`. The operand's location excludes any parentheses around
  /// it, so the operator is found after them.
  fn blank_postfix_operator(&mut self, operand: &Loc, whole: &Loc, kind: CastKind, ty: Range<u32>) {
    let end = self.end(whole);
    let mut start = self.start(operand);
    let mut at = self.end(operand);
    while let Some(next) = self.next_significant(at, end) {
      if self.bytes[next as usize] == b')' {
        at = next + 1;
        // The operand's parentheses are part of it.
        if let Some(open) = self.prev_significant(start) {
          start = open;
        }
      } else {
        self.blank(next..end);
        // A cast already blanked inside the operand (`x as A as B`) leaves
        // the operand ending earlier.
        let operand_end = self.prev_significant(next).map_or(at, |i| i + 1);
        // `x as T` followed by `(`, `[` or a template on the next line ends
        // its statement in Flow (nothing else could follow the type), but
        // the bare operand would continue into it.
        let len = self.bytes.len() as u32;
        let follows = self
          .next_significant(end, len)
          .map(|i| self.bytes[i as usize]);
        if matches!(follows, Some(b'(' | b'[' | b'`'))
          && let Some(&semicolon) = self.writable(next..end).first() {
            self.write(semicolon, ";");
            self.facts.semicolons.push((semicolon, end));
          }
        self.facts.cast_suffixes.push(Suffix {
          start,
          end: operand_end,
          extended: end,
        });
        self.facts.casts.push(CastFact {
          start,
          end: operand_end,
          kind,
          ty,
          cast_end: end,
        });
        return;
      }
    }
  }

  /// Records a binding pattern spanning `start..` followed by an annotation
  /// or `?` that starts at `suffix_start` and ends at `suffix_end`.
  fn binding_suffix(&mut self, start: u32, suffix_start: u32, suffix_end: u32, param: bool) {
    let end = self
      .prev_significant(suffix_start)
      .map_or(suffix_start, |i| i + 1);
    let suffix = Suffix {
      start,
      end,
      extended: suffix_end,
    };
    if param {
      self.facts.binding_suffixes.push(suffix);
    } else {
      self.facts.other_binding_suffixes.push(suffix);
    }
  }

  /// Whether the statement `stmt` could continue into the next line: it
  /// ends with an expression and no `;` (so `(`, `[`, a template or an
  /// operator on the next line would extend it).
  fn can_continue(&self, stmt: &ast::statement::Statement<Loc, Loc>) -> bool {
    use ast::statement::StatementInner as S;
    let end = self.end(stmt.loc());
    if let Some(last) = self.prev_significant_original(end)
      && self.source.as_bytes()[last as usize] == b';' {
        return false;
      }
    match &**stmt {
      S::If { inner, .. } => match &inner.alternate {
        Some(alternate) => self.can_continue(&alternate.body),
        None => self.can_continue(&inner.consequent),
      },
      S::For { inner, .. } => self.can_continue(&inner.body),
      S::ForIn { inner, .. } => self.can_continue(&inner.body),
      S::ForOf { inner, .. } => self.can_continue(&inner.body),
      S::While { inner, .. } => self.can_continue(&inner.body),
      S::With { inner, .. } => self.can_continue(&inner.body),
      S::Labeled { inner, .. } => self.can_continue(&inner.body),
      // A compact enum rewritten without its own `;` ends in `]`.
      S::EnumDeclaration { .. } => self.open_enums.contains(&end),
      S::Return { inner, .. } => inner.argument.is_some(),
      S::ExportDefaultDeclaration { inner, .. } => matches!(
        inner.declaration,
        ast::statement::export_default_declaration::Declaration::Expression(_)
      ),
      S::Block { .. }
      | S::Break { .. }
      | S::Continue { .. }
      | S::ClassDeclaration { .. }
      | S::ComponentDeclaration { .. }
      | S::Debugger { .. }
      | S::Empty { .. }
      | S::FunctionDeclaration { .. }
      | S::Switch { .. }
      | S::Match { .. }
      | S::Try { .. } => false,
      _ => true,
    }
  }

  /// The last offset before `before` outside comments and not whitespace in
  /// the original text.
  /// Whether the original text in `from..to` holds a line terminator (one in
  /// a comment counts too, as for automatic semicolons).
  fn line_break_between(&self, from: u32, to: u32) -> bool {
    self
      .source
      .get(from as usize..to as usize)
      .is_some_and(|text| text.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
  }

  /// The start of `export default` right before `at`, if it is there.
  fn default_export_before(&self, at: u32) -> Option<u32> {
    let bytes = self.source.as_bytes();
    let last = self.prev_significant_original(at)? as usize;
    let default = last.checked_sub(6)?;
    if bytes.get(default..=last)? != b"default" {
      return None;
    }
    let last = self.prev_significant_original(default as u32)? as usize;
    let export = last.checked_sub(5)?;
    (bytes.get(export..=last)? == b"export").then_some(export as u32)
  }

  fn prev_significant_original(&self, before: u32) -> Option<u32> {
    let mut i = before;
    while i > 0 {
      i -= 1;
      if let Some((start, _)) = self.comment_at(i) {
        i = start;
        continue;
      }
      let last = i;
      while i > 0 && self.source.as_bytes()[i as usize] & 0xC0 == 0x80 {
        i -= 1;
      }
      if js_space_len(&self.source.as_bytes()[i as usize..]) == 0 {
        return Some(last);
      }
    }
    None
  }

  /// Blanks the `?` that marks an optional binding or property, searched
  /// from `from` (the end of the name).
  fn blank_question(&mut self, from: u32, limit: u32) {
    if let Some(at) = self.next_significant(from, limit)
      && self.bytes[at as usize] == b'?' {
        self.blank(at..at + 1);
      }
  }

  /// Blanks a token that must come next after `from`, such as the comma
  /// after a `this` parameter.
  fn blank_next_if(&mut self, from: u32, limit: u32, byte: u8) {
    if let Some(at) = self.next_significant(from, limit)
      && self.bytes[at as usize] == byte {
        self.blank(at..at + 1);
      }
  }

  /// Ends an enum rewritten without a `;` of its own (no byte was left for
  /// one) where the next statement would otherwise continue it: on the same
  /// line, or on the next one starting with a token that continues an
  /// expression (`[`, `(`, a template...). The `;` is inserted at `end`, the
  /// enum's end, and the offset map takes it out again.
  fn terminate_enum(&mut self, end: u32) {
    let len = self.bytes.len() as u32;
    let Some(next) = self.next_significant(end, len) else {
      return;
    };
    let byte = self.bytes[next as usize];
    if matches!(byte, b';' | b'}') {
      return;
    }
    let between = &self.bytes[end as usize..next as usize];
    let line_break = between.iter().any(|b| matches!(b, b'\n' | b'\r'))
      || between
        .windows(3)
        .any(|w| w[0] == 0xE2 && w[1] == 0x80 && matches!(w[2], 0xA8 | 0xA9));
    if line_break && !matches!(byte, b'(' | b'[' | b'`' | b'+' | b'-' | b'/' | b'<' | b'.') {
      // A statement blanked later may leave a continuing one after it.
      self.open_enums.push(end);
      return;
    }
    self.insertions.push((end..end, std::borrow::Cow::Borrowed(";")));
  }

  fn finish(self) -> Result<FlowSource, FlowError> {
    let Blanker {
      bytes,
      mut insertions,
      mut facts,
      ..
    } = self;
    facts.type_only_imports.sort_unstable();
    facts.type_only_specifiers.sort_unstable_by_key(|s| s.start);
    facts.enums.sort_unstable_by_key(|e| e.span.start);
    facts
      .binding_suffixes
      .sort_unstable_by_key(|s| (s.end, s.start));
    facts
      .other_binding_suffixes
      .sort_unstable_by_key(|s| (s.end, s.start));
    facts
      .cast_suffixes
      .sort_unstable_by_key(|s| (s.end, s.start));
    facts.prefixes.sort_unstable();
    facts.prefixes.dedup_by_key(|p| p.0);
    facts.name_spans.sort_unstable();
    facts.components.sort_unstable_by_key(|c| c.start);
    facts.annotations.sort_unstable_by_key(|a| (a.start, a.end));
    facts.annotations.dedup_by_key(|a| (a.start, a.end));
    facts.returns.sort_unstable_by_key(|r| r.0);
    facts.type_params.sort_unstable_by_key(|t| t.0);
    facts.this_params.sort_unstable_by_key(|t| t.0);
    facts.type_args.sort_unstable_by_key(|t| t.start);
    facts
      .casts
      .sort_unstable_by_key(|c| (c.start, c.end, c.cast_end));
    facts.property_annotations.sort_unstable_by_key(|p| p.0);
    facts.semicolons.sort_unstable();
    facts.match_expressions.sort_unstable();
    facts.match_statements.sort_unstable();
    facts.prologue_guards.sort_unstable();
    facts.hidden_comments.sort_unstable();
    let text = String::from_utf8(bytes).map_err(|_| FlowError::Parse {
      message: "the rewritten Flow input is not UTF-8".into(),
      start: 0,
      end: 0,
    })?;
    if insertions.is_empty() {
      return Ok(FlowSource {
        text,
        map: None,
        facts,
      });
    }
    insertions.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(text.len() + insertions.len() * 8);
    let mut edits = Vec::with_capacity(insertions.len());
    let mut copied = 0usize;
    for (range, replacement) in insertions {
      out.push_str(&text[copied..range.start as usize]);
      if (range.start as usize) < copied {
        return Err(FlowError::Unsupported {
          what: "overlapping rewrites",
          start: range.start,
          end: range.end,
        });
      }
      edits.push((
        out.len() as u32,
        replacement.len() as u32,
        range.start,
        range.end - range.start,
      ));
      out.push_str(&replacement);
      copied = range.end as usize;
    }
    out.push_str(&text[copied..]);
    Ok(FlowSource {
      text: out,
      map: Some(OffsetMap { edits }),
      facts,
    })
  }
}

impl<'ast> AstVisitor<'ast, Loc, Loc, &'ast Loc, Infallible> for Blanker<'_> {
  fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
    loc
  }

  fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
    type_
  }

  fn toplevel_statement_list(&mut self, stmts: &'ast [ast::statement::Statement<Loc, Loc>]) -> R {
    self.directive_list = true;
    self.statement_list(stmts)
  }

  fn function_body(&mut self, body: &'ast (Loc, ast::statement::Block<Loc, Loc>)) -> R {
    self.directive_list = true;
    ast_visitor::function_body_default(self, body)
  }

  fn statement_list(&mut self, stmts: &'ast [ast::statement::Statement<Loc, Loc>]) -> R {
    let saved = (self.prev_continues, self.in_list);
    // Leading string statements of a program or function body are
    // directives. One after a blanked statement is not, so it must not
    // become one once that statement is gone.
    let mut prologue = std::mem::take(&mut self.directive_list);
    let mut prev_continues = false;
    for (index, stmt) in stmts.iter().enumerate() {
      self.prev_continues = prev_continues;
      self.in_list = true;
      self.statement(stmt)?;
      if is_blanked_statement(stmt) {
        if prologue && stmts.get(index + 1).is_some_and(is_string_statement) {
          self.prologue_guard(stmt.loc());
          prologue = false;
        }
      } else {
        prologue = prologue && is_string_statement(stmt);
        prev_continues = self.can_continue(stmt);
      }
    }
    (self.prev_continues, self.in_list) = saved;
    Ok(())
  }

  fn statement(&mut self, stmt: &'ast ast::statement::Statement<Loc, Loc>) -> R {
    use ast::statement::StatementInner as S;
    flow_parser::depth::check();
    let in_list = std::mem::replace(&mut self.in_list, false);
    if is_blanked_statement(stmt) {
      if matches!(
        &**stmt,
        S::ExportNamedDeclaration { .. } | S::DeclareExportDeclaration { .. }
      ) {
        self.facts.type_only_module_syntax = true;
      }
      self.in_list = in_list;
      self.blank_statement(stmt.loc());
      self.in_list = false;
      return Ok(());
    }
    match &**stmt {
      S::Match { loc, inner } => {
        self.convert_match(loc, inner, true);
        Ok(())
      },
      S::RecordDeclaration { loc, .. } => {
        self.unsupported("record declarations", loc);
        Ok(())
      },
      S::ImportEqualsDeclaration { loc, .. } => {
        self.unsupported("`import =` declarations", loc);
        Ok(())
      },
      S::ExportAssignment { loc, .. } => {
        self.unsupported("`export =` assignments", loc);
        Ok(())
      },
      S::NamespaceExportDeclaration { loc, .. } => {
        self.unsupported("`export as namespace` declarations", loc);
        Ok(())
      },
      _ => ast_visitor::statement_default(self, stmt),
    }
  }

  fn expression(&mut self, expr: &'ast ast::expression::Expression<Loc, Loc>) -> R {
    use ast::expression::ExpressionInner as X;
    flow_parser::depth::check();
    match &**expr {
      X::Match { loc, inner } => {
        self.convert_match(loc, inner, false);
        Ok(())
      },
      X::Record { loc, .. } => {
        self.unsupported("record expressions", loc);
        Ok(())
      },
      _ => ast_visitor::expression_default(self, expr),
    }
  }

  // Annotations (`: T`, from the colon), type parameters and arguments,
  // `%checks`, variance sigils, `implements` clauses and `renders` clauses
  // are blanked whole.

  fn type_annotation(&mut self, annot: &'ast ast::types::Annotation<Loc, Loc>) -> R {
    self.blank_loc(&annot.loc);
    Ok(())
  }

  fn type_params(
    &mut self,
    kind: &TypeParamsContext,
    tparams: &'ast ast::types::TypeParams<Loc, Loc>,
  ) -> R {
    let range = self.range(&tparams.loc);
    self.blank(range.clone());
    let len = self.bytes.len() as u32;
    match kind {
      // Keyed by the parameter list that follows.
      TypeParamsContext::Function | TypeParamsContext::ComponentDeclaration => {
        if let Some(open) = self.next_significant(range.end, len) {
          self.facts.type_params.push((open, range));
        }
      },
      TypeParamsContext::Class => {
        if let Some(class) = self.class_start {
          self.facts.type_params.push((class, range));
        }
      },
      _ => {},
    }
    Ok(())
  }

  // Dotted JSX names (`<a.b.c>`) are built in a loop and recurse here.
  fn jsx_member_expression(&mut self, member: &'ast ast::jsx::MemberExpression<Loc, Loc>) -> R {
    flow_parser::depth::check();
    ast_visitor::jsx_member_expression_default(self, member)
  }

  fn type_args(&mut self, targs: &'ast ast::types::TypeArgs<Loc, Loc>) -> R {
    // `extends B<T>`: SWC keeps them as the class's super type arguments.
    let range = self.range(&targs.loc);
    self.blank(range.clone());
    self.facts.type_args.push(range);
    Ok(())
  }

  fn call_type_args(&mut self, targs: &'ast ast::expression::CallTypeArgs<Loc, Loc>) -> R {
    let range = self.range(&targs.loc);
    self.blank(range.clone());
    self.facts.type_args.push(range);
    Ok(())
  }

  fn class_(&mut self, loc: &'ast Loc, cls: &'ast ast::class::Class<Loc, Loc>) -> R {
    let start = self.start(loc);
    let saved = self.class_start.replace(start);
    let result = ast_visitor::class_default(self, loc, cls);
    self.class_start = saved;
    result
  }

  fn predicate(&mut self, pred: &'ast ast::types::Predicate<Loc, Loc>) -> R {
    self.blank_loc(&pred.loc);
    Ok(())
  }

  fn variance(&mut self, variance: &'ast ast::Variance<Loc>) -> R {
    self.blank_loc(&variance.loc);
    Ok(())
  }

  fn class_implements(&mut self, implements: &'ast ast::class::Implements<Loc, Loc>) -> R {
    self.blank_loc(&implements.loc);
    Ok(())
  }

  fn component_renders_annotation(
    &mut self,
    renders: &'ast ast::types::ComponentRendersAnnotation<Loc, Loc>,
  ) -> R {
    if let ast::types::ComponentRendersAnnotation::AvailableRenders(loc, _) = renders {
      self.blank_loc(loc);
    }
    Ok(())
  }

  fn function_this_param(&mut self, this_param: &'ast ast::function::ThisParam<Loc, Loc>) -> R {
    let start = self.start(&this_param.loc);
    let end = self.end(&this_param.loc);
    let annot = self.range(&this_param.annot.loc);
    self.blank_loc(&this_param.loc);
    let len = self.bytes.len() as u32;
    let comma = self
      .next_significant(end, len)
      .filter(|at| self.bytes[*at as usize] == b',');
    self.blank_next_if(end, len, b',');
    // Keyed by the `(` before it (past white space and comments), as oxc's
    // parameter list starts there.
    let mut at = start as usize;
    let open = loop {
      if let Some(&(comment, _)) = self.comments.iter().find(|&&(_, end)| end as usize == at) {
        at = comment as usize;
        continue;
      }
      match self.source[..at].chars().next_back() {
        Some(c) if c.is_whitespace() || c == '\u{feff}' => at -= c.len_utf8(),
        Some('(') => break Some(at - 1),
        _ => break None,
      }
    };
    if let Some(open) = open {
      let blanked_end = comma.map_or(end, |at| at + 1);
      self.facts.this_params.push((open as u32, start..blanked_end, annot));
    }
    Ok(())
  }

  fn function_return_annotation(
    &mut self,
    return_: &'ast ast::function::ReturnAnnot<Loc, Loc>,
  ) -> R {
    match return_ {
      ast::function::ReturnAnnot::Missing(_) => {},
      ast::function::ReturnAnnot::Available(annot) => self.blank_loc(&annot.loc),
      ast::function::ReturnAnnot::TypeGuard(guard) => self.blank_loc(&guard.loc),
    }
    Ok(())
  }

  fn function_(&mut self, loc: &'ast Loc, function: &'ast ast::function::Function<Loc, Loc>) -> R {
    if function.effect_ == ast::function::Effect::Hook {
      // `hook useX(...)` is a function declaration with another keyword.
      let start = self.start(loc);
      let keyword = if function.async_ {
        // `async hook` is not Flow syntax; keep the keyword search simple.
        self.unsupported("async hooks", loc);
        return Ok(());
      } else {
        start
      };
      let name = function.id.as_ref().map_or(keyword + 4, |id| self.start(&id.loc));
      if self
        .source
        .as_bytes()
        .get(keyword as usize..keyword as usize + 4)
        == Some(b"hook")
        // As for components: `hook` before a line break is an identifier.
        && !self.line_break_between(keyword + 4, name)
      {
        self
          .insertions
          .push((keyword..keyword + 4, "function".into()));
        self.facts.hook_keywords.push(keyword..keyword + 4);
      } else {
        self.unsupported("hook declarations in this form", loc);
        return Ok(());
      }
    }

    let params_end = self.end(&function.params.loc);
    let mut annotation: Option<Range<u32>> = match &function.return_ {
      ast::function::ReturnAnnot::Missing(_) => None,
      ast::function::ReturnAnnot::Available(annot) => Some(self.range(&annot.loc)),
      ast::function::ReturnAnnot::TypeGuard(guard) => Some(self.range(&guard.loc)),
    };
    if let Some(pred) = &function.predicate {
      // `function f(x): %checks {` has no return annotation, so the colon is
      // left between the parameters and the predicate.
      let pred = self.range(&pred.loc);
      if annotation.is_none() {
        if let Some(colon) = self.next_significant(params_end, pred.start)
          && self.bytes[colon as usize] == b':' {
            self.blank(colon..colon + 1);
            annotation = Some(colon..pred.end);
          }
      } else if let Some(range) = &mut annotation {
        range.end = range.end.max(pred.end);
      }
    }
    if let Some(range) = annotation {
      self.facts.returns.push((params_end, range));
    }
    ast_visitor::function_default(self, loc, function)
  }

  fn arrow_function(
    &mut self,
    loc: &'ast Loc,
    function: &'ast ast::function::Function<Loc, Loc>,
  ) -> R {
    let suffixes_before = self.facts.binding_suffixes.len();
    ast_visitor::arrow_function_default(self, loc, function)?;
    self.arrow_param_spans(function, suffixes_before);
    // JavaScript allows no line break between an arrow's parameters and
    // `=>`, nor after `async` or `return` before an arrow. Flow allows them
    // inside a return type or type parameters, so once those are blanked
    // their line breaks become spaces.
    if let Some(tparams) = &function.tparams {
      let range = self.range(&tparams.loc);
      // SWC starts the arrow at its type parameters (unless `async` comes
      // first).
      if self.start(loc) == range.start
        && let Some(open) = self.next_significant(range.end, self.bytes.len() as u32) {
          self.facts.prefixes.push((open, range.start));
        }
      self.flatten(range);
    }
    let params_end = self.end(&function.params.loc);
    let len = self.bytes.len() as u32;
    if let Some(arrow) = self.next_significant(params_end, len) {
      self.flatten(params_end..arrow);
    }
    Ok(())
  }

  fn type_cast(&mut self, loc: &'ast Loc, expr: &'ast ast::expression::TypeCast<Loc, Loc>) -> R {
    // `(x: T)`: the parentheses stay. The annotation's location reaches
    // the closing parenthesis, so blank from the expression to the type's
    // end.
    let _ = loc;
    self.expression(&expr.expression)?;
    let from = self.start(&expr.annot.loc);
    let ty = self.range(expr.annot.annotation.loc());
    // The operand with any parentheses of its own: from the first byte
    // after the cast's `(` to the last before the colon.
    let open = self.start(loc);
    if let (Some(start), Some(last)) = (
      self.next_significant(open + 1, from),
      self.prev_significant(from),
    ) {
      self.facts.casts.push(CastFact {
        start,
        end: last + 1,
        kind: CastKind::As,
        ty: ty.clone(),
        cast_end: ty.end,
      });
    }
    self.blank(from..ty.end);
    Ok(())
  }

  fn as_expression(
    &mut self,
    loc: &'ast Loc,
    expr: &'ast ast::expression::AsExpression<Loc, Loc>,
  ) -> R {
    self.expression(&expr.expression)?;
    let ty = self.range(expr.annot.annotation.loc());
    self.blank_postfix_operator(expr.expression.loc(), loc, CastKind::As, ty);
    Ok(())
  }

  fn as_const_expression(
    &mut self,
    loc: &'ast Loc,
    expr: &'ast ast::expression::AsConstExpression<Loc, Loc>,
  ) -> R {
    self.expression(&expr.expression)?;
    let end = self.end(loc);
    self.blank_postfix_operator(expr.expression.loc(), loc, CastKind::AsConst, end - 5..end);
    Ok(())
  }

  fn ts_satisfies(
    &mut self,
    loc: &'ast Loc,
    expr: &'ast ast::expression::TSSatisfies<Loc, Loc>,
  ) -> R {
    self.expression(&expr.expression)?;
    let ty = self.range(expr.annot.annotation.loc());
    self.blank_postfix_operator(expr.expression.loc(), loc, CastKind::Satisfies, ty);
    Ok(())
  }

  fn class_body(&mut self, body: &'ast ast::class::Body<Loc, Loc>) -> R {
    // A blanked member after a field with an initializer: the next member
    // could continue the initializer (`x = foo` `[z] = 1`), so the blanked
    // member keeps a `;`.
    let mut prev_open_field = None;
    for elem in body.body.iter() {
      self.class_element(elem)?;
      if is_blanked_class_element(elem) {
        if let Some(previous_end) = prev_open_field {
          let range = self.range(class_element_loc(elem));
          let len = self.bytes.len() as u32;
          let hazard = self.next_significant(range.end, len).is_some_and(|i| {
            matches!(
              self.bytes[i as usize],
              b'('
                | b'['
                | b'`'
                | b'+'
                | b'-'
                | b'/'
                | b'*'
                | b'<'
                | b'.'
                | b'?'
                | b'='
                | b'%'
                | b'&'
                | b'|'
                | b'^'
                | b'>'
                | b'!'
                | b','
            )
          });
          if hazard
            && let Some(&at) = self.writable(range).first() {
              self.write(at, ";");
              self.facts.semicolons.push((at, previous_end));
              prev_open_field = None;
            }
        }
      } else {
        prev_open_field = open_field_end(self, elem);
      }
    }
    Ok(())
  }

  fn class_element(&mut self, elem: &'ast ast::class::BodyElement<Loc, Loc>) -> R {
    use ast::class::BodyElement as B;
    match elem {
      B::Property(prop) if matches!(prop.value, ast::class::property::Value::Declared) => {
        self.blank_loc(&prop.loc);
        Ok(())
      },
      B::PrivateField(prop) if matches!(prop.value, ast::class::property::Value::Declared) => {
        self.blank_loc(&prop.loc);
        Ok(())
      },
      B::DeclareMethod(method) => {
        self.blank_loc(&method.loc);
        Ok(())
      },
      B::IndexSignature(indexer) => {
        self.blank_loc(&indexer.loc);
        Ok(())
      },
      B::AbstractMethod(method) => {
        self.unsupported("abstract methods", &method.loc);
        Ok(())
      },
      B::AbstractProperty(prop) => {
        self.unsupported("abstract properties", &prop.loc);
        Ok(())
      },
      _ => ast_visitor::class_element_default(self, elem),
    }
  }

  fn class_property(&mut self, prop: &'ast ast::class::Property<Loc, Loc>) -> R {
    if let Some(variance) = &prop.variance {
      let key = self.start(object_key_loc(&prop.key));
      let start = self.start(&variance.loc);
      self.facts.prefixes.push((key, start));
    }
    if prop.optional
      && let Some(end) = object_key_end(self, &prop.key) {
        let len = self.bytes.len() as u32;
        self.blank_question(end, len);
      }
    if prop.ts_accessibility.is_some() || prop.override_ || prop.definite {
      self.unsupported("TypeScript class members", &prop.loc);
      return Ok(());
    }
    if let ast::types::AnnotationOrHint::Available(annot) = &prop.annot {
      let key = self.start(object_key_loc(&prop.key));
      let range = self.range(&annot.loc);
      self.facts.property_annotations.push((key, range));
    }
    ast_visitor::class_property_default(self, prop)
  }

  fn class_private_field(&mut self, prop: &'ast ast::class::PrivateField<Loc, Loc>) -> R {
    if let Some(variance) = &prop.variance {
      let key = self.start(&prop.key.loc);
      let start = self.start(&variance.loc);
      self.facts.prefixes.push((key, start));
    }
    if prop.optional {
      let end = self.end(&prop.key.loc);
      let len = self.bytes.len() as u32;
      self.blank_question(end, len);
    }
    if prop.ts_accessibility.is_some() || prop.override_ || prop.definite {
      self.unsupported("TypeScript class members", &prop.loc);
      return Ok(());
    }
    if let ast::types::AnnotationOrHint::Available(annot) = &prop.annot {
      let key = self.start(&prop.key.loc);
      let range = self.range(&annot.loc);
      self.facts.property_annotations.push((key, range));
    }
    ast_visitor::class_private_field_default(self, prop)
  }

  fn import_declaration(
    &mut self,
    loc: &'ast Loc,
    decl: &'ast ast::statement::ImportDeclaration<Loc, Loc>,
  ) -> R {
    use ast::statement::ImportKind;
    use ast::statement::import_declaration::Specifier;
    let start = self.start(loc);
    if decl.import_kind != ImportKind::ImportValue {
      // `import type ...` / `import typeof ...`: blank the keyword after
      // `import`.
      let keyword = match decl.import_kind {
        ImportKind::ImportType => "type",
        _ => "typeof",
      };
      let len = self.bytes.len() as u32;
      if let Some(at) = self.next_significant(start + "import".len() as u32, len) {
        if self.source.as_bytes()[at as usize..].starts_with(keyword.as_bytes()) {
          self.blank(at..at + keyword.len() as u32);
          self.facts.type_only_imports.push(start);
        } else {
          self.unsupported("import kinds in this form", loc);
        }
      }
    }
    if let Some(Specifier::ImportNamedSpecifiers(specifiers)) = &decl.specifiers {
      for specifier in specifiers {
        if let (Some(kind), Some(kind_loc)) = (specifier.kind, &specifier.kind_loc) {
          let keyword = self.range(kind_loc);
          self.blank(keyword.clone());
          let start = self.start(&specifier.remote.loc);
          self.facts.type_only_specifiers.push(TypeOnlySpecifier {
            start,
            keyword: keyword.start,
            typeof_: kind == ImportKind::ImportTypeof,
          });
        }
      }
    }
    Ok(())
  }

  fn enum_declaration(
    &mut self,
    loc: &'ast Loc,
    enum_: &'ast ast::statement::EnumDeclaration<Loc, Loc>,
  ) -> R {
    // `enum E of string {A = 'a', B}` -> `let  E=[         'a',  ]`: `let`
    // over `enum`, and an array of the initializers, each at its offset. The
    // lowering turns it back into the enum (see `FlowFacts::enums`).
    use ast::statement::enum_declaration::{Member, MemberName};
    let span = self.range(loc);
    let id = self.range(&enum_.id.loc);
    if self
      .source
      .as_bytes()
      .get(span.start as usize..span.start as usize + 4)
      != Some(b"enum")
      || enum_.const_
    {
      self.unsupported("enums in this form", loc);
      return Ok(());
    }
    let mut members = Vec::new();
    // Bytes kept from the body: initializers and the commas between members.
    let mut keep: Vec<Range<u32>> = Vec::new();
    let mut previous_end: Option<u32> = None;
    for member in enum_.body.members.iter() {
      let (member_loc, name, init) = match member {
        Member::BooleanMember(m) => (&m.loc, &m.id, Some(&m.init.0)),
        Member::NumberMember(m) => (&m.loc, &m.id, Some(&m.init.0)),
        Member::StringMember(m) => (&m.loc, &m.id, Some(&m.init.0)),
        Member::BigIntMember(m) => (&m.loc, &m.id, Some(&m.init.0)),
        Member::DefaultedMember(m) => (&m.loc, &m.id, None),
      };
      let MemberName::Identifier(ident) = name else {
        self.unsupported("enum members named by strings", member_loc);
        return Ok(());
      };
      let member_span = self.range(member_loc);
      let id = self.range(&ident.loc);
      if self.source[id.start as usize..id.end as usize].contains('\\') {
        self.unsupported("enum members with escaped names", member_loc);
        return Ok(());
      }
      if let Some(end) = previous_end
        && let Some(comma) = self.next_significant(end, member_span.start)
          && self.source.as_bytes()[comma as usize] == b',' {
            keep.push(comma..comma + 1);
          }
      previous_end = Some(member_span.end);
      let init = init.map(|loc| self.range(loc));
      if let Some(init) = &init {
        keep.push(init.clone());
      }
      members.push(EnumMemberFact {
        span: member_span,
        id,
        init,
      });
    }
    // `export default enum E {...}`: `export default` is blanked, and
    // `;export default E;` follows the enum (an insertion the offset map
    // takes out again), since `export default let` is not JavaScript.
    if let Some(export) = self.default_export_before(span.start) {
      self.blank(export..span.start);
      let name = &self.source[id.start as usize..id.end as usize];
      self
        .insertions
        .push((span.end..span.end, format!(";export default {name};").into()));
    }
    self.blank(span.start..id.start);
    self.write(span.start, "let");
    self.blank(id.end..span.end);
    for range in &keep {
      let (start, end) = (range.start as usize, range.end as usize);
      self.bytes[start..end].copy_from_slice(&self.source.as_bytes()[start..end]);
    }
    let first_keep = keep.first().map_or(span.end - 1, |range| range.start);
    let before = self.writable(id.end..first_keep);
    let open = match before.as_slice() {
      [eq, open, ..] => {
        self.write(*eq, "=");
        self.write(*open, "[");
        *open
      },
      [eq] if members.is_empty() => {
        // `enum E{}`: `=0`.
        self.write(*eq, "=");
        self.write(span.end - 1, "0");
        self.terminate_enum(span.end);
        self.facts.enums.push(EnumFact { span, id, members });
        return Ok(());
      },
      _ => {
        self.unsupported("enums in this form", loc);
        return Ok(());
      },
    };
    let last_keep = keep.last().map_or(open + 1, |range| range.end);
    let after = self.writable(last_keep.max(open + 1)..span.end);
    match after.as_slice() {
      [close, .., semi] => {
        self.write(*close, "]");
        self.write(*semi, ";");
      },
      [close] => {
        self.write(*close, "]");
        self.terminate_enum(span.end);
      },
      [] => {
        self.unsupported("enums in this form", loc);
        return Ok(());
      },
    }
    self.facts.enums.push(EnumFact { span, id, members });
    Ok(())
  }

  fn component_declaration(
    &mut self,
    loc: &'ast Loc,
    component: &'ast ast::statement::ComponentDeclaration<Loc, Loc>,
  ) -> R {
    // `component C(...)` -> `function  C(...)`: same length, and each prop
    // becomes a parameter.
    let start = self.start(loc);
    if component.async_
      || self
        .source
        .as_bytes()
        .get(start as usize..start as usize + 9)
        != Some(b"component")
      // Hermes and Babel read `component` before a line break as an
      // identifier, not a declaration; Flow's parser does not.
      || self.line_break_between(start + 9, self.start(&component.id.loc))
    {
      self.unsupported("component declarations in this form", loc);
      return Ok(());
    }
    if component.body.is_none() {
      // Only `declare component` may omit the body (a separate node); Hermes
      // and Babel reject a bodyless `component C();`.
      self.invalid("'{' expected in component declaration".into(), loc);
      return Ok(());
    }
    self.write(start, "function ");
    use ast::statement::component_params::ParamName;
    let mut props = Vec::new();
    for param in component.params.params.iter() {
      let (key, key_is_string) = match &param.name {
        ParamName::Identifier(ident) => (self.range(&ident.loc), false),
        ParamName::StringLiteral((loc, _)) => (self.range(loc), true),
      };
      if self.source[key.start as usize..key.end as usize].contains('\\') {
        self.unsupported("component props with escapes in their names", loc);
        return Ok(());
      }
      props.push(PropFact {
        key,
        key_is_string,
        renamed: !param.shorthand,
      });
    }
    let params_end = self.end(&component.params.loc);
    self.facts.components.push(ComponentFact {
      start,
      params_end,
      props,
    });
    ast_visitor::component_declaration_default(self, loc, component)
  }

  fn component_param(
    &mut self,
    param: &'ast ast::statement::component_params::Param<Loc, Loc>,
  ) -> R {
    use ast::statement::component_params::ParamName;
    if !param.shorthand {
      // `name as local` / `'name' as local`: keep only the local pattern.
      let name_start = match &param.name {
        ParamName::Identifier(ident) => self.start(&ident.loc),
        ParamName::StringLiteral((loc, _)) => self.start(loc),
      };
      let local_start = self.start(param.local.loc());
      self.blank(name_start..local_start);
    }
    ast_visitor::component_param_default(self, param)
  }

  fn function_param_pattern(&mut self, pattern: &'ast ast::pattern::Pattern<Loc, Loc>) -> R {
    let saved = std::mem::replace(&mut self.in_param, true);
    let result = ast_visitor::function_param_pattern_default(self, pattern);
    self.in_param = saved;
    result
  }

  fn component_param_pattern(&mut self, pattern: &'ast ast::pattern::Pattern<Loc, Loc>) -> R {
    let saved = std::mem::replace(&mut self.in_param, true);
    let result = ast_visitor::component_param_pattern_default(self, pattern);
    self.in_param = saved;
    result
  }

  fn component_type_param(
    &mut self,
    _param: &'ast ast::types::component_params::Param<Loc, Loc>,
  ) -> R {
    Ok(())
  }

  fn jsx_opening_element(&mut self, elem: &'ast ast::jsx::Opening<Loc, Loc>) -> R {
    ast_visitor::jsx_opening_element_default(self, elem)
  }

  fn pattern(
    &mut self,
    kind: Option<ast::VariableKind>,
    pattern: &'ast ast::pattern::Pattern<Loc, Loc>,
  ) -> R {
    let in_param = std::mem::replace(&mut self.in_param, false);
    let (annot, optional) = match pattern {
      ast::pattern::Pattern::Object { inner, .. } => (Some(&inner.annot), inner.optional),
      ast::pattern::Pattern::Array { inner, .. } => (Some(&inner.annot), inner.optional),
      ast::pattern::Pattern::Identifier { inner, .. } => (Some(&inner.annot), inner.optional),
      ast::pattern::Pattern::Expression { .. } => (None, false),
    };
    if let Some(annot) = annot {
      let start = self.start(pattern.loc());
      match annot {
        ast::types::AnnotationOrHint::Available(annot) => {
          let range = self.range(&annot.loc);
          // `x?: T`: the binding ends before the `?`.
          let mut suffix_start = range.start;
          if optional
            && let Some(at) = self.prev_significant(range.start)
              && self.source.as_bytes()[at as usize] == b'?' {
                suffix_start = at;
              }
          self.binding_suffix(start, suffix_start, range.end, in_param);
          let end = self
            .prev_significant(suffix_start)
            .map_or(suffix_start, |i| i + 1);
          self.facts.annotations.push(AnnotationFact {
            start,
            end,
            annotation: Some(range),
            optional,
          });
        },
        ast::types::AnnotationOrHint::Missing(_) if optional => {
          let end = self.end(pattern.loc());
          if let Some(at) = self.prev_significant(end)
            && self.source.as_bytes()[at as usize] == b'?' {
              self.binding_suffix(start, at, at + 1, in_param);
              let end = self.prev_significant(at).map_or(at, |i| i + 1);
              self.facts.annotations.push(AnnotationFact {
                start,
                end,
                annotation: None,
                optional: true,
              });
            }
        },
        ast::types::AnnotationOrHint::Missing(_) => {},
      }
    }
    match pattern {
      ast::pattern::Pattern::Object { inner, .. } if inner.optional => {
        self.optional_pattern(pattern);
      },
      ast::pattern::Pattern::Array { inner, .. } if inner.optional => {
        self.optional_pattern(pattern);
      },
      ast::pattern::Pattern::Identifier { inner, .. } if inner.optional => {
        let from = self.end(&inner.name.loc);
        let len = self.bytes.len() as u32;
        self.blank_question(from, len);
      },
      _ => {},
    }
    ast_visitor::pattern_default(self, kind, pattern)
  }
}

/// A match case body: an expression (match expressions) or a statement
/// (match statements).
trait MatchBody {
  fn body_loc(&self) -> &Loc;
  fn visit(&self, blanker: &mut Blanker<'_>);
  fn is_block(&self) -> bool;
}

impl MatchBody for ast::expression::Expression<Loc, Loc> {
  fn body_loc(&self) -> &Loc {
    (**self).loc()
  }
  fn visit(&self, blanker: &mut Blanker<'_>) {
    let Ok(()) = blanker.expression(self);
  }
  fn is_block(&self) -> bool {
    false
  }
}

impl MatchBody for ast::statement::Statement<Loc, Loc> {
  fn body_loc(&self) -> &Loc {
    (**self).loc()
  }
  fn visit(&self, blanker: &mut Blanker<'_>) {
    let in_list = std::mem::replace(&mut blanker.in_list, false);
    let Ok(()) = blanker.statement(self);
    blanker.in_list = in_list;
  }
  fn is_block(&self) -> bool {
    matches!(&**self, ast::statement::StatementInner::Block { .. })
  }
}

impl Blanker<'_> {
  /// Rewrites a Flow `match` as an array of the argument and one arrow per
  /// case, with the case's bindings as the arrow's parameters, so every
  /// reference and binding keeps its scope:
  ///
  /// ```text
  /// match (x) { 1 => a, {k: const v} if (v) => b }
  /// [(x),  ({}=1) =>( a), ({k: v})=>((v), b)]
  /// ```
  ///
  /// A constant pattern becomes the default of an empty object pattern
  /// (`{}=1`), so it binds nothing and stays an expression. A statement
  /// case's block becomes the arrow's body (with its guard as an `if`
  /// around it), and a match statement becomes an expression statement.
  /// `after_open_statement`: a match statement follows a statement that
  /// could continue into it, so a `;` goes first. The text grows, so the
  /// source carries an offset map. What has no
  /// such form (bindings inside `|` alternatives, `as` or instance
  /// patterns nested in another pattern, non-block statement bodies) is
  /// unsupported.
  /// Rewrites `match`. An expression becomes an array of the argument and
  /// one arrow per case: `match (x) { P if (g) => e, }` reads
  /// `[(x), (P)=>(   (g), e),]`, where `P` is the case's pattern as the
  /// arrow's parameters (bindings as names, constants as the defaults of
  /// empty object patterns); Flow allows no `await` or `yield` in them. The
  /// lowering makes the array a call the core cannot evaluate. A statement becomes blocks, so `var`, `return`,
  /// `break`, `continue`, `await` and `yield` in its cases keep their
  /// meaning: `match (x) { P if (g) => {...} }` reads
  /// `{    (x) ;{let [P]=0;if (g)   {...}} }`.
  fn convert_match<B: MatchBody>(
    &mut self,
    loc: &Loc,
    m: &ast::match_::Match<Loc, Loc, B>,
    statement: bool,
  ) {
    let range = self.range(loc);
    let keyword = self.range(&m.match_keyword_loc);
    if self
      .source
      .as_bytes()
      .get(keyword.start as usize..keyword.end as usize)
      != Some(b"match")
      || self.source.as_bytes().get(range.end as usize - 1) != Some(&b'}')
    {
      self.unsupported("match in this form", loc);
      return;
    }
    self.blank(keyword.clone());
    self.write(keyword.start, if statement { "{" } else { "[" });
    if statement {
      self.facts.match_statements.push((range.start, range.end));
    } else {
      self.facts.match_expressions.push((range.start, range.end));
    }
    let Ok(()) = self.expression(&m.arg);
    // `(x) {` -> `(x),` or `(x);`
    let len = self.bytes.len() as u32;
    let mut at = self.end(m.arg.loc());
    let open = loop {
      match self.next_significant(at, len) {
        Some(next) if self.bytes[next as usize] == b')' => at = next + 1,
        Some(next) if self.bytes[next as usize] == b'{' => break next,
        _ => {
          self.unsupported("match in this form", loc);
          return;
        },
      }
    };
    self.write(open, if statement { ";" } else { "," });
    let mut caught_all = false;
    for case in m.cases.iter() {
      if self.error.is_some() {
        return;
      }
      if statement && !case.body.is_block() {
        self.unsupported("match statement cases without a block", &case.loc);
        return;
      }
      let pattern = self.range(case.pattern.loc());
      // A leading `|` before the first alternative.
      let mut pattern_start = pattern.start;
      if let Some(bar) = self.prev_significant(pattern.start)
        && self.source.as_bytes()[bar as usize] == b'|' && bar > open {
          self.blank(bar..bar + 1);
          pattern_start = bar;
        }
      self.insertions.push((
        pattern_start..pattern_start,
        if statement { "{let [" } else { "(" }.into(),
      ));
      // Babel reads no case after an unguarded catch-all.
      if !caught_all {
        if let Err((message, loc)) = validate_match_case(&case.pattern) {
          self.invalid(message, loc);
          return;
        }
        caught_all = case.guard.is_none() && catches_all(&case.pattern);
      }
      if self.match_pattern(&case.pattern, true).is_err() {
        self.unsupported("match patterns in this form", case.pattern.loc());
        return;
      }
      let body = self.range(case.body.body_loc());
      self.facts.match_bodies.push((body.start, body.end));
      let after_pattern = match &case.guard {
        Some(guard) => self.end(guard.loc()),
        None => pattern.end,
      };
      // The guard's location excludes its parentheses.
      let mut after_pattern = after_pattern;
      while let Some(next) = self.next_significant(after_pattern, body.start) {
        if self.source.as_bytes()[next as usize] != b')' {
          break;
        }
        after_pattern = next + 1;
      }
      let Some(arrow) = self.find_token(after_pattern, body.start, "=>") else {
        self.unsupported("match in this form", &case.loc);
        return;
      };
      match &case.guard {
        Some(guard) => {
          let Some(if_kw) = self.find_token(pattern.end, self.start(guard.loc()), "if") else {
            self.unsupported("match in this form", &case.loc);
            return;
          };
          let Ok(()) = self.expression(guard);
          if statement {
            // `P if (g) => {...}` -> `{let [P]=0;if (g)   {...}}`
            self
              .insertions
              .push((pattern.end..pattern.end, "]=0;".into()));
            self.blank(arrow..arrow + 2);
          } else {
            // `P if (g) => e` -> `(P)=>(   (g), e)`
            self.blank(if_kw..if_kw + 2);
            self
              .insertions
              .push((pattern.end..pattern.end, ")=>(".into()));
            self.write(arrow, ", ");
          }
        },
        None => {
          if statement {
            self
              .insertions
              .push((pattern.end..pattern.end, "]=0;".into()));
            self.blank(arrow..arrow + 2);
          } else {
            // `P\n=>e`: the `)` after `P` must not leave a line break before
            // `=>`.
            self.flatten(pattern.end..arrow);
            self.insertions.push((pattern.end..pattern.end, ")".into()));
            self.insertions.push((arrow + 2..arrow + 2, "(".into()));
          }
        },
      }
      case.body.visit(self);
      // The body's location excludes parentheses around it: the case ends
      // after as many `)` as there are `(` between `=>` and the body.
      let mut body = body;
      let mut open_parens = 0;
      let mut at = arrow + 2;
      while let Some(next) = self.next_significant(at, body.start) {
        if self.source.as_bytes()[next as usize] == b'(' {
          open_parens += 1;
        }
        at = next + 1;
      }
      let len = self.bytes.len() as u32;
      for _ in 0..open_parens {
        match self.next_significant(body.end, len) {
          Some(close) if self.source.as_bytes()[close as usize] == b')' => body.end = close + 1,
          _ => break,
        }
      }
      let len = self.bytes.len() as u32;
      let comma = self
        .next_significant(body.end, len)
        .filter(|&i| self.bytes[i as usize] == b',');
      if statement {
        // Close the case's block; a `,` between cases goes.
        self.insertions.push((body.end..body.end, "}".into()));
        if let Some(comma) = comma {
          self.blank(comma..comma + 1);
        }
      } else {
        let text = if comma.is_some() { ")" } else { ")," };
        self.insertions.push((body.end..body.end, text.into()));
      }
    }
    if !statement {
      self.write(range.end - 1, "]");
    }
  }

  /// The offset of `token` as the next significant text after `from`
  /// (before `limit`), if it is.
  fn find_token(&self, from: u32, limit: u32, token: &str) -> Option<u32> {
    let at = self.next_significant(from, limit)?;
    self.source.as_bytes()[at as usize..]
      .starts_with(token.as_bytes())
      .then_some(at)
  }

  /// Rewrites a match pattern as a destructuring pattern (see
  /// `convert_match`). `top`: the pattern is a whole case pattern (the
  /// arrow's parameter list), where `as` and instance patterns may add a
  /// parameter.
  fn match_pattern(
    &mut self,
    pattern: &ast::match_pattern::MatchPattern<Loc, Loc>,
    top: bool,
  ) -> Result<(), ()> {
    use ast::match_pattern::MatchPattern as P;
    let range = self.range(pattern.loc());
    // A parenthesized pattern: a pattern list cannot hold the parentheses.
    self.unparen(range.clone());
    match pattern {
      P::WildcardPattern { .. } => {
        if top {
          self.blank(range);
        } else {
          self.insertions.push((range, "{}".into()));
        }
      },
      P::NumberPattern { .. }
      | P::BigIntPattern { .. }
      | P::StringPattern { .. }
      | P::BooleanPattern { .. }
      | P::NullPattern { .. }
      | P::UnaryPattern { .. }
      | P::IdentifierPattern { .. }
      | P::MemberPattern { .. } => {
        self
          .insertions
          .push((range.start..range.start, "{}=".into()));
      },
      P::BindingPattern { inner, .. } => {
        let id = self.start(&inner.id.loc);
        self.blank(range.start..id);
      },
      P::ObjectPattern { inner, .. } => self.match_object(inner)?,
      P::ArrayPattern { inner, .. } => {
        for element in inner.elements.iter() {
          self.match_pattern(&element.pattern, false)?;
        }
        if let Some(rest) = &inner.rest {
          self.match_rest(rest);
        }
      },
      P::OrPattern { .. } => {
        // Alternatives bind nothing (Flow rejects bindings in them): the
        // pattern becomes the default of an empty object pattern, a
        // sequence of the alternatives as values.
        self
          .insertions
          .push((range.start..range.start, "{}=(".into()));
        self.match_value(pattern, false)?;
        self.insertions.push((range.end..range.end, ")".into()));
      },
      // `P as x` where `P` refers to nothing: only the binding is left
      // (`_ as x`, `{k: 'a'} as const x`, at the top or nested).
      P::AsPattern { inner, .. } if refers_to_nothing(&inner.pattern) => {
        let id = match &inner.target {
          ast::match_pattern::as_pattern::Target::Binding { pattern, .. } => &pattern.id.loc,
          ast::match_pattern::as_pattern::Target::Identifier(id) => &id.loc,
        };
        let id = self.start(id);
        self.blank(range.start..id);
      },
      P::AsPattern { inner, .. } if top => {
        self.match_pattern(&inner.pattern, true)?;
        let from = self.end(inner.pattern.loc());
        let as_kw = self.find_token(from, range.end, "as").ok_or(())?;
        self.write(as_kw, ", ");
        if let ast::match_pattern::as_pattern::Target::Binding { pattern, .. } = &inner.target {
          let id = self.start(&pattern.id.loc);
          let kind = self.next_significant(as_kw + 2, id).ok_or(())?;
          self.blank(kind..id);
        }
      },
      P::InstancePattern { inner, .. } if top => {
        use ast::match_pattern::InstancePatternConstructor as C;
        let constructor = match &inner.constructor {
          C::IdentifierConstructor(ident) => self.range(&ident.loc),
          C::MemberConstructor(member) => self.range(&member.loc),
        };
        self
          .insertions
          .push((constructor.start..constructor.start, "{}=".into()));
        self
          .insertions
          .push((constructor.end..constructor.end, ",".into()));
        self.match_object(&inner.properties.1)?;
      },
      P::AsPattern { .. } | P::InstancePattern { .. } => return Err(()),
    }
    Ok(())
  }

  /// Blanks the parentheses around `range`, as many pairs as there are.
  fn unparen(&mut self, mut range: Range<u32>) {
    let len = self.bytes.len() as u32;
    while let (Some(open), Some(close)) = (
      self.prev_significant(range.start),
      self.next_significant(range.end, len),
    ) {
      let bytes = self.source.as_bytes();
      if bytes[open as usize] != b'(' || bytes[close as usize] != b')' {
        break;
      }
      self.blank(open..open + 1);
      self.blank(close..close + 1);
      range = open..close + 1;
    }
  }

  /// Rewrites a match pattern that binds nothing (an `|` alternative) as
  /// the value it matches: constants stay, `_` becomes `0`, arrays and
  /// objects hold their elements' values, a bare `...` is blanked, and
  /// alternatives are joined by `,` in a parenthesized sequence.
  fn match_value(
    &mut self,
    pattern: &ast::match_pattern::MatchPattern<Loc, Loc>,
    nested: bool,
  ) -> Result<(), ()> {
    use ast::match_pattern::MatchPattern as P;
    let range = self.range(pattern.loc());
    match pattern {
      P::WildcardPattern { .. } => {
        let at = self.next_significant(range.start, range.end).ok_or(())?;
        if self.source.as_bytes()[at as usize] != b'_' || at + 1 != range.end {
          return Err(());
        }
        self.write(at, "0");
      },
      P::NumberPattern { .. }
      | P::BigIntPattern { .. }
      | P::StringPattern { .. }
      | P::BooleanPattern { .. }
      | P::NullPattern { .. }
      | P::UnaryPattern { .. }
      | P::IdentifierPattern { .. }
      | P::MemberPattern { .. } => {},
      P::ArrayPattern { inner, .. } => {
        for element in inner.elements.iter() {
          self.match_value(&element.pattern, true)?;
        }
        if let Some(rest) = &inner.rest {
          if rest.argument.is_some() {
            return Err(());
          }
          self.blank(self.range(&rest.loc));
        }
      },
      P::ObjectPattern { inner, .. } => {
        use ast::match_pattern::object_pattern::Property;
        for property in inner.properties.iter() {
          match property {
            Property::Valid { property, .. } if !property.shorthand => {
              self.match_value(&property.pattern, true)?
            },
            _ => return Err(()),
          }
        }
        if let Some(rest) = &inner.rest {
          if rest.argument.is_some() {
            return Err(());
          }
          self.blank(self.range(&rest.loc));
        }
      },
      P::OrPattern { inner, .. } => {
        // A leading `|` is part of the pattern.
        if self.source.as_bytes()[range.start as usize] == b'|' {
          self.blank(range.start..range.start + 1);
        }
        // Inside an array or object, the sequence needs parentheses.
        if nested {
          self.insertions.push((range.start..range.start, "(".into()));
          self.insertions.push((range.end..range.end, ")".into()));
        }
        for alternative in inner.patterns.iter() {
          self.match_value(alternative, true)?;
        }
        for pair in inner.patterns.windows(2) {
          // `(a) | b`: the alternatives' locations exclude their parentheses.
          let mut from = self.end(pair[0].loc());
          let to = self.start(pair[1].loc());
          while let Some(close) = self.find_token(from, to, ")") {
            from = close + 1;
          }
          let bar = self.find_token(from, to, "|").ok_or(())?;
          self.write(bar, ",");
        }
      },
      P::BindingPattern { .. } | P::AsPattern { .. } | P::InstancePattern { .. } => {
        return Err(());
      },
    }
    Ok(())
  }

  fn match_object(
    &mut self,
    object: &ast::match_pattern::ObjectPattern<Loc, Loc>,
  ) -> Result<(), ()> {
    use ast::match_pattern::object_pattern::Property;
    for property in object.properties.iter() {
      match property {
        Property::Valid { property, .. } => self.match_pattern(&property.pattern, false)?,
        Property::InvalidShorthand { .. } => return Err(()),
      }
    }
    if let Some(rest) = &object.rest {
      self.match_rest(rest);
    }
    Ok(())
  }

  /// `...const rest` -> `...rest`; a bare `...` is blanked.
  fn match_rest(&mut self, rest: &ast::match_pattern::RestPattern<Loc, Loc>) {
    let range = self.range(&rest.loc);
    match &rest.argument {
      Some((_, binding)) => {
        let id = self.start(&binding.id.loc);
        self.blank(range.start + 3..id);
      },
      None => self.blank(range),
    }
  }

  /// SWC reads arrow parameters as expressions and converts them, which
  /// spans them differently from function parameters: an object or array
  /// pattern does not cover its annotation, a name with an annotation and a
  /// `?` or a default covers the annotation, and a rest element with an
  /// annotation starts at `...`. This replaces the binding suffixes the
  /// arrow's parameters recorded (from `suffixes_before` on).
  fn arrow_param_spans(
    &mut self,
    function: &ast::function::Function<Loc, Loc>,
    suffixes_before: usize,
  ) {
    let mut direct = Vec::new();
    for param in function.params.params.iter() {
      if let ast::function::Param::RegularParam {
        argument, default, ..
      } = param
      {
        direct.push((argument, default.is_some(), false));
      }
    }
    if let Some(rest) = &function.params.rest {
      direct.push((&rest.argument, false, true));
    }
    for (pattern, has_default, is_rest) in direct {
      let start = self.start(pattern.loc());
      let Some(index) = self.facts.binding_suffixes[suffixes_before..]
        .iter()
        .position(|s| s.start == start)
        .map(|i| i + suffixes_before)
      else {
        continue;
      };
      let suffix = self.facts.binding_suffixes[index];
      match pattern {
        _ if is_rest => {
          // The rest element starts at `...`.
          if let Some(dots) = self.prev_significant(start)
            && self.source.as_bytes()[dots as usize] == b'.' {
              self.facts.prefixes.push((start, dots - 2));
            }
        },
        ast::pattern::Pattern::Identifier { inner, .. } => {
          self.facts.binding_suffixes.remove(index);
          let annotated = matches!(inner.annot, ast::types::AnnotationOrHint::Available(_));
          if annotated && (inner.optional || has_default) {
            let name = self.range(&inner.name.loc);
            self
              .facts
              .name_spans
              .push((name.start, name.end, suffix.extended));
          }
        },
        _ => {
          self.facts.binding_suffixes.remove(index);
        },
      }
    }
  }

  /// `{a}?: T` / `[a]?: T` in a declaration signature: blank the `?` after
  /// the closing bracket.
  fn optional_pattern(&mut self, pattern: &ast::pattern::Pattern<Loc, Loc>) {
    let range = self.range(pattern.loc());
    // The pattern's location ends after its annotation; find the `?` after
    // the matching bracket by scanning the significant bytes.
    let mut depth = 0i32;
    let mut i = range.start;
    while i < range.end {
      if let Some((_, end)) = self.comment_at(i) {
        i = end;
        continue;
      }
      match self.source.as_bytes()[i as usize] {
        b'{' | b'[' | b'(' => depth += 1,
        b'}' | b']' | b')' => {
          depth -= 1;
          if depth == 0 {
            self.blank_question(i + 1, range.end);
            return;
          }
        },
        b'\'' | b'"' | b'`' => {
          // Strings in default values: skip to the closing quote.
          let quote = self.source.as_bytes()[i as usize];
          i += 1;
          while i < range.end && self.source.as_bytes()[i as usize] != quote {
            if self.source.as_bytes()[i as usize] == b'\\' {
              i += 1;
            }
            i += 1;
          }
        },
        _ => {},
      }
      i += 1;
    }
  }
}

/// The end of a class property key, for the `?` that may follow it.
fn object_key_end(
  blanker: &Blanker<'_>,
  key: &ast::expression::object::Key<Loc, Loc>,
) -> Option<u32> {
  Some(blanker.end(object_key_loc(key)))
}

fn object_key_loc(key: &ast::expression::object::Key<Loc, Loc>) -> &Loc {
  use ast::expression::object::Key;
  match key {
    Key::Identifier(ident) => &ident.loc,
    Key::StringLiteral((loc, _)) => loc,
    Key::NumberLiteral((loc, _)) => loc,
    Key::BigIntLiteral((loc, _)) => loc,
    Key::PrivateName(name) => &name.loc,
    Key::Computed(computed) => &computed.loc,
  }
}

/// The checks Babel makes on a `match` case pattern (hermes-parser's
/// `TransformMatchSyntax`) and Flow's parser does not, with Babel's messages:
/// the first failing one and where.
fn validate_match_case(
  pattern: &ast::match_pattern::MatchPattern<Loc, Loc>,
) -> Result<(), (String, &Loc)> {
  fn binding<'p>(
    kind: &ast::VariableKind,
    name: &str,
    loc: &'p Loc,
    seen: &mut rustc_hash::FxHashSet<String>,
  ) -> Result<(), (String, &'p Loc)> {
    if !seen.insert(name.to_owned()) {
      return Err((
        format!("Duplicate variable name '{name}' in match case pattern."),
        loc,
      ));
    }
    if matches!(kind, ast::VariableKind::Var) {
      return Err((
        "'var' bindings are not allowed. Use 'const' or 'let'.".to_owned(),
        loc,
      ));
    }
    Ok(())
  }
  fn key_name(key: &ast::match_pattern::object_pattern::Key<Loc, Loc>) -> String {
    use ast::match_pattern::object_pattern::Key;
    match key {
      Key::Identifier(id) => id.name.to_string(),
      Key::StringLiteral((_, literal)) => literal.value.to_string(),
      Key::NumberLiteral((_, literal)) => js_number(literal.value),
      Key::BigIntLiteral((_, literal)) => literal.raw.to_string(),
    }
  }
  fn object<'p>(
    object: &'p ast::match_pattern::ObjectPattern<Loc, Loc>,
    seen: &mut rustc_hash::FxHashSet<String>,
  ) -> Result<usize, (String, &'p Loc)> {
    use ast::match_pattern::object_pattern::Property;
    let mut names = rustc_hash::FxHashSet::default();
    let mut bound = 0;
    for property in object.properties.iter() {
      if let Property::Valid { property, .. } = property {
        let name = key_name(&property.key);
        if !names.insert(name.clone()) {
          return Err((
            format!("Duplicate property name '{name}' in match object pattern."),
            property.pattern.loc(),
          ));
        }
        bound += walk(&property.pattern, seen)?;
      }
    }
    Ok(bound + rest(&object.rest, seen)?)
  }
  fn rest<'p>(
    rest: &'p Option<ast::match_pattern::RestPattern<Loc, Loc>>,
    seen: &mut rustc_hash::FxHashSet<String>,
  ) -> Result<usize, (String, &'p Loc)> {
    match rest.as_ref().and_then(|rest| rest.argument.as_ref()) {
      Some((loc, pattern)) => binding(&pattern.kind, &pattern.id.name, loc, seen).map(|()| 1),
      None => Ok(0),
    }
  }
  // The bindings `pattern` introduces.
  fn walk<'p>(
    pattern: &'p ast::match_pattern::MatchPattern<Loc, Loc>,
    seen: &mut rustc_hash::FxHashSet<String>,
  ) -> Result<usize, (String, &'p Loc)> {
    use ast::match_pattern::MatchPattern as P;
    match pattern {
      P::UnaryPattern { inner, .. } => {
        let zero = match &inner.argument.1 {
          ast::match_pattern::unary_pattern::Argument::NumberLiteral(number) => number.value == 0.0,
          ast::match_pattern::unary_pattern::Argument::BigIntLiteral(_) => false,
        };
        if zero {
          return Err((
            "'+0' and '-0' are not yet supported in match unary patterns.".to_owned(),
            pattern.loc(),
          ));
        }
        Ok(0)
      },
      P::BindingPattern { inner, .. } => {
        binding(&inner.kind, &inner.id.name, pattern.loc(), seen).map(|()| 1)
      },
      P::ObjectPattern { inner, .. } => object(inner, seen),
      P::ArrayPattern { inner, .. } => {
        let mut bound = 0;
        for element in inner.elements.iter() {
          bound += walk(&element.pattern, seen)?;
        }
        Ok(bound + rest(&inner.rest, seen)?)
      },
      P::InstancePattern { inner, .. } => object(&inner.properties.1, seen),
      P::AsPattern { inner, .. } => {
        if matches!(inner.pattern, P::BindingPattern { .. }) {
          return Err((
            "Match 'as' patterns are not allowed directly on binding patterns.".to_owned(),
            pattern.loc(),
          ));
        }
        let bound = walk(&inner.pattern, seen)?;
        let (kind, name) = match &inner.target {
          ast::match_pattern::as_pattern::Target::Binding { pattern, .. } => {
            (pattern.kind, &pattern.id.name)
          },
          ast::match_pattern::as_pattern::Target::Identifier(id) => {
            (ast::VariableKind::Const, &id.name)
          },
        };
        binding(&kind, name, pattern.loc(), seen)?;
        Ok(bound + 1)
      },
      P::OrPattern { inner, .. } => {
        for alternative in inner.patterns.iter() {
          if walk(alternative, seen)? > 0 {
            return Err((
              "Bindings in match 'or' patterns are not yet supported.".to_owned(),
              pattern.loc(),
            ));
          }
        }
        Ok(0)
      },
      P::WildcardPattern { .. }
      | P::NumberPattern { .. }
      | P::BigIntPattern { .. }
      | P::StringPattern { .. }
      | P::BooleanPattern { .. }
      | P::NullPattern { .. }
      | P::IdentifierPattern { .. }
      | P::MemberPattern { .. } => Ok(0),
    }
  }
  walk(pattern, &mut rustc_hash::FxHashSet::default()).map(|_| ())
}

/// Whether a match pattern matches every value (Babel's analysis gives it
/// no condition): a wildcard, a binding, `as` over one, or `|` with one.
fn catches_all(pattern: &ast::match_pattern::MatchPattern<Loc, Loc>) -> bool {
  use ast::match_pattern::MatchPattern as P;
  match pattern {
    P::WildcardPattern { .. } | P::BindingPattern { .. } => true,
    P::AsPattern { inner, .. } => catches_all(&inner.pattern),
    P::OrPattern { inner, .. } => inner.patterns.iter().any(catches_all),
    _ => false,
  }
}

/// `String(value)` in JavaScript (`Number::toString`), for the numbers
/// object keys spell.
fn js_number(value: f64) -> String {
  if value.is_nan() {
    "NaN".to_owned()
  } else if value.is_infinite() {
    if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned()
  } else if value == 0.0 {
    "0".to_owned()
  } else {
    dragonbox_ecma::Buffer::new()
      .format_finite(value)
      .to_owned()
  }
}

/// Whether a match pattern binds no name and refers to none (wildcards,
/// literals, and arrays, objects and `|` alternatives of them), so dropping
/// it loses no binding or reference.
fn refers_to_nothing(pattern: &ast::match_pattern::MatchPattern<Loc, Loc>) -> bool {
  use ast::match_pattern::MatchPattern as P;
  use ast::match_pattern::object_pattern::Property;
  match pattern {
    P::WildcardPattern { .. }
    | P::NumberPattern { .. }
    | P::BigIntPattern { .. }
    | P::StringPattern { .. }
    | P::BooleanPattern { .. }
    | P::NullPattern { .. }
    | P::UnaryPattern { .. } => true,
    P::ArrayPattern { inner, .. } => {
      inner
        .elements
        .iter()
        .all(|element| refers_to_nothing(&element.pattern))
        && inner
          .rest
          .as_ref()
          .is_none_or(|rest| rest.argument.is_none())
    },
    P::ObjectPattern { inner, .. } => {
      inner.properties.iter().all(|property| match property {
        Property::Valid { property, .. } => {
          !property.shorthand && refers_to_nothing(&property.pattern)
        },
        Property::InvalidShorthand { .. } => false,
      }) && inner
        .rest
        .as_ref()
        .is_none_or(|rest| rest.argument.is_none())
    },
    P::OrPattern { inner, .. } => inner.patterns.iter().all(refers_to_nothing),
    P::IdentifierPattern { .. }
    | P::MemberPattern { .. }
    | P::BindingPattern { .. }
    | P::AsPattern { .. }
    | P::InstancePattern { .. } => false,
  }
}

/// Where the class member `elem` is.
fn class_element_loc(elem: &ast::class::BodyElement<Loc, Loc>) -> &Loc {
  use ast::class::BodyElement as B;
  match elem {
    B::Property(prop) => &prop.loc,
    B::PrivateField(prop) => &prop.loc,
    B::DeclareMethod(method) => &method.loc,
    B::IndexSignature(indexer) => &indexer.loc,
    B::Method(method) => &method.loc,
    B::StaticBlock(block) => &block.loc,
    B::AbstractMethod(method) => &method.loc,
    B::AbstractProperty(prop) => &prop.loc,
  }
}

/// Whether the class member `elem` is blanked whole (see `class_element`).
fn is_blanked_class_element(elem: &ast::class::BodyElement<Loc, Loc>) -> bool {
  use ast::class::BodyElement as B;
  match elem {
    B::Property(prop) => matches!(prop.value, ast::class::property::Value::Declared),
    B::PrivateField(prop) => matches!(prop.value, ast::class::property::Value::Declared),
    B::DeclareMethod(_) | B::IndexSignature(_) => true,
    _ => false,
  }
}

/// For a field whose initializer the next member could continue (no `;`
/// after it), where it ends.
fn open_field_end(blanker: &Blanker<'_>, elem: &ast::class::BodyElement<Loc, Loc>) -> Option<u32> {
  use ast::class::BodyElement as B;
  let (loc, initialized) = match elem {
    B::Property(prop) => (
      &prop.loc,
      matches!(prop.value, ast::class::property::Value::Initialized(_)),
    ),
    B::PrivateField(prop) => (
      &prop.loc,
      matches!(prop.value, ast::class::property::Value::Initialized(_)),
    ),
    _ => return None,
  };
  let end = blanker.end(loc);
  let last = blanker.prev_significant_original(end)?;
  (initialized && blanker.source.as_bytes()[last as usize] != b';').then_some(last + 1)
}

/// Whether `stmt` is a string literal statement (a directive at the start
/// of a program or function body).
fn is_string_statement(stmt: &ast::statement::Statement<Loc, Loc>) -> bool {
  matches!(
    &**stmt,
    ast::statement::StatementInner::Expression { inner, .. }
      if matches!(&*inner.expression, ast::expression::ExpressionInner::StringLiteral { .. })
  )
}

fn is_blanked_statement(stmt: &ast::statement::Statement<Loc, Loc>) -> bool {
  use ast::statement::StatementInner as S;
  match &**stmt {
    S::TypeAlias { .. }
    | S::OpaqueType { .. }
    | S::InterfaceDeclaration { .. }
    | S::DeclareClass { .. }
    | S::DeclareComponent { .. }
    | S::DeclareEnum { .. }
    | S::DeclareExportDeclaration { .. }
    | S::DeclareFunction { .. }
    | S::DeclareInterface { .. }
    | S::DeclareModule { .. }
    | S::DeclareModuleExports { .. }
    | S::DeclareNamespace { .. }
    | S::DeclareTypeAlias { .. }
    | S::DeclareOpaqueType { .. }
    | S::DeclareVariable { .. } => true,
    S::ExportNamedDeclaration { inner, .. } => {
      inner.export_kind == ast::statement::ExportKind::ExportType
        || inner.declaration.as_ref().is_some_and(is_type_declaration)
    },
    // A bodyless `component C();` is not type-only: Hermes and Babel reject it
    // (`component_declaration` refuses it), and with a line break after
    // `component` they read runtime statements.
    _ => false,
  }
}

/// Whether an exported declaration is type-only (`export type T = ...`,
/// `export interface I {}`, `export opaque type O = ...`).
fn is_type_declaration(stmt: &ast::statement::Statement<Loc, Loc>) -> bool {
  use ast::statement::StatementInner as S;
  matches!(
    &**stmt,
    S::TypeAlias { .. } | S::OpaqueType { .. } | S::InterfaceDeclaration { .. }
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  /// `OffsetMap::original` against a walk over every edit, at every offset.
  #[test]
  fn offset_map_matches_a_walk_over_the_edits() {
    fn walk(map: &OffsetMap, offset: u32) -> u32 {
      let mut shift: i64 = 0;
      for &(new_start, new_len, old_start, old_len) in &map.edits {
        if offset < new_start {
          break;
        }
        if offset < new_start + new_len {
          return old_start + (offset - new_start).min(old_len);
        }
        shift = i64::from(new_start + new_len) - i64::from(old_start + old_len);
      }
      (i64::from(offset) - shift) as u32
    }
    for source in [
      "hook useA(x: number): number { return x; }\nhook useB() {}\n",
      "const m = match (k) { 1 | 2 => 'a', [const a, ...] => a, {b: 1, ...const c} => c, _ => 'z' };",
      "match (x) { 1 => { f(); }, _ => {} }\nconst n = match (y) { _ => match (z) { _ => 0 } };",
      "hook useC(){}hook useD(){}const q = match(a){_=>1};",
    ] {
      let flow = to_javascript(source).unwrap();
      let map = flow.map.as_ref().expect("a length-changing rewrite");
      for offset in 0..=flow.text.len() as u32 + 1 {
        assert_eq!(map.original(offset), walk(map, offset), "{source} at {offset}");
      }
    }
  }

  #[test]
  fn the_cached_read_is_the_read() {
    let a = "hook useA(x: number): number { return x; }\nconst m = match (k) { 1 | _ => 2 };\n";
    let b = "type T = number;\nexport component C(x: T) { return x; }\n";
    for source in [a, a, b, a, b, b] {
      let cached = to_javascript_cached(source).unwrap();
      let fresh = to_javascript(source).unwrap();
      assert_eq!(cached.text, fresh.text);
      assert_eq!(format!("{:?}", cached.map), format!("{:?}", fresh.map));
      assert_eq!(format!("{:?}", cached.facts), format!("{:?}", fresh.facts));
    }
    assert!(to_javascript_cached("const = 1;").is_err());
    // An error is not remembered, and evicts nothing it should not.
    assert_eq!(
      to_javascript_cached(b).unwrap().text,
      to_javascript(b).unwrap().text
    );
  }

  #[test]
  fn each_thread_remembers_its_own_read() {
    let sources: Vec<String> = (0..4)
      .map(|i| format!("type T{i} = number;\nexport component C{i}(x: T{i}) {{ return x; }}\n"))
      .collect();
    std::thread::scope(|scope| {
      for (i, _) in sources.iter().enumerate() {
        let sources = &sources;
        scope.spawn(move || {
          for round in 0..50 {
            let source = &sources[(i + round) % sources.len()];
            let cached = to_javascript_cached(source).unwrap();
            assert_eq!(cached.text, to_javascript(source).unwrap().text);
            assert_eq!(cached.text.len(), source.len());
          }
        });
      }
    });
  }

  fn js(source: &str) -> String {
    let out = to_javascript(source).unwrap_or_else(|error| panic!("{source}: {error:?}"));
    if out.map.is_none() {
      assert_eq!(out.text.len(), source.len(), "{source}");
    }
    out.text
  }

  #[test]
  fn blanks_annotations_and_type_declarations() {
    for (flow, expected) in [
      ("const x: number = 1;", "const x         = 1;"),
      (
        "function f(x: T, y?: U): V {}",
        "function f(x   , y    )    {}",
      ),
      ("type A = B;\nlet z;", "           \nlet z;"),
      ("f<T>(x); new C<T>();", "f   (x); new C   ();"),
      (
        "const g = <T>(x: T): T => x;",
        "const g =    (x   )    => x;",
      ),
      ("const c = (x: any);", "const c = (x     );"),
      ("const d = x as T;", "const d = x     ;"),
      ("const e = (x) as T;", "const e = (x)     ;"),
      (
        "const h = (x): {\n a: T\n} => x;",
        "const h = (x)            => x;",
      ),
      (
        "() => {\nreturn <T,\n>(x) => x;}",
        "() => {\nreturn      (x) => x;}",
      ),
      ("const e = ((x): T);", "const e = ((x)   );"),
      ("const e = (x satisfies T);", "const e = (x            );"),
      (
        "class A<+T> extends B<T> implements I { +p: T; q?: number = 1; }",
        "class A     extends B                 {  p   ; q          = 1; }",
      ),
      ("function f(this: T, x) {}", "function f(         x) {}"),
      (
        "function f(x): %checks { return !!x; }",
        "function f(x)          { return !!x; }",
      ),
      ("export type {A} from 'a';", "                         "),
      (
        "import {type A, typeof B, C} from 'x';",
        "import {     A,        B, C} from 'x';",
      ),
      ("import type D from 'y';", "import      D from 'y';"),
      ("<C<T> a={1} />;", "<C    a={1} />;"),
    ] {
      assert_eq!(js(flow), expected, "{flow}");
    }
  }

  #[test]
  fn keeps_comments_and_line_breaks_inside_blanked_syntax() {
    assert_eq!(
      js("const x: /* c */ number\n = 1;"),
      "const x  /* c */       \n = 1;"
    );
    assert_eq!(js("const x: { a: 'é' } = 1;"), "const x              = 1;");
    assert_eq!(js("type A = {\u{2028}};"), "          \u{2028}  ");
  }

  #[test]
  fn guards_the_next_statement_after_a_blanked_one() {
    assert_eq!(js("a\ntype A = B\n(c)"), "a\n;         \n(c)");
    assert_eq!(js("a;\ntype A = B\n(c)"), "a;\n          \n(c)");
  }

  #[test]
  fn rewrites_enums_components_and_hooks() {
    assert_eq!(js("enum E {A, B}"), "let  E=[ ,] ;");
    assert_eq!(
      js("enum E of string {A = 'a', B = 'b',\n}\n(x)"),
      "let  E=[              'a',     'b']\n;\n(x)"
    );
    assert_eq!(js("enum E {}"), "let  E=[]");
    // No byte is left for a `;`: one is inserted where the next statement
    // would continue the enum, and the map takes it out.
    let compact = to_javascript("enum E of number {A=1} touch();").unwrap();
    assert_eq!(compact.text, "let  E=[            1]; touch();");
    let map = compact.map.unwrap();
    assert_eq!(map.original(22), 22);
    assert_eq!(map.original(24), 23);
    assert_eq!(map.original(compact.text.len() as u32), 31);
    assert_eq!(js("enum E{} f();"), "let  E=0; f();");
    assert_eq!(js("enum E {A}\n[1].map(f);"), "let  E=[];\n[1].map(f);");
    assert!(to_javascript("enum E {A}\nf();").unwrap().map.is_none());
    assert!(to_javascript("enum E {A};").unwrap().map.is_none());
    assert_eq!(
      js("component Foo(a: string, 'data-b' as b = 1, ...rest: R) renders Bar { return a; }"),
      "function  Foo(a        ,             b = 1, ...rest   )             { return a; }"
    );
    let hook = to_javascript("hook useX(a: number) { return a; }").unwrap();
    assert_eq!(hook.text, "function useX(a        ) { return a; }");
    let map = hook.map.unwrap();
    assert_eq!(map.original(0), 0);
    assert_eq!(map.original(9), 5);
    assert_eq!(map.original(hook.text.len() as u32), 34);
  }

  #[test]
  fn rewrites_match_as_arrows_and_blocks_with_the_case_bindings() {
    let out = |source: &str| to_javascript(source).unwrap().text;
    assert_eq!(
      out("const v = match (x) { 1 => 'a', _ => 'b' };"),
      "const v = [     (x) , ({}=1) =>( 'a'), ( ) =>( 'b'), ];"
    );
    assert_eq!(
      out("const v = match (x) { {k: const v} if (v > 1) => v, [const a, ...const r] => a };"),
      "const v = [     (x) , ({k:       v})=>(    (v > 1) ,  v), ([      a, ...      r]) =>( a), ];"
    );
    assert_eq!(
      out("const v = match (x) { | A.B | 'c' => 1 };"),
      "const v = [     (x) , ({}=(  A.B , 'c')) =>( 1), ];"
    );
    // Statements become blocks, so `var`, `return`, `break` and `await`
    // keep their meaning.
    assert_eq!(
      out("match (x) {\n  1 => { f(); }\n  const y if (y) => { g(y); }\n}"),
      "{     (x) ;\n  {let [{}=1]=0;    { f(); }}\n  {let [      y]=0; if (y)    { g(y); }}\n}"
    );
    assert_eq!(
      out("a\nmatch (x) { _ => {}, }"),
      "a\n{     (x) ; {let [ ]=0;    {}}  }"
    );
    // `await` in a statement case stays in the enclosing async function.
    assert_eq!(
      out("async function f() { match (x) { _ => { await g(); } } }"),
      "async function f() { {     (x) ; {let [ ]=0;    { await g(); }} } }"
    );
    let map = to_javascript("const v = match (x) { 1 => 'a' };")
      .unwrap()
      .map
      .unwrap();
    // `x` keeps its offset; `'a'` comes after the inserted `{}=` and `(`.
    assert_eq!(map.original(17), 17);
    assert_eq!(map.original(33), 27);
  }

  /// `to_javascript` bounds nesting itself, so a caller without the front
  /// end's checks (and a test thread's small stack) gets an error, not a
  /// stack overflow.
  #[test]
  fn deep_input_is_too_deep() {
    let source = format!("type T = number; const v = {}a;", "a&&".repeat(200_000));
    assert!(matches!(
      to_javascript(&source),
      Err(FlowError::TooDeep { .. })
    ));
  }

  /// Deep types, qualified names, JSX member names and `match` member
  /// patterns reach the rewrite and
  /// the walk that collects `typeof` names, which checks the stack like the rewrite's, and the deep AST
  /// drops without overflowing.
  #[test]
  fn deep_types_are_read_or_too_deep() {
    for source in [
      format!("const t = typeof x; type T = number{};", "[]".repeat(200_000)),
      format!("const t = typeof x; type T = {}number;", "?".repeat(200_000)),
      format!("type T = typeof a{};", ".b".repeat(1_000_000)),
      format!("const t = typeof x; type T = a{};", ".b".repeat(1_000_000)),
      format!("const t = typeof x; <A{} />;", ".B".repeat(1_000_000)),
      format!("const t = typeof x; const v = match (x) {{ a{} => 1 }};", ".b".repeat(1_000_000)),
    ] {
      assert!(matches!(
        to_javascript(&source),
        Ok(_) | Err(FlowError::TooDeep { .. })
      ));
    }
  }
}
