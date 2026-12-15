//! Output: text edits, inject statements, printing compiled `create` objects, unused-style
//! elimination, and the final splice.

use crate::fx::{HashMap, HashSet};
use std::path::Path;

use crate::fx::IndexMap;
use oxc_ast::AstKind;
use oxc_ast::ast::*;
use oxc_ast_visit::Visit;
use oxc_span::{GetSpan, Span};

use crate::api::create::Created;
use crate::css::Rule;
use crate::diagnostics::Res;
use crate::eval::Scope;
use crate::options::Opts;
use crate::resolve::{EXTENSIONS, matches_file_suffix};
use crate::sourcemap::{InputMap, MapWriter, SourceInfo};
use crate::transform::{Cx, Output, Pass2};
use crate::value::{Val, js_key, js_string, to_js};
use stylex_css::utils::number::to_js_string;

#[derive(Default)]
pub(crate) struct Edits {
  pub(crate) list: Vec<(u32, u32, String)>,
  /// Replaced spans whose text is one primary expression with no top-level comma (printed
  /// objects). The context scan skips scanning their text.
  atoms: HashSet<(u32, u32)>,
}

impl Edits {
  pub(crate) fn replace(&mut self, span: Span, text: String) {
    self.list.push((span.start, span.end, text));
  }
  /// `replace` for text known to be a single primary expression (an object literal we printed).
  pub(crate) fn replace_atom(&mut self, span: Span, text: String) {
    self.atoms.insert((span.start, span.end));
    self.list.push((span.start, span.end, text));
  }
  pub(crate) fn insert(&mut self, at: u32, text: String) {
    self.list.push((at, at, text));
  }
  /// Splices the edits into `code`. Returns the output, the map JSON when `map` is given and,
  /// with `want_edits`, the edits as applied (sorted, none overlapping, reuse marks taken out).
  pub(crate) fn apply(mut self, code: &str, map: Option<MapSpec<'_>>, want_edits: bool) -> Applied {
    // Stable sort keeps insertions at one point in the order they were made.
    self.list.sort_by_key(|(s, e, _)| (*s, *e));
    let reused_in: Vec<Vec<(usize, usize, usize)>> = self
      .list
      .iter_mut()
      .map(|(_, _, t)| take_reused(t))
      .collect();
    let mut cap = code.len();
    for (s, e, t) in &self.list {
      cap = (cap + t.len()).saturating_sub((e - s) as usize);
    }
    let mut out = String::with_capacity(cap);
    let mut edits = vec![];
    let mut map = map.map(|spec| {
      (
        MapWriter::new(code, spec.info, spec.input),
        spec.source_name,
      )
    });
    let mut pos = 0usize;
    for (k, (s, e, t)) in self.list.iter().enumerate() {
      let (s, e) = (*s as usize, *e as usize);
      if s < pos {
        continue; // overlapping edit: the outer one already replaced this range
      }
      match &mut map {
        Some((m, _)) => {
          m.copied(&mut out, pos, s);
          m.generated(&mut out, s, e, t);
        },
        None => {
          out.push_str(&code[pos..s]);
          out.push_str(t);
        },
      }
      if want_edits {
        edits.push(Edit {
          start: s as u32,
          end: e as u32,
          text: t.clone(),
          reused: reused_in[k]
            .iter()
            .filter(|&&(_, from, n)| code.get(from..from + n).is_some())
            .map(|&(o, from, n)| (o as u32, from as u32, n as u32))
            .collect(),
        });
      }
      pos = e;
    }
    let map = match map {
      Some((mut m, name)) => {
        m.copied(&mut out, pos, code.len());
        Some(m.finish(name))
      },
      None => {
        out.push_str(&code[pos..]);
        None
      },
    };
    Applied {
      code: out,
      map,
      edits,
    }
  }
}

/// One applied edit, for js/babel.js: `code[start..end]` became `text`, in which `reused` runs
/// (text offset, source offset, length; bytes) are source text put there as it is.
#[derive(Debug, Clone)]
pub struct Edit {
  pub start: u32,
  pub end: u32,
  pub text: String,
  pub reused: Vec<(u32, u32, u32)>,
}

/// What `Edits::apply` returns.
pub(crate) struct Applied {
  pub(crate) code: String,
  pub(crate) map: Option<String>,
  pub(crate) edits: Vec<Edit>,
}

/// The edits in the original source's offsets when the compiler spliced lowered Flow text, or
/// None when one starts or ends inside text the lowering generated (js/babel.js then reparses
/// the output). An edit around lowered text replaces the original text it came from. Reused
/// runs that are not the original's text are left out.
fn edits_in_source(edits: Vec<Edit>, lowered: Option<&[crate::parse::Seg]>) -> Option<Vec<Edit>> {
  let Some(segs) = lowered else {
    return Some(edits);
  };
  // A lowered offset in copied text, or at the start of generated text (an insertion point).
  let at = |p: u32| -> Option<u32> {
    let i = segs.partition_point(|s| s.out <= p);
    // At the start of generated text, the end of the copied text before the lowered construct:
    // original text between them was lowered away (`export default ` of `export default
    // component C(ref)`), and the construct can be several generated runs (its forwardRef
    // wrapper, then its function, where a hoist goes). An edit that starts or ends there must
    // take none of the construct.
    if i >= 1 && segs[i - 1].generated && segs[i - 1].out == p {
      let mut j = i - 1;
      while j >= 1 && segs[j - 1].generated && segs[j - 1].out + segs[j - 1].len == segs[j].out {
        j -= 1;
      }
      if j >= 1
        && let c = segs[j - 1]
        && c.out + c.len == segs[j].out
      {
        return Some(c.orig + c.len);
      }
    }
    let prev = i.checked_sub(1).map(|i| segs[i]);
    match prev {
      None => Some(p),
      Some(s) if !s.generated && p <= s.out + s.len => Some(s.orig + (p - s.out)),
      Some(s) if s.generated && p == s.out => Some(s.orig),
      Some(_) => None,
    }
  };
  let span = |s: u32, e: u32| -> Option<(u32, u32)> {
    let (a, b) = (at(s)?, at(e)?);
    (b >= a).then_some((a, b))
  };
  let same_text = |s: u32, e: u32| span(s, e).filter(|&(a, b)| b - a == e - s);
  edits
    .into_iter()
    .map(|mut ed| {
      let (s, e) = span(ed.start, ed.end)?;
      ed.start = s;
      ed.end = e;
      ed.reused.retain_mut(|r| match same_text(r.1, r.1 + r.2) {
        Some((a, _)) => {
          r.1 = a;
          true
        },
        None => false,
      });
      Some(ed)
    })
    .collect()
}

// Source text the compiler puts into a replacement as it is (an expression or parameter Babel's
// plugin reuses as the source node) is marked `REUSE_START offset REUSE_TEXT text REUSE_END`,
// `offset` being where the text starts in the source. `Edits::apply` removes the marks; the map
// anchors each token of such text at its own source position, as Babel's map marks the source
// nodes it reuses.
const REUSE_START: char = '\u{2}';
const REUSE_TEXT: char = '\u{3}';
const REUSE_END: char = '\u{4}';

/// `code[start..end]`, marked as reused source text. A transform that does not return its edits,
/// or a file that holds a mark character, gets the plain text.
pub(crate) fn reused_text(code: &str, start: usize, end: usize) -> String {
  let Some(text) = code.get(start..end) else {
    return String::new();
  };
  if plain_text(code) {
    return text.to_string();
  }
  format!("{REUSE_START}{start}{REUSE_TEXT}{text}{REUSE_END}")
}

thread_local! {
  /// For the file being compiled: whether marks are wanted (only the edits js/babel.js asks for
  /// read them), and the last text `plain_text` scanned (address, length) with its answer. A file
  /// with many dynamic styles calls `reused_text` thousands of times. `start_marks` resets it.
  static MARKS: std::cell::Cell<(bool, usize, usize, bool)> =
    const { std::cell::Cell::new((true, 0, 0, false)) };
}

/// Whether `reused_text` gives plain text for `code`: marks are not wanted, or `code` holds a
/// mark character.
fn plain_text(code: &str) -> bool {
  let (at, len) = (code.as_ptr() as usize, code.len());
  MARKS.with(|m| {
    let (want, a, l, marked) = m.get();
    if !want || (a, l) == (at, len) {
      return !want || marked;
    }
    let marked = memchr::memchr3(
      REUSE_START as u8,
      REUSE_TEXT as u8,
      REUSE_END as u8,
      code.as_bytes(),
    )
    .is_some();
    m.set((want, at, len, marked));
    marked
  })
}

/// Resets `plain_text` at the start of a transform (a later file's text can reuse the address of
/// an earlier one). `want`: the transform returns its edits.
pub(crate) fn start_marks(want: bool) {
  MARKS.with(|m| m.set((want, 0, 0, false)));
}

/// `t` without reuse marks.
pub(crate) fn without_reuse_marks(t: &str) -> String {
  let mut t = t.to_string();
  take_reused(&mut t);
  t
}

/// Removes the reuse marks from `t`. Returns the reused runs: (offset in the new `t`, source
/// offset, length).
fn take_reused(t: &mut String) -> Vec<(usize, usize, usize)> {
  if !t.contains(REUSE_START) {
    return vec![];
  }
  let mut out = String::with_capacity(t.len());
  let mut runs = vec![];
  let mut rest = t.as_str();
  while let Some(i) = rest.find(REUSE_START) {
    out.push_str(&rest[..i]);
    let after = &rest[i + 1..];
    let (Some(j), Some(k)) = (after.find(REUSE_TEXT), after.find(REUSE_END)) else {
      rest = after;
      continue;
    };
    if j > k {
      rest = after;
      continue;
    }
    let text = &after[j + 1..k];
    if let Ok(from) = after[..j].parse::<usize>() {
      runs.push((out.len(), from, text.len()));
    }
    out.push_str(text);
    rest = &after[k + 1..];
  }
  out.push_str(rest);
  *t = out;
  runs
}

/// What `Edits::apply` needs to build a map.
pub(crate) struct MapSpec<'s> {
  pub(crate) source_name: &'s str,
  pub(crate) info: SourceInfo<'s>,
  pub(crate) input: Option<InputMap>,
}

/// Babel's `sourceFileName`: the file's base name, or `unknown`.
fn source_file_name(opts: &Opts) -> String {
  match opts.filename.as_deref() {
    Some(f) if !f.is_empty() => Path::new(f)
      .file_name()
      .map(|n| n.to_string_lossy().into_owned())
      .unwrap_or_else(|| "unknown".into()),
    _ => "unknown".into(),
  }
}

/// One walk over the program: identifier spans for map names, and the syntactic context of
/// every replaced expression, so spliced text never changes how the code around it parses.
struct Scan<'a, 'e> {
  idents: Option<Vec<(u32, u32)>>,
  code: &'e str,
  texts: Vec<&'e str>,
  atoms: &'e HashSet<(u32, u32)>,
  /// Replaced span -> edit index (non-empty replacements only).
  targets: HashMap<(u32, u32), usize>,
  /// Statement-removal span -> edit index (empty replacements).
  removals: HashMap<(u32, u32), usize>,
  stack: Vec<AstKind<'a>>,
  /// Bit per source offset: some target starts there. Skips the map lookup for most nodes.
  starts: Vec<u64>,
  /// Starts of statements whose previous sibling may continue into them (no `;`).
  open_before: HashSet<u32>,
  fixes: Vec<(usize, Fix)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fix {
  /// Wrap the text in parentheses.
  Paren,
  /// Prefix `;` so the text does not continue the previous statement.
  Semi,
  /// Both.
  SemiParen,
  /// Leave an empty line where a statement was removed.
  Newline,
}

/// A comment ends the line above `start`, and a comment follows `end` on its line.
fn comment_above_and_after(program: &Program<'_>, code: &str, start: u32, end: u32) -> bool {
  let after = code[end as usize..].trim_start_matches([' ', '\t']);
  if !(after.starts_with("//") || after.starts_with("/*")) {
    return false;
  }
  let before = code[..start as usize].trim_end_matches([' ', '\t']);
  let Some(prev_line) = before.strip_suffix('\n') else {
    return false;
  };
  let prev_end = prev_line.trim_end_matches([' ', '\t', '\r']).len() as u32;
  let i = program.comments.partition_point(|c| c.span.end < prev_end);
  program
    .comments
    .get(i)
    .is_some_and(|c| c.span.end == prev_end)
}

/// A removed last statement with a comment after it on its line: Babel moves the comment to the
/// previous statement and spaces it by the file's lines, so two or more line breaks there print
/// a blank line. The output keeps only the breaks before the removed text, so it needs one more
/// when those are fewer than two.
fn far_comment_after_removed_last(program: &Program<'_>, code: &str, start: u32, end: u32) -> bool {
  if program.body.last().is_none_or(|st| st.span().end != end) {
    return false;
  }
  let after = &code[end as usize..];
  let rest = after.trim_start_matches([' ', '\t']);
  if !(rest.starts_with("//") || rest.starts_with("/*")) {
    return false;
  }
  let prev_end = code[..start as usize].trim_end().len();
  if prev_end == 0 {
    return false;
  }
  let breaks = |t: &str| t.matches('\n').count();
  let kept = breaks(&code[prev_end..start as usize]);
  let source = kept + breaks(&code[start as usize..end as usize]);
  source >= 2 && kept < 2
}

impl<'a> Scan<'a, '_> {
  fn check_replacement(&mut self, idx: usize, span: Span) {
    let text = self.texts[idx].trim_start();
    let first = text.bytes().next().unwrap_or(b' ');
    // Is the replaced expression the leftmost token of a statement or of an arrow body?
    let mut leftmost = None;
    for k in self.stack.iter().rev() {
      if k.span().start != span.start {
        // A concise arrow body starts after the arrow's own start.
        if let AstKind::ArrowFunctionExpression(a) = k
          && let Some(body) = a.body.as_expression()
          && body.span().start == span.start
        {
          leftmost = Some((true, 0));
        }
        break;
      }
      if let AstKind::ExpressionStatement(es) = k {
        leftmost = Some((false, es.span.start));
        break;
      }
    }
    let parent = self.stack.last().copied();
    let starts_like_statement = first == b'{'
      || text.starts_with("function")
      || text.starts_with("class")
      || text.starts_with("let [");
    let mut paren = leftmost.is_some() && starts_like_statement;
    // Both checks scan the text, so they run only where the parent cares.
    let atom = self.atoms.contains(&(span.start, span.end));
    if !paren && !atom && parent.is_some_and(|p| needs_primary(p, span)) && !is_primary(text) {
      paren = true;
    }
    if !paren && !atom && parent.is_some_and(|p| !comma_ok(p)) && has_top_comma(text) {
      paren = true;
    }
    let lead = if paren { b'(' } else { first };
    let semi = matches!(leftmost, Some((false, start)) if self.open_before.contains(&start))
      && matches!(lead, b'(' | b'[' | b'`' | b'+' | b'-' | b'/');
    match (semi, paren) {
      (true, true) => self.fixes.push((idx, Fix::SemiParen)),
      (true, false) => self.fixes.push((idx, Fix::Semi)),
      (false, true) => self.fixes.push((idx, Fix::Paren)),
      _ => {},
    }
  }

  /// A statement that ends without `;` and could continue into a next line starting with
  /// `(`, `[`, a template or a unary sign.
  fn may_continue(&self, st: &Statement<'_>) -> bool {
    let text = self.code[st.span().start as usize..st.span().end as usize].trim_end();
    if text.ends_with(';') {
      return false;
    }
    match st {
      // `yield` and `return` with no argument end at a line break (restricted productions).
      Statement::ExpressionStatement(e) => {
        !matches!(&e.expression, Expression::YieldExpression(y) if y.argument.is_none())
      },
      Statement::ReturnStatement(r) => r.argument.is_some(),
      Statement::VariableDeclaration(_)
      | Statement::ThrowStatement(_)
      | Statement::ExportDefaultDeclaration(_) => true,
      Statement::ExportDeclaration(e) => {
        matches!(e.declaration, Declaration::VariableDeclaration(_))
      },
      Statement::IfStatement(s) => match &s.alternate {
        Some(alt) => self.may_continue(alt),
        None => self.may_continue(&s.consequent),
      },
      Statement::ForStatement(s) => self.may_continue(&s.body),
      Statement::ForInStatement(s) => self.may_continue(&s.body),
      Statement::ForOfStatement(s) => self.may_continue(&s.body),
      Statement::WhileStatement(s) => self.may_continue(&s.body),
      Statement::WithStatement(s) => self.may_continue(&s.body),
      Statement::LabeledStatement(s) => self.may_continue(&s.body),
      _ => false,
    }
  }
}

impl<'a> Visit<'a> for Scan<'a, '_> {
  fn enter_node(&mut self, kind: AstKind<'a>) {
    if !self.targets.is_empty() {
      let span = kind.span();
      let st = span.start as usize;
      if self
        .starts
        .get(st >> 6)
        .is_some_and(|w| w >> (st & 63) & 1 == 1)
        && let Some(&idx) = self.targets.get(&(span.start, span.end))
        && !matches!(
          kind,
          AstKind::ExpressionStatement(_) | AstKind::ParenthesizedExpression(_)
        )
      {
        self.check_replacement(idx, span);
      }
    }
    self.stack.push(kind);
  }

  fn leave_node(&mut self, _kind: AstKind<'a>) {
    self.stack.pop();
  }

  /// A replaced expression is checked and not entered: nothing inside it survives, and
  /// most of a large file's nodes sit inside its StyleX calls.
  fn visit_expression(&mut self, it: &Expression<'a>) {
    let span = it.span();
    let st = span.start as usize;
    if self
      .starts
      .get(st >> 6)
      .is_some_and(|w| w >> (st & 63) & 1 == 1)
      && let Some(&idx) = self.targets.get(&(span.start, span.end))
    {
      self.check_replacement(idx, span);
      return;
    }
    oxc_ast_visit::walk::walk_expression(self, it);
  }

  fn visit_statements(&mut self, it: &oxc_allocator::Vec<'a, Statement<'a>>) {
    let mut prev: Option<&Statement<'a>> = None;
    for (i, st) in it.iter().enumerate() {
      if let Some(p) = prev
        && self.may_continue(p)
      {
        self.open_before.insert(st.span().start);
        // Removing this statement must not join its neighbours: `a()\n(b)` is one call.
        let sp = st.span();
        if let Some(&idx) = self.removals.get(&(sp.start, sp.end))
          && let Some(next) = it.get(i + 1)
          && matches!(
            self.code.as_bytes()[next.span().start as usize],
            b'(' | b'[' | b'`' | b'+' | b'-' | b'/'
          )
        {
          self.fixes.push((idx, Fix::Semi));
        }
      }
      self.visit_statement(st);
      prev = Some(st);
    }
  }

  fn visit_identifier_name(&mut self, it: &IdentifierName<'a>) {
    if let Some(v) = &mut self.idents {
      v.push((it.span.start, it.span.end));
    }
  }
  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    if let Some(v) = &mut self.idents {
      v.push((it.span.start, it.span.end));
    }
  }
  fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
    if let Some(v) = &mut self.idents {
      v.push((it.span.start, it.span.end));
    }
  }
  fn visit_label_identifier(&mut self, it: &LabelIdentifier<'a>) {
    if let Some(v) = &mut self.idents {
      v.push((it.span.start, it.span.end));
    }
  }
}

/// The parent needs a primary or member expression in this child position.
fn needs_primary(parent: AstKind<'_>, span: Span) -> bool {
  match parent {
    AstKind::StaticMemberExpression(m) => m.object.span() == span,
    AstKind::ComputedMemberExpression(m) => m.object.span() == span,
    AstKind::PrivateFieldExpression(m) => m.object.span() == span,
    AstKind::CallExpression(c) => c.callee.span() == span,
    AstKind::NewExpression(c) => c.callee.span() == span,
    AstKind::TaggedTemplateExpression(t) => t.tag.span() == span,
    AstKind::ConditionalExpression(c) => c.test.span() == span,
    AstKind::UnaryExpression(_)
    | AstKind::UpdateExpression(_)
    | AstKind::AwaitExpression(_)
    | AstKind::BinaryExpression(_)
    | AstKind::LogicalExpression(_)
    | AstKind::PrivateInExpression(_)
    | AstKind::TSNonNullExpression(_)
    | AstKind::TSAsExpression(_)
    | AstKind::TSSatisfiesExpression(_) => true,
    _ => false,
  }
}

/// A top-level comma is fine here (it cannot split a list).
fn comma_ok(parent: AstKind<'_>) -> bool {
  matches!(
    parent,
    AstKind::ParenthesizedExpression(_)
      | AstKind::SequenceExpression(_)
      | AstKind::JSXExpressionContainer(_)
      | AstKind::TemplateLiteral(_)
      | AstKind::ReturnStatement(_)
      | AstKind::ThrowStatement(_)
      | AstKind::ComputedMemberExpression(_)
  )
}

/// Walks `text` at bracket depth 0, skipping strings and templates. Calls `f(i, byte)` for
/// each depth-0 byte; `f` returns false to stop. Returns false if brackets do not balance.
fn top_level(text: &str, mut f: impl FnMut(usize, u8) -> bool) -> bool {
  let b = text.as_bytes();
  let mut depth = 0i32;
  let mut i = 0;
  while i < b.len() {
    let c = b[i];
    match c {
      b'"' | b'\'' | b'`' => {
        let mut j = i + 1;
        while j < b.len() && b[j] != c {
          j += if b[j] == b'\\' { 2 } else { 1 };
        }
        if depth == 0 && !f(i, c) {
          return true;
        }
        i = j + 1;
        continue;
      },
      b'(' | b'[' | b'{' => {
        if depth == 0 && !f(i, c) {
          return true;
        }
        depth += 1;
      },
      b')' | b']' | b'}' => {
        depth -= 1;
        if depth < 0 {
          return false;
        }
        if depth == 0 && !f(i, c) {
          return true;
        }
      },
      _ => {
        if depth == 0 && !f(i, c) {
          return true;
        }
      },
    }
    i += 1;
  }
  depth == 0
}

fn has_top_comma(text: &str) -> bool {
  let mut comma = false;
  top_level(text, |_, c| {
    comma = c == b',';
    !comma
  });
  comma
}

/// A primary or member/call expression: an identifier, a string, a bracketed literal or a
/// parenthesized expression, followed only by `.x`, `[...]` or `(...)` suffixes. Numbers are
/// not (`1.x` does not parse).
fn is_primary(text: &str) -> bool {
  let t = text.trim();
  let b = t.as_bytes();
  let Some(&c0) = b.first() else { return false };
  if c0.is_ascii_digit() || c0 == b'-' || c0 == b'+' || c0 == b'.' {
    return false;
  }
  let mut ok = true;
  let mut prev_dot = false;
  let balanced = top_level(t, |i, c| {
    let fine = match c {
      b'(' | b'[' | b'{' | b')' | b']' | b'}' | b'"' | b'\'' | b'`' => {
        // A `{` only at the very start (object literal), never as a suffix.
        c != b'{' || i == 0
      },
      b'.' => true,
      b'_' | b'$' => true,
      c if c.is_ascii_alphanumeric() || c >= 0x80 => true,
      b'?' => t.as_bytes().get(i + 1) == Some(&b'.'),
      _ => false,
    };
    prev_dot = c == b'.';
    ok &= fine;
    ok
  });
  ok && balanced && !prev_dot
}

/// Runs the scan and applies the context fixes to `edits`. Returns identifier spans (sorted)
/// when `want_idents`.
/// Collects template literal text spans (`Scan::plain`) inside a replaced expression.
/// What the scan finds for the map (`SourceInfo`): identifier spans.
pub(crate) struct ScanInfo {
  idents: Vec<(u32, u32)>,
}

pub(crate) fn scan_program(
  program: &Program<'_>,
  code: &str,
  edits: &mut Edits,
  want_idents: bool,
) -> Option<ScanInfo> {
  let mut targets = HashMap::default();
  let mut removals = HashMap::default();
  for (i, (s, e, t)) in edits.list.iter().enumerate() {
    if s < e {
      if t.is_empty() {
        removals.insert((*s, *e), i);
      } else {
        targets.insert((*s, *e), i);
      }
    }
  }
  if targets.is_empty() && removals.is_empty() && !want_idents {
    return None;
  }
  let fixes = {
    let mut scan = Scan {
      idents: want_idents.then(Vec::new),
      code,
      texts: edits.list.iter().map(|e| e.2.as_str()).collect(),
      atoms: &edits.atoms,
      starts: {
        let mut b = vec![0u64; code.len() / 64 + 1];
        for &(s, _) in targets.keys() {
          b[s as usize >> 6] |= 1 << (s & 63);
        }
        b
      },
      targets,
      removals,
      stack: vec![],
      open_before: HashSet::default(),
      fixes: vec![],
    };
    scan.visit_program(program);
    let idents = scan.idents.take().map(|mut v| {
      v.sort_unstable();
      ScanInfo { idents: v }
    });
    (scan.fixes, idents)
  };
  let (mut fixes, idents) = fixes;
  // Babel moves the comments of a removed statement to its neighbours. With a comment line
  // above and a same-line comment after it, Babel's printer leaves a blank line between them.
  // Leaving the removed line empty reproduces that.
  for (i, (s, e, t)) in edits.list.iter().enumerate() {
    if s < e
      && t.is_empty()
      && (comment_above_and_after(program, code, *s, *e)
        || far_comment_after_removed_last(program, code, *s, *e))
    {
      fixes.push((i, Fix::Newline));
    }
  }
  for (idx, fix) in fixes {
    let t = &mut edits.list[idx].2;
    *t = match fix {
      Fix::Paren => format!("({t})"),
      Fix::Semi => format!(";{t}"),
      Fix::SemiParen => format!(";({t})"),
      Fix::Newline => format!("{t}\n"),
    };
  }
  idents
}

/// Builds the map inputs for a program, or None when maps are off. With
/// `inputSourceMap: true`, reads the file's `sourceMappingURL` comment and removes those
/// comments from the output, as Babel does.
pub(crate) fn map_spec<'s>(
  program: &Program<'_>,
  code: &str,
  opts: &Opts,
  source_name: &'s str,
  edits: &mut Edits,
  lowering: Option<(&'s str, &[crate::parse::Seg])>,
) -> Option<MapSpec<'s>> {
  let idents = scan_program(program, code, edits, opts.source_maps);
  if !opts.source_maps {
    return None;
  }
  let comments: Vec<(u32, u32)> = program
    .comments
    .iter()
    .map(|c| (c.span.start, c.span.end))
    .collect();
  let input = match &opts.input_source_map {
    Some(serde_json::Value::Bool(true)) => read_comment_map(program, code, opts, edits),
    Some(v) => InputMap::parse(v),
    None => None,
  };
  Some(MapSpec {
    source_name,
    info: SourceInfo {
      lowering: lowering.map(|(o, s)| crate::sourcemap::Lowering::new(o, s)),
      idents: idents.map(|i| i.idents).unwrap_or_default(),
      comments,
    },
    input,
  })
}

/// Babel's `normalizeFile`: the last inline `sourceMappingURL` data comment, else the last
/// external one (read next to the file). Matching comments are dropped from the output.
fn read_comment_map(
  program: &Program<'_>,
  code: &str,
  opts: &Opts,
  edits: &mut Edits,
) -> Option<InputMap> {
  let body = |c: &oxc_ast::Comment| -> &str {
    let t = &code[c.span.start as usize..c.span.end as usize];
    if let Some(rest) = t.strip_prefix("//") {
      rest
    } else {
      t.get(2..t.len().saturating_sub(2)).unwrap_or("")
    }
  };
  let inline_re = regex::Regex::new(
    r"^[@#]\s+sourceMappingURL=data:(?:application|text)/json;(?:charset[:=]\S+?;)?base64,(.*)$",
  )
  .unwrap();
  let external_re = regex::Regex::new(r#"^[@#][ \t]+sourceMappingURL=([^\s'"`]+)[ \t]*$"#).unwrap();
  let mut inline: Option<String> = None;
  let mut external: Option<String> = None;
  let mut inline_spans = vec![];
  let mut external_spans = vec![];
  for c in program.comments.iter() {
    let t = body(c);
    if let Some(m) = inline_re.captures(t) {
      inline_spans.push(c.span);
      inline = Some(m[1].to_string());
    } else if let Some(m) = external_re.captures(t) {
      external_spans.push(c.span);
      external = Some(m[1].to_string());
    }
  }
  if let Some(b64) = inline {
    for s in inline_spans {
      edits.replace(s, String::new());
    }
    let bytes = base64_decode(&b64)?;
    return InputMap::parse(&serde_json::from_slice(&bytes).ok()?);
  }
  if let Some(u) = external {
    for s in external_spans {
      edits.replace(s, String::new());
    }
    let dir = Path::new(opts.filename.as_deref()?).parent()?;
    let text = std::fs::read_to_string(dir.join(u)).ok()?;
    return InputMap::parse(&serde_json::from_str(&text).ok()?);
  }
  None
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
  let mut out = Vec::with_capacity(s.len() * 3 / 4);
  let mut acc = 0u32;
  let mut bits = 0;
  for b in s.bytes() {
    let v = match b {
      b'A'..=b'Z' => b - b'A',
      b'a'..=b'z' => b - b'a' + 26,
      b'0'..=b'9' => b - b'0' + 52,
      b'+' | b'-' => 62,
      b'/' | b'_' => 63,
      b'=' => break,
      _ => return None,
    } as u32;
    acc = (acc << 6) | v;
    bits += 6;
    if bits >= 8 {
      bits -= 8;
      out.push((acc >> bits) as u8);
    }
  }
  Some(out)
}

/// Prints a compiled `create` result, optionally keeping only some namespaces.
pub(crate) fn print_create(
  c: &Created,
  keep: Option<&IndexMap<String, Option<HashSet<String>>>>,
) -> String {
  // Each namespace as (name, entries as (key, class names or null)), from the compiled maps or
  // from the value they were moved into. In the value, a `$$css` entry that the compiled map did
  // not have is the one into_val appended: print_compiled_ns adds that one itself.
  let empty = IndexMap::default();
  type Entries<'e> = Vec<(&'e str, Option<&'e str>)>;
  let namespaces: Vec<(&str, Entries)> = match &c.val {
    Some(Val::Obj(outer)) => outer
      .iter()
      .map(|(ns, v)| {
        let o = match v {
          Val::Obj(o) => &**o,
          _ => &empty,
        };
        let entries = o
          .iter()
          .filter_map(|(k, v)| {
            if k == "$$css" {
              return c.css_orig.get(ns).map(|orig| (k.as_str(), orig.as_deref()));
            }
            Some((
              k.as_str(),
              match v {
                Val::Str(s) => Some(s.as_str()),
                _ => None,
              },
            ))
          })
          .collect();
        (ns.as_str(), entries)
      })
      .collect(),
    _ => c
      .compiled
      .iter()
      .map(|(ns, comp)| {
        (
          ns.as_str(),
          comp
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_deref()))
            .collect(),
        )
      })
      .collect(),
  };
  // Room for every entry up front: the text grows by many small pushes otherwise.
  let cap: usize = namespaces
    .iter()
    .map(|(ns, comp)| {
      ns.len()
        + 24
        + comp
          .iter()
          .map(|(k, v)| k.len() + v.map_or(4, |v| v.len() + 2) + 4)
          .sum::<usize>()
    })
    .sum();
  let mut s = String::with_capacity(cap + 4);
  s.push('{');
  let mut first = true;
  for (ns, comp) in &namespaces {
    let nulls = match keep.map(|k| k.get(*ns)) {
      Some(None) => continue,
      Some(Some(Some(nulls))) => Some(nulls),
      _ => None,
    };
    if !first {
      s.push(',');
    }
    first = false;
    s.push('\n');
    s.push_str(&js_key(ns));
    s.push_str(": ");
    match c.dyn_text.get(*ns) {
      Some(t) => s.push_str(t),
      None => print_compiled_ns(
        comp
          .iter()
          .copied()
          .filter(|(k, v)| nulls.is_none_or(|n| v.is_some() || n.contains(*k))),
        c.tags.get(*ns),
        &mut s,
      ),
    }
  }
  s.push_str("\n}");
  s
}

/// `to_js(&compiled_ns_to_val(entries, tag))` without building the value (perf): each entry as
/// `key: "classes"` or `key: null`, then `$$css` (the tag, or `true`). A `$$css` entry keeps its
/// place and takes the tag, as an IndexMap insert would.
fn print_compiled_ns<'c>(
  entries: impl Iterator<Item = (&'c str, Option<&'c str>)>,
  tag: Option<&String>,
  s: &mut String,
) {
  let css = |s: &mut String| match tag {
    Some(t) => s.push_str(&js_string(t)),
    None => s.push_str("true"),
  };
  s.push('{');
  let mut any = false;
  let mut has_css = false;
  for (k, v) in entries {
    if any {
      s.push(',');
    }
    any = true;
    s.push('\n');
    s.push_str(&js_key(k));
    s.push_str(": ");
    if k == "$$css" {
      has_css = true;
      css(s);
    } else {
      match v {
        Some(v) => s.push_str(&js_string(v)),
        None => s.push_str("null"),
      }
    }
  }
  if !has_css {
    if any {
      s.push(',');
    }
    s.push_str("\n$$css: ");
    css(s);
  }
  s.push_str("\n}");
}

pub(crate) struct StyleVar {
  pub(crate) exported: bool,
  /// Span to delete when unused (the whole statement), if it holds only this declarator.
  pub(crate) stmt: Option<Span>,
  pub(crate) call: Span,
  pub(crate) created: Created,
  /// The call is the declarator's init, so Babel's `styleMap` has it (by name, in any scope).
  pub(crate) named: bool,
}

#[derive(Default)]
pub(crate) struct Keep {
  pub(crate) all: bool,
  /// Namespace -> null-valued properties to keep (`None`: keep every null).
  pub(crate) ns: IndexMap<String, Option<HashSet<String>>>,
}

impl Keep {
  pub(crate) fn add(&mut self, ns: String, nulls: Option<HashSet<String>>) {
    match self.ns.get_mut(&ns) {
      None => {
        self.ns.insert(ns, nulls);
      },
      Some(slot) => match (slot.as_mut(), nulls) {
        (Some(set), Some(n)) => set.extend(n),
        (Some(_), None) => *slot = None,
        (None, _) => {},
      },
    }
  }
}

/// Stands for the runtime injection variable until `finish` names it.
const INJECT_VAR: &str = "\u{1}inject\u{1}";

impl<'c> Cx<'c> {
  pub(crate) fn register(&mut self, rules: Vec<Rule>, stmt_start: u32) {
    for (cls, inj) in rules {
      if self.opts.runtime_injection.is_some() {
        let mut s = format!("{INJECT_VAR}({{\n  ltr: {}", js_string(&inj.ltr));
        if let Some(r) = &inj.rtl {
          s.push_str(&format!(",\n  rtl: {}", js_string(r)));
        }
        s.push_str(&format!(",\n  priority: {}", to_js_string(inj.priority)));
        // Babel: constKey/constVal only when `constVal != null`, then a number or String(value).
        if let (Some(k), Some(v)) = (&inj.const_key, &inj.const_val)
          && !matches!(v, Val::Null | Val::Undefined)
        {
          let mut vs = String::new();
          match v {
            Val::Num(_) => to_js(v, &mut vs),
            v => vs = js_string(&crate::value::js_str(v, &|_, _| String::new())),
          }
          s.push_str(&format!(
            ",\n  constKey: {},\n  constVal: {vs}",
            js_string(k)
          ));
        }
        s.push_str("\n});\n");
        self.injects.entry(stmt_start).or_default().push_str(&s);
      }
      self.rules.push((cls, inj));
    }
  }

  /// Prints the create objects, dropping what nothing references (Babel's unused-style DCE).
  pub(crate) fn emit_styles(
    &mut self,
    style_vars: &IndexMap<String, StyleVar>,
    keep: &HashMap<String, Keep>,
  ) {
    for (name, sv) in style_vars {
      let k = keep.get(name);
      if !sv.exported
        && k.is_none()
        && let Some(stmt) = sv.stmt
      {
        let start = stmt.start;
        let inject = self.injects.remove(&start).unwrap_or_default();
        let pre = self.pre_hoists.remove(&start).unwrap_or_default();
        let text = pre + &inject;
        // A statement alone on its lines goes with its line break, so no blank line is left
        // where Babel's removal leaves none.
        let mut span = stmt;
        if text.is_empty() {
          let (s, e) = (stmt.start as usize, stmt.end as usize);
          let indent = self.code[..s].len() - self.code[..s].trim_end_matches([' ', '\t']).len();
          let line_start = s - indent;
          let rest = self.code[e..].split('\n').next().unwrap_or("");
          if (line_start == 0 || self.code.as_bytes()[line_start - 1] == b'\n')
            && rest.trim_matches([' ', '\t', '\r']).is_empty()
            && self.code.len() > e + rest.len()
            // Keep the line when the next line could continue the previous statement (ASI).
            && !matches!(
              next_token_char(&self.code[e + rest.len() + 1..]),
              Some('(' | '[' | '`' | '+' | '-' | '/')
            )
          {
            span = Span::new(line_start as u32, (e + rest.len() + 1) as u32);
          }
        }
        self.edits.replace(span, text);
        continue;
      }
      let text = if sv.exported || k.is_some_and(|k| k.all) {
        print_create(&sv.created, None)
      } else {
        print_create(&sv.created, Some(&k.unwrap().ns))
      };
      self.edits.replace_atom(sv.call, text);
    }
  }

  /// Hoists, injects, the runtime header and the final splice.
  pub(crate) fn finish<'p, 'a>(
    mut self,
    program: &'p Program<'a>,
    scope: &Scope<'p, 'a>,
  ) -> Res<Output> {
    let rewritten = rewrite_stylex_imports(program, self.opts, &mut self.edits);
    if self.opts.treeshake_compensation {
      let mut seen = HashSet::default();
      for (decl_start, (a, b)) in scope.used_imports.borrow().iter() {
        // Babel adds these imports after rewriteAliases, so they carry the rewritten source.
        let src = match rewritten.get(&(*a, *b)) {
          Some(s) => s.as_str(),
          None => &self.code[*a as usize..*b as usize],
        };
        if seen.insert(src.to_string()) {
          self
            .pre_hoists
            .entry(*decl_start)
            .or_default()
            .insert_str(0, &format!("import {src};\n"));
        }
      }
    }
    let mut edits = std::mem::take(&mut self.edits);
    let any_inject = self.opts.runtime_injection.is_some() && !self.rules.is_empty();
    let mut at_points: Vec<u32> = self
      .injects
      .keys()
      .chain(self.pre_hoists.keys())
      .copied()
      .collect();
    at_points.sort();
    at_points.dedup();
    for at in at_points {
      let text = self.pre_hoists.remove(&at).unwrap_or_default()
        + &self.injects.remove(&at).unwrap_or_default();
      edits.insert(at, text);
    }
    let mut header = String::new();
    let mut var_at = None;
    if any_inject {
      let ri = self.opts.runtime_injection.clone().unwrap();
      // Babel's generateUid for the import (hint `inject`) and then for the variable (hint: the
      // imported name, or `inject`): `_inject` and `_inject2` unless the file has them.
      let taken = |n: &str| scope.declared.contains(n) || scope.consts.contains_key(n);
      let imp = self.uid("inject", &taken);
      // A script (js/babel.js, Babel's sourceType): @babel/helper-module-imports requires the
      // module into the one variable the calls use.
      let var = if self.opts.script {
        imp.clone()
      } else {
        self.uid(ri.as_.as_deref().unwrap_or("inject"), &taken)
      };
      for (_, _, text) in edits.list.iter_mut() {
        if text.contains(INJECT_VAR) {
          *text = text.replace(INJECT_VAR, &var);
        }
      }
      if self.opts.script {
        let from = js_string(&ri.from);
        header = match &ri.as_ {
          Some(a) => format!("var {imp} = require({from}).{a};\n"),
          None => format!(
            "var {imp} = _interopRequireDefault(require({from})).default;\nfunction _interopRequireDefault(e) {{ return e && e.__esModule ? e : {{ default: e }}; }}\n"
          ),
        };
      } else {
        match merge_inject_import(program, self.code, &ri.from, ri.as_.as_deref(), &imp) {
          // Babel's addDefault/addNamed added the specifier to the file's first value import of
          // that module; the variable follows the import its loop stops at.
          Some((spec_edit, var_after)) => {
            edits.list.push(spec_edit);
            edits.insert(var_after, format!("\nvar {var} = {imp};"));
          },
          None => {
            header = match &ri.as_ {
              Some(a) => format!("import {{ {a} as {imp} }} from {};\n", js_string(&ri.from)),
              None => format!("import {imp} from {};\n", js_string(&ri.from)),
            };
            var_at = Some(header.len());
            header.push_str(&format!("var {var} = {imp};\n"));
          },
        }
      }
    }
    // Babel's block hoisting keeps an sx import added after the inject import between it and
    // the inject variable (surface tracks the order in `atoms.sx_after_inject`).
    let sx = std::mem::take(&mut self.header);
    match var_at {
      Some(i) if self.atoms.sx_after_inject => header.insert_str(i, &sx),
      _ => header.push_str(&sx),
    }
    if !header.is_empty() {
      let at = header_offset(program, self.code);
      edits.list.insert(0, (at, at, header));
    }
    let source_name = source_file_name(self.opts);
    let lowering = self.lowered.map(|s| (self.original, s));
    let spec = map_spec(
      program,
      self.code,
      self.opts,
      &source_name,
      &mut edits,
      lowering,
    );
    let applied = edits.apply(self.code, spec, self.opts.edits);
    Ok(Output {
      code: applied.code,
      rules: self.rules,
      map: applied.map,
      edits: if self.opts.edits {
        edits_in_source(applied.edits, self.lowered)
      } else {
        None
      },
    })
  }
}

/// The first character of the next token: whitespace and comments skipped.
fn next_token_char(mut s: &str) -> Option<char> {
  loop {
    s = s.trim_start();
    if let Some(rest) = s.strip_prefix("//") {
      s = rest.split_once('\n').map_or("", |(_, r)| r);
    } else if let Some(rest) = s.strip_prefix("/*") {
      s = rest.split_once("*/").map_or("", |(_, r)| r);
    } else {
      return s.chars().next();
    }
  }
}

/// `@babel/helper-module-imports` merges an added import into the file's first value import
/// when that one has the same source and no namespace specifier. Returns the edit that adds the
/// specifier and where the `var _inject2 = _inject;` line goes: after the import holding the new
/// local as a default (or named) specifier, else after the last import (stylex's loop).
fn merge_inject_import(
  program: &Program,
  code: &str,
  from: &str,
  as_: Option<&str>,
  imp: &str,
) -> Option<((u32, u32, String), u32)> {
  let first = program.body.iter().find_map(|s| match s {
    Statement::ImportDeclaration(d) if d.import_kind.is_value() => Some(d),
    _ => None,
  })?;
  if first.source.value.as_str() != Some(from) {
    return None;
  }
  let specs: &[ImportDeclarationSpecifier] =
    first.specifiers.as_ref().map_or(&[], |v| v.as_slice());
  let is_ns = |s: &ImportDeclarationSpecifier| {
    matches!(s, ImportDeclarationSpecifier::ImportNamespaceSpecifier(_))
  };
  if (specs.len() == 1 && is_ns(&specs[0])) || (specs.len() == 2 && is_ns(&specs[1])) {
    return None;
  }
  let last_import_end = program
    .body
    .iter()
    .filter_map(|s| match s {
      Statement::ImportDeclaration(d) => Some(d.span.end),
      _ => None,
    })
    .next_back()?;
  let src = &code[first.source.span.start as usize..first.source.span.end as usize];
  // The braces as written: Flow `type`/`typeof` specifiers are blanked for oxc but are still
  // specifiers to Babel.
  let head = &code[first.span.start as usize..first.source.span.start as usize];
  let braces = head.find('{').zip(head.rfind('}')).map(|(o, c)| {
    let inner = &head[o + 1..c];
    (
      first.span.start + o as u32,
      first.span.start + c as u32,
      !inner.trim().is_empty() && !inner.trim().ends_with(','),
      !inner.trim().is_empty(),
    )
  });
  let has_default = matches!(
    specs.first(),
    Some(ImportDeclarationSpecifier::ImportDefaultSpecifier(_))
  );
  if specs.is_empty() && braces.is_none_or(|(_, _, _, nonempty)| !nonempty) {
    let text = match as_ {
      Some(a) => format!("import {{ {a} as {imp} }} from {src};"),
      None => format!("import {imp} from {src};"),
    };
    return Some(((first.span.start, first.span.end, text), first.span.end));
  }
  // Appends a named specifier inside the braces, or adds braces after the default.
  let push_named = |spec: String| match braces {
    Some((_, close, needs_comma, _)) => (
      close,
      close,
      if needs_comma {
        format!(", {spec} ")
      } else {
        format!(" {spec} ")
      },
    ),
    None => {
      let end = specs[0].span().end;
      (end, end, format!(", {{ {spec} }}"))
    },
  };
  match as_ {
    Some(a) => Some((push_named(format!("{a} as {imp}")), first.span.end)),
    None if has_default => Some((push_named(format!("default as {imp}")), last_import_end)),
    // `import { a } from 'x'` becomes `import _inject, { a } from 'x'`.
    None => {
      let (open, ..) = braces?;
      Some(((open, open, format!("{imp}, ")), first.span.end))
    },
  }
}

impl<'x, 'c, 's, 'p, 'a> Pass2<'x, 'c, 's, 'p, 'a> {
  /// Records `styles.ns` reads for DCE. Returns true when handled.
  pub(crate) fn track_member(&mut self, it: &MemberExpression<'a>) -> bool {
    if let Expression::Identifier(o) = it.object()
      && self.style_vars.contains_key(o.name.as_str())
    {
      let key = match it {
        MemberExpression::StaticMemberExpression(m) => Some(m.property.name.to_string()),
        MemberExpression::ComputedMemberExpression(m) => match &m.expression {
          Expression::StringLiteral(s) => s.value.as_str().map(String::from),
          Expression::NumericLiteral(n) => Some(to_js_string(n.value)),
          _ => None,
        },
        _ => None,
      };
      // Babel's check is `parentPath.isMemberExpression()`. `styles?.ns` is an
      // OptionalMemberExpression there, so it keeps the whole object.
      let key = if it.optional() { None } else { key };
      if self.in_bail == 0 {
        let k = self.keep.entry(o.name.to_string()).or_default();
        match key {
          Some(key) => k.add(key, None),
          None => k.all = true,
        }
      }
      if let MemberExpression::ComputedMemberExpression(m) = it {
        self.visit_expression(&m.expression);
      }
      return true;
    }
    false
  }

  /// A bare reference to a styles object keeps all of it. Babel's reference scan is by name
  /// and skips props() calls, so inside a bailed call a name bound to something else (a
  /// parameter that shadows the object) keeps nothing. The object itself still keeps all of it
  /// there, where Babel removes it and its output reads an undeclared name.
  pub(crate) fn track_ident(&mut self, it: &IdentifierReference<'a>) {
    let Some(sv) = self.style_vars.get(it.name.as_str()) else {
      return;
    };
    if self.in_bail > 0 {
      // The same binding the create() call is assigned to (a `var` declared twice is one).
      let bindings = &self.scope.bindings;
      let at_ref = bindings.lookup(it.name.as_str(), it.span.start);
      let at_def = bindings.lookup(it.name.as_str(), sv.call.start);
      if !matches!((at_ref, at_def), (Some(r), Some(d)) if std::ptr::eq(r, d)) {
        return;
      }
    }
    self.keep.entry(it.name.to_string()).or_default().all = true;
  }
}

/// Babel's `rewriteAliases` (its Program exit visitor). A top-level import of a `.stylex` file
/// gets a relative source without its code extension. Only sources that resolve on disk change.
/// Bare package specifiers are not resolved (Babel would ask node's resolver).
/// Returns the new source text (quoted) by the old source literal's span.
pub(crate) fn rewrite_stylex_imports(
  program: &Program<'_>,
  opts: &Opts,
  edits: &mut Edits,
) -> HashMap<(u32, u32), String> {
  let mut rewritten = HashMap::default();
  if !opts.rewrite_aliases {
    return rewritten;
  }
  let Some(filename) = opts.filename.as_deref() else {
    return rewritten;
  };
  for stmt in &program.body {
    let Statement::ImportDeclaration(d) = stmt else {
      continue;
    };
    let Some(source) = d.source.value.as_str() else {
      continue;
    };
    if !matches_file_suffix(".stylex", source) {
      continue;
    }
    let Some(resolved) = crate::resolve::file_path_resolver(source, filename, &opts.aliases, None)
    else {
      continue;
    };
    let mut rel = relative_import_path(filename, &resolved);
    if let Some(e) = EXTENSIONS.iter().find(|e| rel.ends_with(*e)) {
      rel.truncate(rel.len() - e.len());
    }
    // Babel keeps the raw text when the value did not change.
    if rel != source {
      let text = js_string(&rel);
      edits.replace(d.source.span, text.clone());
      rewritten.insert((d.source.span.start, d.source.span.end), text);
    }
  }
  rewritten
}

/// `getRelativePath` on this OS (`resolve::import_path`). `to` is a resolved file, a real path
/// like Babel's (`fs.realpathSync`); `from_file` stays as the caller named it, as in Babel.
fn relative_import_path(from_file: &str, to: &Path) -> String {
  crate::resolve::import_path(
    crate::nodepath::HOST,
    &crate::nodepath::cwd(),
    from_file,
    &to.to_string_lossy(),
  )
}

/// Where Babel's unshifted imports land in the spliced text. Babel prints them first in the
/// body: after the hashbang and the directives, and after comments that follow a directive
/// (those attach to the directive), but before comments at the very top of the file (those
/// attach to the first statement only).
fn header_offset(program: &Program<'_>, code: &str) -> u32 {
  // Blanked Flow syntax (`type T = number;`) before a string statement ends the prologue for
  // Babel, so that string is not a directive there.
  let real_directives = program
    .directives
    .first()
    .is_some_and(|d| only_trivia(&code[..d.span.start as usize]));
  if real_directives {
    if let Some(first) = program.body.first() {
      return first.span().start;
    }
    return program.directives.last().map_or(0, |d| d.span.end);
  }
  if let Some(h) = &program.hashbang {
    // The start of the line after the hashbang.
    let end = h.span.end as usize;
    return code[end..].find('\n').map_or(code.len(), |i| end + i + 1) as u32;
  }
  0
}

/// Whether `text` holds only white space, comments and a hashbang.
fn only_trivia(text: &str) -> bool {
  let mut t = text.strip_prefix('\u{feff}').unwrap_or(text);
  if t.starts_with("#!") {
    t = t
      .find(['\n', '\r', '\u{2028}', '\u{2029}'])
      .map_or("", |i| &t[i..]);
  }
  loop {
    t = t.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if let Some(r) = t.strip_prefix("//") {
      t = r
        .find(['\n', '\r', '\u{2028}', '\u{2029}'])
        .map_or("", |i| &r[i..]);
    } else if let Some(r) = t.strip_prefix("/*") {
      match r.find("*/") {
        Some(i) => t = &r[i + 2..],
        None => return false,
      }
    } else {
      return t.is_empty();
    }
  }
}

/// A file with no StyleX imports still gets `rewriteAliases`, as Babel visits every file.
pub(crate) fn rewrite_only(
  code: &str,
  program: &Program<'_>,
  opts: &Opts,
  original: &str,
  lowered: Option<&[crate::parse::Seg]>,
) -> Output {
  let mut edits = Edits::default();
  rewrite_stylex_imports(program, opts, &mut edits);
  if edits.list.is_empty() {
    return Output {
      code: code.to_string(),
      rules: vec![],
      map: None,
      edits: None,
    };
  }
  let source_name = source_file_name(opts);
  let spec = map_spec(
    program,
    code,
    opts,
    &source_name,
    &mut edits,
    lowered.map(|s| (original, s)),
  );
  let applied = edits.apply(code, spec, opts.edits);
  Output {
    code: applied.code,
    rules: vec![],
    map: applied.map,
    edits: if opts.edits {
      edits_in_source(applied.edits, lowered)
    } else {
      None
    },
  }
}

/// A JSX attribute value as Babel prints the string literal the StyleX plugin puts there: a
/// JS string literal (`js_string`), escapes and all, though JSX strings have no escapes. So a
/// Windows debug path `src\a.js` comes out as `"src\\a.js"`, and `é` as `"\xE9"`, as in Babel.
pub(crate) fn jsx_attr(s: &str) -> String {
  js_string(s)
}

#[cfg(test)]
mod jsx_attr_tests {
  use super::jsx_attr;

  #[test]
  fn jsx_attributes_print_like_babel() {
    // Babel's output for these values (@babel/generator prints the plugin's StringLiteral).
    assert_eq!(jsx_attr("app:src/a.js:2"), r#""app:src/a.js:2""#);
    assert_eq!(
      jsx_attr(r"app:src\components\a.js:2"),
      r#""app:src\\components\\a.js:2""#
    );
    assert_eq!(jsx_attr("a\"b"), r#""a\"b""#);
    assert_eq!(jsx_attr("a&b{c}<d>"), r#""a&b{c}<d>""#);
    assert_eq!(jsx_attr("é😀"), r#""\xE9\uD83D\uDE00""#);
    assert_eq!(
      jsx_attr("tab\tline\nnul\0x\u{2028}"),
      r#""tab\tline\nnul\0x\u2028""#
    );
  }
}
