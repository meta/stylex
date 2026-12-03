//! Splice emission on oxc: an edit list applied to the original text.
//!
//! The core records every rewrite as an [`Edit`] (replace an authored
//! expression, rewrite a JSX opening element's attributes, insert
//! statements, remove a statement). [`emit`] turns the edits into text edits
//! on the original source with the rules of today's IR emitter
//! (`src/utils/source_typed.rs`, `source_guided.rs`, `source_regions.rs` in
//! the root crate):
//!
//! - a replacement rewrites as little of the authored text as the old and
//!   new nodes allow (`plan`), copies authored subtrees the new node keeps
//!   (`reuse`) and prints the rest with the SWC-layout printer
//!   (`print_oxc`), keeping comments it would drop;
//! - inserted statements print whole, each on its own line, and removed
//!   statements keep their comments;
//! - a statement whose new text starts with `(`, `[`, a template, a regex or
//!   a sign gets a `;` after the nearest surviving statement before it when
//!   that one could continue (`guard`);
//! - the source map is built from the text edits (`source_map`), with the
//!   mappings of today's writer.
//!
//! [`check_output`] reparses emitted code and compares it with the
//! rewritten program, ignoring spans and parentheses (oxc's `ContentEq`).

mod guard;
mod plan;
mod reuse;
mod same;
pub mod source_map;

use std::ops::Range;

use anyhow::{Result, anyhow, bail};
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

pub use guard::starts_risky;
pub(crate) use same::ClearHints;
pub use source_map::SourceMap;

/// A text edit on the original source: UTF-8 byte offsets, half open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
  pub start: usize,
  pub end: usize,
  pub new_text: String,
}

/// One rewrite the core made. `'p` borrows the authored program, `'a` is
/// the arena of both programs' nodes.
///
/// Old and new nodes are compared with oxc's `ContentEq`, whose identifier
/// equality includes the precomputed name hash: parse with
/// `enable_ident_hashes` (oxc's default) and build names from `&str` (which
/// hashes), so an authored name and its copy compare equal.
///
/// Identifiers also compare by context, as SWC compares `SyntaxContext`s:
/// the emitter reads a binder context (`bind::Ctxt` as a `u32`) from the
/// semantic-id cell (`reference_id` of an `IdentifierReference`,
/// `symbol_id` of a `BindingIdentifier`). A copy of an authored name with a
/// different context is printed rather than copied from the source. Cells
/// left empty compare equal to each other.
pub enum Edit<'p, 'a> {
  /// Replace the authored expression `old` (a node of the program passed to
  /// [`emit`]) by `new`. Subtrees of `new` that keep their authored spans
  /// and content are copied from the source.
  ReplaceExpr {
    old: &'p Expression<'a>,
    new: Expression<'a>,
  },
  /// Rewrite the attributes of the authored opening element `old` to those
  /// of `new` (same name, type arguments and closing tag). Attributes `new`
  /// keeps from `old` (same span) stay in place.
  ReplaceJsxOpening {
    old: &'p JSXOpeningElement<'a>,
    new: JSXOpeningElement<'a>,
  },
  /// Insert statements before the authored statement starting at `at`, or
  /// at the end of the statement list ending at `at` (the program's end, a
  /// block's closing brace). `at` may also lie between two statements of a
  /// list, or after its last one, where the list holds text the AST does
  /// not carry (blanked Flow declarations): the statements go there.
  InsertItems { at: u32, items: Vec<Statement<'a>> },
  /// Remove the authored statement with this span (its comments stay).
  RemoveItem { span: Span },
  /// Replace the source text `start..end` (UTF-8 offsets) by `text`, as
  /// today's emitter rewrites only an import's source literal when a
  /// rewritten alias is the import's only change.
  ReplaceText { start: u32, end: u32, text: String },
}

/// What [`emit`] produces besides the code.
#[derive(Clone, Copy, Debug)]
pub struct EmitOptions<'s> {
  /// Build the source map.
  pub source_map: bool,
  /// The name the map gives the file (`file` and `sources`).
  pub file_name: &'s str,
  /// Authored text the AST lacks that a reprinted block may copy back
  /// ([`crate::print_oxc::PrintOptions::gaps`]).
  pub gaps: Option<&'s [std::ops::Range<u32>]>,
}

#[derive(Clone, Debug)]
pub struct EmitOutput {
  pub code: String,
  /// The text edits applied, sorted.
  pub edits: Vec<TextEdit>,
  pub map: Option<SourceMap>,
  /// Some edit left the result to the output check: an inserted item that
  /// is not a generated import or `const`, or a statement boundary the
  /// guard could not decide (today's `Verify::Unguided`).
  pub unguided: bool,
  /// Authored source ranges whose text was printed from the AST rather than
  /// kept or copied, sorted: what the output holds of them is only what the
  /// AST carries (a Flow front end's caller checks them against the syntax
  /// its AST lost).
  pub regenerated: Vec<Range<usize>>,
}

/// A statement of a list: a directive (the IR's string statement) or a
/// statement.
#[derive(Clone, Copy)]
pub(crate) enum Item<'b, 'a> {
  Directive(&'b Directive<'a>),
  Stmt(&'b Statement<'a>),
}

impl Item<'_, '_> {
  pub(crate) fn span(&self) -> Span {
    match self {
      Item::Directive(d) => d.span,
      Item::Stmt(s) => item_extent(s),
    }
  }

  /// `Root::terminated`: the item can end with its own `;`.
  pub(crate) fn terminated(&self) -> bool {
    let Item::Stmt(s) = self else {
      return true;
    };
    match s {
      Statement::ImportDeclaration(_)
      | Statement::ExportNamedDeclaration(_)
      | Statement::ExportFromDeclaration(_)
      | Statement::ExportAllDeclaration(_) => true,
      Statement::ExportDefaultDeclaration(d) => d.declaration.is_expression(),
      Statement::ExportDeclaration(e) => {
        matches!(&e.declaration, Declaration::VariableDeclaration(v) if !v.kind.is_using())
      },
      Statement::VariableDeclaration(v) => !v.kind.is_using(),
      Statement::ExpressionStatement(_)
      | Statement::ReturnStatement(_)
      | Statement::ThrowStatement(_)
      | Statement::BreakStatement(_)
      | Statement::ContinueStatement(_)
      | Statement::DebuggerStatement(_) => true,
      _ => false,
    }
  }

  /// `ends_with_expression`: the item's last token can be continued by
  /// `(`, `[`, a template, a regex or a sign on the next line.
  pub(crate) fn expression_ending(&self) -> bool {
    fn statement(s: &Statement<'_>) -> bool {
      match s {
        Statement::ExpressionStatement(_)
        | Statement::ThrowStatement(_)
        | Statement::VariableDeclaration(_) => true,
        Statement::ReturnStatement(r) => r.argument.is_some(),
        Statement::IfStatement(i) => statement(i.alternate.as_ref().unwrap_or(&i.consequent)),
        Statement::ForStatement(l) => statement(&l.body),
        Statement::ForInStatement(l) => statement(&l.body),
        Statement::ForOfStatement(l) => statement(&l.body),
        Statement::WhileStatement(l) => statement(&l.body),
        Statement::WithStatement(w) => statement(&w.body),
        Statement::LabeledStatement(l) => statement(&l.body),
        _ => false,
      }
    }
    match self {
      Item::Directive(_) => true,
      Item::Stmt(s) => match s {
        Statement::ExportDefaultDeclaration(d) => d.declaration.is_expression(),
        Statement::ExportDeclaration(e) => {
          matches!(e.declaration, Declaration::VariableDeclaration(_))
        },
        Statement::TSImportEqualsDeclaration(_) => false,
        s if s.is_module_declaration() => false,
        s => statement(s),
      },
    }
  }
}

/// A statement of a list, as the emitter needs it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ItemInfo {
  pub(crate) span: Span,
  pub(crate) terminated: bool,
  pub(crate) expression_ending: bool,
  /// A directive or a string-literal expression statement (the IR's
  /// `Root::directive`, which a prologue is made of).
  pub(crate) directive_like: bool,
}

impl From<Item<'_, '_>> for ItemInfo {
  fn from(item: Item<'_, '_>) -> Self {
    Self {
      span: item.span(),
      terminated: item.terminated(),
      expression_ending: item.expression_ending(),
      directive_like: match item {
        Item::Directive(_) => true,
        Item::Stmt(s) => is_string_statement(s),
      },
    }
  }
}

fn is_string_statement(s: &Statement<'_>) -> bool {
  matches!(s, Statement::ExpressionStatement(e) if matches!(e.expression, Expression::StringLiteral(_)))
}

/// A statement list of the program and where it ends.
pub(crate) struct List {
  pub(crate) items: Vec<ItemInfo>,
  pub(crate) end: usize,
  /// Where the list starts, when insertions may go between its start and
  /// its first item (the program's: blanked Flow declarations may lie there).
  pub(crate) start: Option<usize>,
}

/// Whether `at` lies after one item of `list` and before the next (or the
/// list's end), outside the items.
fn between_items(list: &List, at: usize) -> bool {
  let after = list
    .items
    .partition_point(|item| (item.span.end as usize) <= at);
  (after > 0 || list.start.is_some_and(|start| start <= at))
    && list
      .items
      .get(after)
      .map_or(at < list.end, |next| at < next.span.start as usize)
}

pub(crate) fn infos(directives: &[Directive<'_>], body: &[Statement<'_>]) -> Vec<ItemInfo> {
  directives
    .iter()
    .map(|d| Item::Directive(d).into())
    .chain(body.iter().map(|s| Item::Stmt(s).into()))
    .collect()
}

/// The statement lists of `program` (module items, blocks, function and
/// static-block bodies, module blocks, switch cases) whose node covers one of
/// `positions` (sorted), in walk order; the module items always, first. A
/// statement or expression covering none of them is not walked: the lists in
/// it cannot start an item, or end, at one of them. An export of a decorated
/// class is walked, as its decorators may come before the export.
pub(crate) fn lists(program: &Program<'_>, positions: &[usize]) -> Vec<List> {
  struct Lists<'p> {
    lists: Vec<List>,
    positions: &'p [usize],
  }
  impl Lists<'_> {
    fn covers(&self, span: Span) -> bool {
      let first = self
        .positions
        .partition_point(|&at| at < span.start as usize);
      self
        .positions
        .get(first)
        .is_some_and(|&at| at < span.end as usize)
    }
  }
  impl<'a> Visit<'a> for Lists<'_> {
    fn visit_statement(&mut self, it: &Statement<'a>) {
      if self.covers(it.span()) || decorators_before(it) {
        walk::walk_statement(self, it);
      }
    }
    fn visit_expression(&mut self, it: &Expression<'a>) {
      if self.covers(it.span()) {
        walk::walk_expression(self, it);
      }
    }
    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
      self.lists.push(List {
        items: infos(&[], &it.body),
        end: it.span.end as usize - 1,
        start: None,
      });
      walk::walk_block_statement(self, it);
    }
    fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
      self.lists.push(List {
        items: infos(&it.directives, &it.statements),
        end: it.span.end as usize - 1,
        start: None,
      });
      walk::walk_function_body(self, it);
    }
    fn visit_static_block(&mut self, it: &StaticBlock<'a>) {
      self.lists.push(List {
        items: infos(&[], &it.body),
        end: it.span.end as usize - 1,
        start: None,
      });
      walk::walk_static_block(self, it);
    }
    fn visit_ts_module_block(&mut self, it: &TSModuleBlock<'a>) {
      self.lists.push(List {
        items: infos(&it.directives, &it.body),
        end: it.span.end as usize - 1,
        start: None,
      });
      walk::walk_ts_module_block(self, it);
    }
    fn visit_switch_case(&mut self, it: &SwitchCase<'a>) {
      self.lists.push(List {
        items: infos(&[], &it.consequent),
        end: it.span.end as usize,
        start: None,
      });
      walk::walk_switch_case(self, it);
    }
  }
  let mut lists = Lists {
    lists: vec![List {
      items: infos(&program.directives, &program.body),
      end: program.source_text.len(),
      start: Some(0),
    }],
    positions,
  };
  lists.visit_program(program);
  lists.lists
}

/// The source a statement of a list occupies: its span, and for an export of
/// a decorated class the decorators written before `export` too (oxc's span
/// of the export starts at `export`). Insertions before the statement go
/// before its decorators, and its removal removes them.
pub fn item_extent(stmt: &Statement<'_>) -> Span {
  let span = stmt.span();
  let decorators = match stmt {
    Statement::ExportDeclaration(export) => match &export.declaration {
      Declaration::ClassDeclaration(class) => &class.decorators,
      _ => return span,
    },
    Statement::ExportDefaultDeclaration(export) => match &export.declaration {
      ExportDefaultDeclarationKind::ClassDeclaration(class) => &class.decorators,
      _ => return span,
    },
    _ => return span,
  };
  let start = decorators
    .iter()
    .map(|decorator| decorator.span.start)
    .fold(span.start, u32::min);
  Span::new(start, span.end)
}

/// Whether `stmt` is an export of a decorated class.
fn decorators_before(stmt: &Statement<'_>) -> bool {
  match stmt {
    Statement::ExportDeclaration(export) => matches!(
      &export.declaration,
      Declaration::ClassDeclaration(class) if !class.decorators.is_empty()
    ),
    Statement::ExportDefaultDeclaration(export) => matches!(
      &export.declaration,
      ExportDefaultDeclarationKind::ClassDeclaration(class) if !class.decorators.is_empty()
    ),
    _ => false,
  }
}

pub(crate) fn comment_ranges(program: &Program<'_>) -> Vec<Range<usize>> {
  let mut ranges: Vec<_> = program
    .comments
    .iter()
    .map(|c| c.span.start as usize..c.span.end as usize)
    .collect();
  ranges.sort_by_key(|r| (r.start, r.end));
  ranges.dedup();
  ranges
}

/// `statement_range`: an item's range, through the `;` after it when the
/// item can take one (within `limit`).
pub(crate) fn statement_range(
  source: &str,
  comments: &[Range<usize>],
  item: ItemInfo,
  limit: usize,
) -> Result<Range<usize>> {
  let span = item.span;
  let mut range = span.start as usize..span.end as usize;
  if source.get(range.clone()).is_none() {
    bail!("statement span is not owned by the source");
  }
  if !item.terminated || source[range.clone()].ends_with(';') {
    return Ok(range);
  }
  let mut cursor = range.end;
  while cursor < limit {
    if let Some(comment) = comments
      .iter()
      .find(|c| c.start == cursor && c.end <= limit)
    {
      cursor = comment.end;
      continue;
    }
    let Some(c) = source[cursor..limit].chars().next() else {
      break;
    };
    if c.is_whitespace() {
      cursor += c.len_utf8();
      continue;
    }
    if c == ';' {
      range.end = cursor + 1;
    }
    break;
  }
  Ok(range)
}

fn needs_asi_terminator(source: &str, item: ItemInfo, range: &Range<usize>, next: &str) -> bool {
  !source[range.clone()].ends_with(';') && item.expression_ending && starts_risky(next)
}

/// Splices `edits` into `source` (the text of `program`). `allocator` is
/// the arena of the edits' nodes (copies are made there for printing).
pub fn emit<'a>(
  allocator: &'a Allocator,
  source: &str,
  program: &Program<'a>,
  edits: Vec<Edit<'_, 'a>>,
  options: EmitOptions<'_>,
) -> Result<EmitOutput> {
  let comments = comment_ranges(program);
  let mut planner = plan::Planner {
    source,
    comments: &comments,
    allocator,
    regenerated: std::cell::RefCell::new(Vec::new()),
    gaps: options.gaps,
  };
  let mut text_edits = Vec::new();
  let mut inserts: Vec<(u32, Vec<Statement<'a>>)> = Vec::new();
  let mut removes: Vec<Span> = Vec::new();
  for edit in edits {
    match edit {
      Edit::ReplaceExpr { old, new } => text_edits.extend(planner.expr(old, &new)?),
      Edit::ReplaceJsxOpening { old, new } => {
        if !same::same_opening_header(old, &new) {
          bail!("JSX opening element header changed");
        }
        text_edits.extend(planner.jsx_attributes(old, &new)?);
      },
      Edit::InsertItems { at, items } => inserts.push((at, items)),
      Edit::RemoveItem { span } => removes.push(span),
      Edit::ReplaceText { start, end, text } => text_edits.push(TextEdit {
        start: start as usize,
        end: end as usize,
        new_text: text,
      }),
    }
  }
  let mut unguided = false;
  if !inserts.is_empty() || !removes.is_empty() {
    let mut positions: Vec<usize> = inserts
      .iter()
      .map(|(at, _)| *at as usize)
      .chain(removes.iter().map(|span| span.start as usize))
      .collect();
    positions.sort_unstable();
    let all_lists = lists(program, &positions);
    let mut used = vec![false; inserts.len()];
    let mut used_removes = vec![false; removes.len()];
    for list in &all_lists {
      let list_inserts: Vec<usize> = (0..inserts.len())
        .filter(|&i| !used[i])
        .filter(|&i| {
          let at = inserts[i].0 as usize;
          at == list.end
            || list.items.iter().any(|item| item.span.start as usize == at)
            || between_items(list, at)
        })
        .collect();
      let list_removes: Vec<usize> = (0..removes.len())
        .filter(|&i| !used_removes[i])
        .filter(|&i| list.items.iter().any(|item| item.span == removes[i]))
        .collect();
      if list_inserts.is_empty() && list_removes.is_empty() {
        continue;
      }
      for &i in &list_inserts {
        used[i] = true;
      }
      for &i in &list_removes {
        used_removes[i] = true;
      }
      let ops = ListOps {
        inserts: list_inserts
          .iter()
          .map(|&i| (inserts[i].0, &inserts[i].1[..]))
          .collect(),
        removes: list_removes.iter().map(|&i| removes[i]).collect(),
      };
      let (edits, list_unguided) = list_edits(&planner, list, &ops)?;
      unguided |= list_unguided;
      text_edits.extend(edits);
    }
    if used.contains(&false) {
      bail!("an insertion point is not the start or end of a statement list");
    }
    if used_removes.contains(&false) {
      bail!("a removed span is not a statement of the program");
    }
  }
  unguided |= guard::terminate_before_risky_starts(source, &comments, program, &mut text_edits);
  apply_annotation_changes(source, program, &comments, &mut text_edits)?;
  let mut output = apply_text_edits(source, options.file_name, text_edits, options.source_map)?;
  output.unguided = unguided;
  let mut regenerated = planner.regenerated.into_inner();
  regenerated.sort_unstable_by_key(|r| (r.start, r.end));
  output.regenerated = regenerated;
  Ok(output)
}

const OPTIMIZER_MARKERS: [&str; 4] = [
  "#__PURE__",
  "@__PURE__",
  "#__NO_SIDE_EFFECTS__",
  "@__NO_SIDE_EFFECTS__",
];

/// Whether `text` holds an optimizer marker (one scan for most comments,
/// which have no `__`).
fn has_optimizer_marker(text: &str) -> bool {
  text.contains("__") && OPTIMIZER_MARKERS.iter().any(|marker| text.contains(marker))
}

fn optimizer_marker_ranges(text: &str) -> Vec<Range<usize>> {
  let mut ranges = Vec::new();
  if !text.contains("__") {
    return ranges;
  }
  for marker in OPTIMIZER_MARKERS {
    for (start, _) in text.match_indices(marker) {
      ranges.push(start..start + marker.len());
    }
  }
  ranges.sort_by_key(|range| range.start);
  ranges
}

/// The comment without its optimizer markers (empty if nothing else stays).
fn strip_optimizer_markers(text: &str) -> String {
  let mut output = String::with_capacity(text.len());
  let mut cursor = 0;
  for range in optimizer_marker_ranges(text) {
    output.push_str(&text[cursor..range.start]);
    cursor = range.end;
  }
  output.push_str(&text[cursor..]);
  let content = output
    .strip_prefix("/*")
    .and_then(|value| value.strip_suffix("*/"))
    .or_else(|| output.strip_prefix("//"));
  if content.is_some_and(|value| value.trim().is_empty()) {
    String::new()
  } else {
    output
  }
}

#[derive(Clone)]
struct AnnotationChange {
  range: Range<usize>,
  replacement: String,
}

/// `annotation_changes`: the optimizer annotations whose target (the next
/// call, `new`, arrow, function or declaration through trivia and `(`) an
/// edit touches lose their markers.
fn annotation_changes(
  source: &str,
  program: &Program<'_>,
  comments: &[Range<usize>],
  edits: &[TextEdit],
) -> Vec<AnnotationChange> {
  let annotations: Vec<_> = comments
    .iter()
    .filter(|range| has_optimizer_marker(&source[(*range).clone()]))
    .collect();
  if annotations.is_empty() || edits.is_empty() {
    return Vec::new();
  }
  let mut gaps = Vec::new();
  for range in &annotations {
    let mut end = range.end;
    loop {
      if let Some(comment) = comments.iter().find(|comment| comment.start == end) {
        end = comment.end;
        continue;
      }
      let Some(c) = source[end..].chars().next() else {
        break;
      };
      if c.is_whitespace() || c == '(' {
        end += c.len_utf8();
      } else {
        break;
      }
    }
    gaps.push(range.end..end);
  }
  struct Targets<'g> {
    gaps: &'g [Range<usize>],
    targets: Vec<Option<Range<usize>>>,
    /// On the spine of an optional chain, where calls past the first `?.`
    /// are the IR's `OptCall`, which is no target.
    spine: bool,
  }
  impl Targets<'_> {
    fn target(&mut self, span: Span) {
      let range = span.start as usize..span.end as usize;
      for (gap, target) in self.gaps.iter().zip(&mut self.targets) {
        if gap.start <= range.start
          && range.start <= gap.end
          && target.as_ref().is_none_or(|old| {
            range.start < old.start || range.start == old.start && range.end > old.end
          })
        {
          *target = Some(range.clone());
        }
      }
    }
  }
  impl<'a> Visit<'a> for Targets<'_> {
    fn visit_expression(&mut self, it: &Expression<'a>) {
      // Only calls and members continue a chain's spine.
      let saved = self.spine;
      if !matches!(
        it,
        Expression::CallExpression(_)
          | Expression::StaticMemberExpression(_)
          | Expression::ComputedMemberExpression(_)
          | Expression::PrivateFieldExpression(_)
          | Expression::TSNonNullExpression(_)
      ) {
        self.spine = false;
      }
      walk::walk_expression(self, it);
      self.spine = saved;
    }
    fn visit_chain_expression(&mut self, it: &ChainExpression<'a>) {
      let saved = std::mem::replace(&mut self.spine, true);
      walk::walk_chain_expression(self, it);
      self.spine = saved;
    }
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
      // On a chain's spine, a call at or past the first `?.` is the IR's
      // `OptCall`; one before it is an ordinary `CallExpr`.
      let opt_call =
        self.spine && (it.optional || crate::print_oxc::chain_has_optional(&it.callee));
      if !opt_call {
        self.target(it.span);
      }
      let saved = self.spine;
      self.visit_expression(&it.callee);
      self.spine = false;
      if let Some(args) = &it.type_arguments {
        self.visit_ts_type_parameter_instantiation(args);
      }
      self.visit_arguments(&it.arguments);
      self.spine = saved;
    }
    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
      let saved = self.spine;
      self.visit_expression(&it.object);
      self.spine = false;
      self.visit_expression(&it.expression);
      self.spine = saved;
    }
    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
      self.target(it.span);
      walk::walk_new_expression(self, it);
    }
    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
      self.target(it.span);
      walk::walk_arrow_function_expression(self, it);
    }
    fn visit_function(&mut self, it: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
      self.target(it.span);
      walk::walk_function(self, it, flags);
    }
    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
      self.target(it.span);
      walk::walk_variable_declaration(self, it);
    }
  }
  let mut collector = Targets {
    gaps: &gaps,
    targets: vec![None; annotations.len()],
    spine: false,
  };
  collector.visit_program(program);
  annotations
    .into_iter()
    .zip(collector.targets)
    .filter_map(|(comment, target)| {
      let end = target.as_ref().map_or(comment.end, |range| range.end);
      let affected = edits.iter().any(|edit| {
        if edit.start == edit.end {
          comment.start <= edit.start && edit.start < end
        } else {
          edit.start < end && comment.start < edit.end
        }
      });
      affected.then(|| AnnotationChange {
        range: comment.clone(),
        replacement: strip_optimizer_markers(&source[comment.clone()]),
      })
    })
    .collect()
}

/// Applies the annotation changes: a marker copied into an edit's text is
/// stripped there (found through the ordered comments of a reparse of the
/// output, never by scanning strings), one left in place is stripped in
/// place.
fn apply_annotation_changes(
  source: &str,
  program: &Program<'_>,
  comments: &[Range<usize>],
  edits: &mut Vec<TextEdit>,
) -> Result<()> {
  edits.sort_by_key(|edit| (edit.start, edit.end));
  let changes = annotation_changes(source, program, comments, edits);
  if changes.is_empty() {
    return Ok(());
  }
  let first = apply_text_edits(source, "", edits.clone(), false)?;
  let mut emitted: Vec<Range<usize>> = crate::emitted_comments(&first.code, program.source_type)
    .map_err(|message| anyhow!("annotation preservation produced invalid syntax: {message}"))?;
  emitted.sort_by_key(|range| (range.start, range.end));
  emitted.dedup();
  let mut cursor = 0;
  let mut generated_changes = Vec::new();
  for original in comments {
    let text = &source[original.clone()];
    while cursor < emitted.len() && &first.code[emitted[cursor].clone()] != text {
      cursor += 1;
    }
    if cursor == emitted.len() {
      bail!("source edit dropped or reordered an original comment");
    }
    if let Some(change) = changes.iter().find(|change| change.range == *original) {
      generated_changes.push((emitted[cursor].clone(), change.clone()));
    }
    cursor += 1;
  }
  let mut spans = Vec::with_capacity(edits.len());
  let (mut old_cursor, mut new_cursor) = (0, 0);
  for edit in edits.iter() {
    new_cursor += edit.start - old_cursor;
    spans.push(new_cursor..new_cursor + edit.new_text.len());
    new_cursor += edit.new_text.len();
    old_cursor = edit.end;
  }
  let mut local: rustc_hash::FxHashMap<usize, Vec<TextEdit>> = rustc_hash::FxHashMap::default();
  let mut outside = Vec::new();
  for (generated, change) in generated_changes {
    if let Some((index, span)) = spans
      .iter()
      .enumerate()
      .find(|(_, span)| span.start <= generated.start && generated.end <= span.end)
    {
      local.entry(index).or_default().push(TextEdit {
        start: generated.start - span.start,
        end: generated.end - span.start,
        new_text: change.replacement,
      });
    } else {
      outside.push(TextEdit {
        start: change.range.start,
        end: change.range.end,
        new_text: change.replacement,
      });
    }
  }
  for (index, mut updates) in local {
    updates.sort_by_key(|edit| (edit.start, edit.end));
    let old = edits[index].new_text.clone();
    let mut replacement = String::new();
    let mut cursor = 0;
    for update in &updates {
      replacement.push_str(&old[cursor..update.start]);
      replacement.push_str(&update.new_text);
      cursor = update.end;
    }
    replacement.push_str(&old[cursor..]);
    edits[index].new_text = replacement;
  }
  edits.extend(outside);
  Ok(())
}

pub(crate) struct ListOps<'e, 'a> {
  pub(crate) inserts: Vec<(u32, &'e [Statement<'a>])>,
  pub(crate) removes: Vec<Span>,
}

/// `list` for the insertions and removals in one statement list.
pub(crate) fn list_edits(
  planner: &plan::Planner<'_, '_>,
  list: &List,
  ops: &ListOps<'_, '_>,
) -> Result<(Vec<TextEdit>, bool)> {
  let source = planner.source;
  let comments = planner.comments;
  let mut ranges = Vec::with_capacity(list.items.len());
  for (i, item) in list.items.iter().enumerate() {
    let limit = list
      .items
      .get(i + 1)
      .map_or(list.end, |next| next.span.start as usize);
    ranges.push(statement_range(source, comments, *item, limit)?);
  }
  let removed: Vec<bool> = list
    .items
    .iter()
    .map(|item| ops.removes.contains(&item.span))
    .collect();
  // The new sequence: kept original items and inserted items, in order.
  // An inserted item's position: an item's start, the list's end, or a
  // point between two items (`Edit::InsertItems`).
  enum Entry<'e, 'a> {
    Kept(usize),
    New(&'e Statement<'a>, usize),
  }
  let mut after: Vec<Entry<'_, '_>> = Vec::new();
  let mut unguided = false;
  // The insertions at `from..=to`, by position.
  let inserted_in = |from: usize, to: usize| -> Vec<(&Statement<'_>, usize)> {
    let mut found: Vec<(&Statement<'_>, usize)> = ops
      .inserts
      .iter()
      .filter(|(pos, _)| (from..=to).contains(&(*pos as usize)))
      .flat_map(|(pos, items)| items.iter().map(move |item| (item, *pos as usize)))
      .collect();
    found.sort_by_key(|(_, pos)| *pos);
    found
  };
  let mut placed = 0usize;
  for (i, item) in list.items.iter().enumerate() {
    let start = item.span.start as usize;
    // Between the previous item and this one, then at this one's start.
    let gap_start = match i.checked_sub(1) {
      Some(previous) => Some(list.items[previous].span.end as usize),
      None => list.start,
    };
    let gap = match gap_start {
      Some(gap_start) if start > gap_start => inserted_in(gap_start, start - 1),
      _ => Vec::new(),
    };
    for (stmt, pos) in gap {
      after.push(Entry::New(stmt, pos));
      placed += 1;
    }
    if removed[i] {
      continue;
    }
    for (stmt, pos) in inserted_in(start, start) {
      after.push(Entry::New(stmt, pos));
      placed += 1;
    }
    after.push(Entry::Kept(i));
  }
  let tail_from = list
    .items
    .last()
    .map_or(list.end, |last| last.span.end as usize);
  for (stmt, pos) in inserted_in(tail_from, list.end) {
    after.push(Entry::New(stmt, pos));
    placed += 1;
  }
  let total: usize = ops.inserts.iter().map(|(_, items)| items.len()).sum();
  if placed != total {
    bail!("an insertion point is the start of a removed statement");
  }
  // The directive prologue stays as it was: no item removed from it or
  // inserted before it, and no later string promoted into it.
  let directive_count = list
    .items
    .iter()
    .take_while(|item| item.directive_like)
    .count();
  let after_directives = after
    .iter()
    .take_while(|entry| match entry {
      Entry::Kept(i) => list.items[*i].directive_like,
      Entry::New(stmt, _) => is_string_statement(stmt),
    })
    .count();
  if after_directives != directive_count {
    bail!(
      "source edits must preserve the original directive prologue without promoting later strings"
    );
  }
  for (index, entry) in after.iter().take(directive_count).enumerate() {
    if !matches!(entry, Entry::Kept(i) if *i == index) {
      bail!("original directive items must retain their source-owned containers");
    }
  }
  let mut generated = Vec::new();
  for entry in &after {
    if let Entry::New(stmt, _) = entry {
      generated.push(planner.emit_statement(stmt)?);
    }
  }
  let mut edits = Vec::new();
  let mut terminators = rustc_hash::FxHashSet::default();
  let mut new_index = 0;
  let mut generated_at = Vec::new();
  for entry in &after {
    generated_at.push(match entry {
      Entry::New(..) => {
        new_index += 1;
        Some(new_index - 1)
      },
      Entry::Kept(_) => None,
    });
  }
  for i in 0..after.len().saturating_sub(1) {
    let Entry::Kept(old) = after[i] else {
      continue;
    };
    if matches!(after[i + 1], Entry::Kept(next) if next == old + 1) {
      continue;
    }
    let next = match after[i + 1] {
      Entry::Kept(next) => source[ranges[next].clone()].to_owned(),
      Entry::New(..) => generated[generated_at[i + 1].expect("a new entry")].clone(),
    };
    if needs_asi_terminator(source, list.items[old], &ranges[old], &next)
      && terminators.insert(ranges[old].end)
    {
      edits.push(TextEdit {
        start: ranges[old].end,
        end: ranges[old].end,
        new_text: ";".into(),
      });
    }
  }
  for (i, r) in ranges.iter().enumerate() {
    if removed[i] {
      edits.push(TextEdit {
        start: r.start,
        end: r.end,
        new_text: plan::retain_comments(source, comments, r, &[], String::new())?,
      });
    }
  }
  // Pending inserted items flush at their position: before the next kept
  // item, between two items, or at the end.
  let mut pending: Vec<(usize, &Statement<'_>)> = Vec::new();
  let mut pending_at: Option<usize> = None;
  let flush = |pending: &mut Vec<(usize, &Statement<'_>)>, position: usize, unguided: &mut bool| {
    let mut code = String::from("\n");
    for (index, stmt) in pending.drain(..) {
      let text = &generated[index];
      let self_contained = matches!(
        stmt,
        Statement::ImportDeclaration(_) | Statement::VariableDeclaration(_)
      ) && !matches!(stmt, Statement::VariableDeclaration(v) if v.kind.is_using())
        && text.trim_end().ends_with(';');
      if !self_contained {
        *unguided = true;
      }
      code.push_str(text);
      code.push('\n');
    }
    TextEdit {
      start: position,
      end: position,
      new_text: code,
    }
  };
  // A point between items (not an item's start or the list's end).
  let between = |pos: usize| {
    pos != list.end
      && !list
        .items
        .iter()
        .any(|item| item.span.start as usize == pos)
  };
  for (entry, index) in after.iter().zip(&generated_at) {
    match entry {
      Entry::Kept(i) => {
        if !pending.is_empty() {
          let at = pending_at.take().unwrap_or(ranges[*i].start);
          edits.push(flush(&mut pending, at, &mut unguided));
        }
      },
      Entry::New(stmt, pos) => {
        let at = between(*pos).then_some(*pos);
        if !pending.is_empty() && at != pending_at {
          let position = pending_at.unwrap_or(*pos);
          edits.push(flush(&mut pending, position, &mut unguided));
        }
        pending_at = at;
        pending.push((index.expect("a new entry"), stmt));
      },
    }
  }
  if !pending.is_empty() {
    let at = pending_at.unwrap_or(list.end);
    edits.push(flush(&mut pending, at, &mut unguided));
  }
  Ok((edits, unguided))
}

/// `apply_source_edits_with`: applies sorted, non-overlapping `edits` to
/// `source`, with the source map when `with_map`.
pub fn apply_text_edits(
  source: &str,
  file_name: &str,
  mut edits: Vec<TextEdit>,
  with_map: bool,
) -> Result<EmitOutput> {
  edits.sort_by_key(|edit| (edit.start, edit.end));
  let mut previous_end = 0;
  for edit in &edits {
    if edit.start < previous_end
      || edit.end < edit.start
      || source.get(edit.start..edit.end).is_none()
    {
      bail!(
        "overlapping or out-of-range source edit {}..{}",
        edit.start,
        edit.end
      );
    }
    previous_end = edit.end;
  }
  let mut code =
    String::with_capacity(source.len() + edits.iter().map(|e| e.new_text.len()).sum::<usize>());
  let mut cursor = 0;
  for edit in &edits {
    code.push_str(&source[cursor..edit.start]);
    code.push_str(&edit.new_text);
    cursor = edit.end;
  }
  code.push_str(&source[cursor..]);
  let map = if with_map {
    Some(source_map::from_edits(source, file_name, &edits)?)
  } else {
    None
  };
  Ok(EmitOutput {
    code,
    edits,
    map,
    unguided: false,
    regenerated: Vec::new(),
  })
}

/// The output check: parses `code` (as `source_type`) and compares it with
/// `expected`, the rewritten program, ignoring spans, `raw` text and
/// parentheses. Errors name the first difference.
pub fn check_output(
  code: &str,
  source_type: oxc_span::SourceType,
  expected: &Program<'_>,
) -> Result<()> {
  let allocator = Allocator::default();
  let ret = crate::parse_source(
    &allocator,
    code,
    source_type,
    oxc_parser::ParseOptions {
      preserve_parens: false,
      enable_ident_hashes: true,
      ..oxc_parser::ParseOptions::default()
    },
    false,
  );
  // The input's parse tolerates these (see `tolerated`); the output keeps that
  // syntax as authored.
  if let Some(error) = ret
    .diagnostics
    .iter()
    .find(|error| !crate::tolerated(error))
  {
    return Err(anyhow!("emitted code does not parse: {}", error.message));
  }
  check_output_program(&allocator, ret.program, expected)
}

/// `check_output` for emitted code the caller parsed (Flow output, read the
/// way its input was read).
pub fn check_output_program<'a>(
  allocator: &'a Allocator,
  mut emitted: Program<'a>,
  expected: &Program<'_>,
) -> Result<()> {
  use oxc_span::ContentEq;
  // oxc's optimizer hints (set by parentheses and annotations) are not
  // part of the rewritten program's meaning.
  oxc_ast_visit::VisitMut::visit_program(&mut ClearHints, &mut emitted);
  strip_parens(allocator, &mut emitted);
  let scratch = Allocator::default();
  let mut expected = oxc_allocator::CloneIn::clone_in(expected, &scratch);
  strip_parens(&scratch, &mut expected);
  oxc_ast_visit::VisitMut::visit_program(&mut ClearHints, &mut expected);
  oxc_ast_visit::VisitMut::visit_program(
    &mut JsxStringsAsWritten {
      allocator: &scratch,
    },
    &mut expected,
  );
  if emitted.directives.len() != expected.directives.len()
    || !emitted
      .directives
      .iter()
      .zip(&expected.directives)
      .all(|(a, b)| a.content_eq(b))
  {
    bail!("emitted code changes the directive prologue");
  }
  // Top-level empty statements mean nothing once the prologue is compared:
  // a `;` that kept a string after a blanked Flow declaration from reading
  // as a directive is not read back when statements go ahead of it.
  let emitted_body: Vec<&Statement<'_>> = emitted
    .body
    .iter()
    .filter(|statement| !matches!(statement, Statement::EmptyStatement(_)))
    .collect();
  let expected_body: Vec<&Statement<'_>> = expected
    .body
    .iter()
    .filter(|statement| !matches!(statement, Statement::EmptyStatement(_)))
    .collect();
  if emitted_body.len() != expected_body.len() {
    bail!(
      "emitted code has {} statements, the rewritten program {}",
      emitted_body.len(),
      expected_body.len()
    );
  }
  for (index, (a, b)) in emitted_body.iter().zip(&expected_body).enumerate() {
    if !a.content_eq(b) {
      if std::env::var_os("STYLEX_DEBUG_OUTPUT_CHECK").is_some() {
        eprintln!("emitted:\n{a:#?}\nexpected:\n{b:#?}");
      }
      bail!("emitted statement {index} differs from the rewritten program");
    }
  }
  Ok(())
}

/// Generated JSX attribute strings of the rewritten program, as the emitted
/// code reads them back. JSX strings have no escapes, and a generated
/// attribute string is spelled as Babel spells it (escaped, as in JavaScript),
/// so `"a\\b"` reads back as two backslashes where the rewritten program holds
/// one. Authored attribute strings already hold their written text.
struct JsxStringsAsWritten<'a> {
  allocator: &'a Allocator,
}

impl<'a> oxc_ast_visit::VisitMut<'a> for JsxStringsAsWritten<'a> {
  fn visit_jsx_attribute(&mut self, it: &mut JSXAttribute<'a>) {
    if let Some(JSXAttributeValue::StringLiteral(value)) = &mut it.value
      && crate::print_oxc::is_dummy(value.span)
    {
      let written = match &value.raw {
        Some(raw) if raw.len() >= 2 => Some(raw.as_str()[1..raw.len() - 1].to_string()),
        Some(_) => None,
        None => value
          .value
          .as_str()
          .filter(|text| !text.contains('"'))
          .map(|text| {
            let quoted = crate::print_oxc::js_string_literal(text);
            quoted[1..quoted.len() - 1].to_string()
          }),
      };
      if let Some(written) = written {
        value.value = oxc_str::JSStr::from_str_in(&written, &self.allocator);
      }
    }
    oxc_ast_visit::walk_mut::walk_jsx_attribute(self, it);
  }
}

fn strip_parens<'a>(allocator: &'a Allocator, program: &mut Program<'a>) {
  use oxc_allocator::TakeIn;
  use oxc_ast_visit::{VisitMut, walk_mut};
  // Also rehashes identifiers: `Ident` equality includes oxc's precomputed
  // hash, and the rewritten program may mix hashed and unhashed names.
  struct Strip<'a>(&'a Allocator);
  impl<'a> VisitMut<'a> for Strip<'a> {
    fn visit_identifier_reference(&mut self, it: &mut IdentifierReference<'a>) {
      it.name = it.name.as_str().into();
    }
    fn visit_binding_identifier(&mut self, it: &mut BindingIdentifier<'a>) {
      it.name = it.name.as_str().into();
    }
    fn visit_identifier_name(&mut self, it: &mut IdentifierName<'a>) {
      it.name = it.name.as_str().into();
    }
    fn visit_label_identifier(&mut self, it: &mut LabelIdentifier<'a>) {
      it.name = it.name.as_str().into();
    }
    fn visit_private_identifier(&mut self, it: &mut PrivateIdentifier<'a>) {
      it.name = it.name.as_str().into();
    }
    fn visit_jsx_identifier(&mut self, it: &mut JSXIdentifier<'a>) {
      it.name = it.name.as_str().into();
    }
    // A generated literal has no raw text and the reparsed one does; the
    // values are compared. Printing decides `pife` (a parenthesized call),
    // which the core does not set.
    fn visit_string_literal(&mut self, it: &mut StringLiteral<'a>) {
      it.raw = None;
    }
    fn visit_numeric_literal(&mut self, it: &mut NumericLiteral<'a>) {
      it.raw = None;
    }
    fn visit_big_int_literal(&mut self, it: &mut BigIntLiteral<'a>) {
      it.raw = None;
    }
    fn visit_reg_exp_literal(&mut self, it: &mut RegExpLiteral<'a>) {
      it.raw = None;
    }
    fn visit_arrow_function_expression(&mut self, it: &mut ArrowFunctionExpression<'a>) {
      it.pife = false;
      walk_mut::walk_arrow_function_expression(self, it);
    }
    fn visit_function(&mut self, it: &mut Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
      it.pife = false;
      walk_mut::walk_function(self, it, flags);
    }
    fn visit_expression(&mut self, it: &mut Expression<'a>) {
      while let Expression::ParenthesizedExpression(p) = it {
        let inner = p.expression.take_in(&self.0);
        *it = inner;
      }
      walk_mut::walk_expression(self, it);
    }
    fn visit_ts_type(&mut self, it: &mut TSType<'a>) {
      while let TSType::TSParenthesizedType(p) = it {
        let inner = p.type_annotation.take_in(&self.0);
        *it = inner;
      }
      walk_mut::walk_ts_type(self, it);
    }
    // `(f<T>)(x)` and `f<T>(x)` call the same thing; the first keeps its
    // instantiation as the callee once parentheses are gone. Both read as
    // the second.
    fn visit_call_expression(&mut self, it: &mut CallExpression<'a>) {
      walk_mut::walk_call_expression(self, it);
      if it.type_arguments.is_none()
        && let Expression::TSInstantiationExpression(inst) = &mut it.callee
      {
        let arguments = inst.type_arguments.take_in(&self.0);
        let callee = inst.expression.take_in(&self.0);
        it.callee = callee;
        it.type_arguments = Some(oxc_allocator::Box::new_in(arguments, &self.0));
      }
    }
    fn visit_new_expression(&mut self, it: &mut NewExpression<'a>) {
      walk_mut::walk_new_expression(self, it);
      if it.type_arguments.is_none()
        && let Expression::TSInstantiationExpression(inst) = &mut it.callee
      {
        let arguments = inst.type_arguments.take_in(&self.0);
        let callee = inst.expression.take_in(&self.0);
        it.callee = callee;
        it.type_arguments = Some(oxc_allocator::Box::new_in(arguments, &self.0));
      }
    }
    fn visit_tagged_template_expression(&mut self, it: &mut TaggedTemplateExpression<'a>) {
      walk_mut::walk_tagged_template_expression(self, it);
      if it.type_arguments.is_none()
        && let Expression::TSInstantiationExpression(inst) = &mut it.tag
      {
        let arguments = inst.type_arguments.take_in(&self.0);
        let tag = inst.expression.take_in(&self.0);
        it.tag = tag;
        it.type_arguments = Some(oxc_allocator::Box::new_in(arguments, &self.0));
      }
    }
  }
  Strip(allocator).visit_program(program);
}
