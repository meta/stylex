//! The transformed program's changes as edits for the splice emitter.
//!
//! The transform logs the authored expressions it replaced (by span, with a
//! tag in the new node's id), the expressions and JSX opening elements it
//! changed in place, and the authored nodes it changed in ways those do not
//! describe (`touched`). Top-level statements it inserted have dummy spans;
//! statements it removed are missing. From those:
//!
//! - each surviving authored statement whose changes the log explains gets
//!   one edit per outermost logged node (`ReplaceExpr`, `ReplaceJsxOpening`),
//!   as today's guided emission splices them;
//! - a statement with a touched node is printed whole in its place (it is
//!   then left to the output check, as today's general planner was);
//! - inserted runs become `InsertItems` before the next surviving authored
//!   statement (or at the end), removed statements `RemoveItem`;
//! - a theme import whose source literal `rewriteAliases` rewrote, and which
//!   changed in no other way, gets only that literal rewritten.

use anyhow::{anyhow, Result};
use rustc_hash::{FxHashMap, FxHashSet};

use stylex_frontend_oxc::emit::{item_extent, Edit};
use stylex_oxc_ast::{
    allocator::Allocator,
    ast::{Expression, JSXOpeningElement, Program, Statement},
    clone_keep,
    span::{ContentEq, GetSpan, Span},
    visit::{walk, walk_mut, Visit, VisitMut},
};
use stylex_transform::EmitLog;

type Key = (u32, u32);

fn key(span: Span) -> Key {
    (span.start, span.end)
}

fn is_dummy(span: Span) -> bool {
    span.start == 0 && span.end == 0
}

/// Spans merged into sorted disjoint ranges, for skipping the parts of a
/// program no logged node can be in.
struct Ranges(Vec<Key>);

impl Ranges {
    fn new(keys: impl Iterator<Item = Key>) -> Self {
        // An empty span counts as its first byte.
        let mut keys: Vec<Key> = keys
            .map(|(start, end)| (start, end.max(start.saturating_add(1))))
            .collect();
        keys.sort_unstable();
        let mut merged: Vec<Key> = Vec::with_capacity(keys.len());
        for (start, end) in keys {
            match merged.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        Self(merged)
    }

    /// Whether a node at `span` may hold a node at one of the ranges: its span
    /// is empty (a generated node) or meets one.
    fn reached(&self, span: Span) -> bool {
        if span.end <= span.start {
            return true;
        }
        let first = self.0.partition_point(|&(_, end)| end <= span.start);
        self.0
            .get(first)
            .is_some_and(|&(start, _)| start < span.end)
    }
}

pub(super) struct Planned<'p, 'a> {
    pub edits: Vec<Edit<'p, 'a>>,
    /// Some statement was printed whole (its changes are not in the log).
    pub unguided: bool,
}

/// The compiled nodes the log points at, found in the transformed program.
struct Collect<'t, 'a> {
    tags: &'t FxHashSet<u32>,
    modified: &'t FxHashSet<Key>,
    openings: &'t FxHashSet<Key>,
    by_tag: FxHashMap<u32, &'t Expression<'a>>,
    by_span: FxHashMap<Key, &'t Expression<'a>>,
    opening_by_span: FxHashMap<Key, &'t JSXOpeningElement<'a>>,
    ambiguous: bool,
}

impl<'t, 'a> Collect<'t, 'a> {
    fn expression(&mut self, expr: &'t Expression<'a>) -> bool {
        let id = expr.node_id().index() as u32;
        if self.tags.contains(&id) {
            if self.by_tag.insert(id, expr).is_some() {
                self.ambiguous = true;
            }
            return true;
        }
        let span = expr.span();
        if !is_dummy(span) && self.modified.contains(&key(span)) {
            if self.by_span.insert(key(span), expr).is_some() {
                self.ambiguous = true;
            }
            return true;
        }
        false
    }
}

/// Visits the transformed program by reference, so the nodes found keep the
/// program's lifetime.
fn collect<'t, 'a>(collector: &mut Collect<'t, 'a>, program: &'t Program<'a>) {
    struct Walker<'c, 't, 'a> {
        collector: &'c mut Collect<'t, 'a>,
    }
    impl<'t, 'a> Visit<'a> for Walker<'_, 't, 'a> {
        fn visit_expression(&mut self, expr: &Expression<'a>) {
            // SAFETY: every expression visited is a node of `program`, borrowed for `'t` by the
            // caller; the visitor API hands out shorter borrows of the same nodes.
            let expr: &'t Expression<'a> = unsafe { &*std::ptr::from_ref(expr) };
            if self.collector.expression(expr) {
                return;
            }
            walk::walk_expression(self, expr);
        }

        fn visit_jsx_opening_element(&mut self, opening: &JSXOpeningElement<'a>) {
            // SAFETY: as in `visit_expression`.
            let opening: &'t JSXOpeningElement<'a> = unsafe { &*std::ptr::from_ref(opening) };
            if !is_dummy(opening.span)
                && self.collector.openings.contains(&key(opening.span))
                && self
                    .collector
                    .opening_by_span
                    .insert(key(opening.span), opening)
                    .is_some()
            {
                self.collector.ambiguous = true;
            }
            walk::walk_jsx_opening_element(self, opening);
        }
    }
    Walker { collector }.visit_program(program);
}

/// Finds the outermost logged nodes of one authored statement.
struct Substitute<'c, 'p, 'a> {
    allocator: &'a Allocator,
    /// The logged spans: the authored nodes a substitution can be at.
    logged: &'c Ranges,
    replaced: &'c FxHashMap<Key, u32>,
    by_tag: &'c FxHashMap<u32, &'c Expression<'a>>,
    by_span: &'c FxHashMap<Key, &'c Expression<'a>>,
    opening_by_span: &'c FxHashMap<Key, &'c JSXOpeningElement<'a>>,
    edits: Vec<Edit<'p, 'a>>,
    missing: bool,
}

impl<'p, 'a> Substitute<'_, 'p, 'a> {
    fn statement(&mut self, statement: &'p Statement<'a>) {
        struct Walker<'s, 'c, 'p, 'a> {
            substitute: &'s mut Substitute<'c, 'p, 'a>,
        }
        impl<'p, 'a> Visit<'a> for Walker<'_, '_, 'p, 'a> {
            fn visit_expression(&mut self, expr: &Expression<'a>) {
                // SAFETY: the statement walked is a node of the authored program, borrowed for
                // `'p` by the caller; the visitor API hands out shorter borrows of its nodes.
                let expr: &'p Expression<'a> = unsafe { &*std::ptr::from_ref(expr) };
                let span = expr.span();
                if !is_dummy(span) {
                    let new = match self.substitute.replaced.get(&key(span)) {
                        Some(tag) => Some(self.substitute.by_tag.get(tag).copied()),
                        None => self
                            .substitute
                            .by_span
                            .get(&key(span))
                            .map(|expr| Some(*expr)),
                    };
                    match new {
                        Some(Some(new)) => {
                            let new = clone_keep(new, self.substitute.allocator);
                            self.substitute
                                .edits
                                .push(Edit::ReplaceExpr { old: expr, new });
                            return;
                        }
                        Some(None) => {
                            self.substitute.missing = true;
                            return;
                        }
                        None => {}
                    }
                    if !self.substitute.logged.reached(span) {
                        return;
                    }
                }
                walk::walk_expression(self, expr);
            }

            fn visit_jsx_opening_element(&mut self, opening: &JSXOpeningElement<'a>) {
                // SAFETY: as in `visit_expression`.
                let opening: &'p JSXOpeningElement<'a> = unsafe { &*std::ptr::from_ref(opening) };
                if !is_dummy(opening.span) {
                    if let Some(new) = self.substitute.opening_by_span.get(&key(opening.span)) {
                        let new = clone_keep(*new, self.substitute.allocator);
                        self.substitute
                            .edits
                            .push(Edit::ReplaceJsxOpening { old: opening, new });
                        return;
                    }
                }
                walk::walk_jsx_opening_element(self, opening);
            }
        }
        Walker { substitute: self }.visit_statement(statement);
    }
}

/// The authored statement with every outermost logged node swapped for its compiled
/// counterpart: today's guided emission's copy, which must equal the compiled statement for
/// the log to explain the statement's changes.
fn substituted<'a>(
    allocator: &'a Allocator,
    old: &Statement<'a>,
    replaced: &FxHashMap<Key, u32>,
    by_tag: &FxHashMap<u32, &Expression<'a>>,
    by_span: &FxHashMap<Key, &Expression<'a>>,
    opening_by_span: &FxHashMap<Key, &JSXOpeningElement<'a>>,
    removed: &FxHashSet<Key>,
) -> Statement<'a> {
    struct Swap<'m, 'a> {
        allocator: &'a Allocator,
        replaced: &'m FxHashMap<Key, u32>,
        by_tag: &'m FxHashMap<u32, &'m Expression<'a>>,
        by_span: &'m FxHashMap<Key, &'m Expression<'a>>,
        opening_by_span: &'m FxHashMap<Key, &'m JSXOpeningElement<'a>>,
        removed: &'m FxHashSet<Key>,
    }
    impl<'a> VisitMut<'a> for Swap<'_, 'a> {
        fn visit_statements(&mut self, it: &mut stylex_oxc_ast::allocator::Vec<'a, Statement<'a>>) {
            if !self.removed.is_empty() {
                it.retain(|statement| !self.removed.contains(&key(statement.span())));
            }
            walk_mut::walk_statements(self, it);
        }

        fn visit_expression(&mut self, expr: &mut Expression<'a>) {
            let span = expr.span();
            if !is_dummy(span) {
                let new = match self.replaced.get(&key(span)) {
                    Some(tag) => self.by_tag.get(tag).copied(),
                    None => self.by_span.get(&key(span)).copied(),
                };
                if let Some(new) = new {
                    *expr = clone_keep(new, self.allocator);
                    return;
                }
            }
            walk_mut::walk_expression(self, expr);
        }

        fn visit_jsx_opening_element(&mut self, opening: &mut JSXOpeningElement<'a>) {
            if !is_dummy(opening.span) {
                if let Some(new) = self.opening_by_span.get(&key(opening.span)) {
                    *opening = clone_keep(*new, self.allocator);
                    return;
                }
            }
            walk_mut::walk_jsx_opening_element(self, opening);
        }
    }
    let mut copy = clone_keep(old, allocator);
    Swap {
        allocator,
        replaced,
        by_tag,
        by_span,
        opening_by_span,
        removed,
    }
    .visit_statement(&mut copy);
    copy
}

/// Today's general planner, from a statement down to the expressions it rewrites (`root`,
/// `decl`, `function_body`, `list` in the IR emitter), for statements whose changes the
/// transform did not log: each changed expression the descent reaches becomes one
/// `ReplaceExpr`, which the splice emitter plans further. `None` where the planner would have
/// rewritten the statement as a region (printed whole here).
fn general_root<'p, 'a>(
    allocator: &'a Allocator,
    old: &'p Statement<'a>,
    new: &Statement<'a>,
    removed: &FxHashSet<Key>,
    edits: &mut Vec<Edit<'p, 'a>>,
) -> Option<()> {
    if old.content_eq(new) {
        return Some(());
    }
    let mut replace = |old: &'p Expression<'a>, new: &Expression<'a>| {
        if !old.content_eq(new) {
            edits.push(Edit::ReplaceExpr {
                old,
                new: clone_keep(new, allocator),
            });
        }
    };
    match (old, new) {
        (Statement::ExpressionStatement(old), Statement::ExpressionStatement(new)) => {
            replace(&old.expression, &new.expression);
            Some(())
        }
        (Statement::ReturnStatement(old), Statement::ReturnStatement(new)) => {
            match (&old.argument, &new.argument) {
                (Some(old), Some(new)) => {
                    replace(old, new);
                    Some(())
                }
                _ => None,
            }
        }
        (Statement::ThrowStatement(old), Statement::ThrowStatement(new)) => {
            replace(&old.argument, &new.argument);
            Some(())
        }
        (Statement::ExportDefaultDeclaration(old), Statement::ExportDefaultDeclaration(new)) => {
            match (
                old.declaration.as_expression(),
                new.declaration.as_expression(),
            ) {
                (Some(old), Some(new)) => {
                    replace(old, new);
                    Some(())
                }
                _ => None,
            }
        }
        (Statement::BlockStatement(old), Statement::BlockStatement(new)) => {
            general_list(allocator, &old.body, &new.body, removed, edits)
        }
        (Statement::ExportDeclaration(old), Statement::ExportDeclaration(new)) => general_decl(
            allocator,
            &old.declaration,
            &new.declaration,
            removed,
            edits,
        ),
        (Statement::VariableDeclaration(_), Statement::VariableDeclaration(_))
        | (Statement::FunctionDeclaration(_), Statement::FunctionDeclaration(_)) => {
            let (Some(old), Some(new)) = (old.as_declaration(), new.as_declaration()) else {
                return None;
            };
            general_decl(allocator, old, new, removed, edits)
        }
        _ => None,
    }
}

fn general_decl<'p, 'a>(
    allocator: &'a Allocator,
    old: &'p stylex_oxc_ast::ast::Declaration<'a>,
    new: &stylex_oxc_ast::ast::Declaration<'a>,
    removed: &FxHashSet<Key>,
    edits: &mut Vec<Edit<'p, 'a>>,
) -> Option<()> {
    use stylex_oxc_ast::ast::Declaration;
    match (old, new) {
        (Declaration::FunctionDeclaration(old), Declaration::FunctionDeclaration(new)) => {
            // `function_body`: the header must not change; the bodies' statements are planned.
            if !old.id.content_eq(&new.id)
                || !old.params.content_eq(&new.params)
                || old.r#async != new.r#async
                || old.generator != new.generator
                || !old.type_parameters.content_eq(&new.type_parameters)
                || !old.return_type.content_eq(&new.return_type)
            {
                return None;
            }
            match (&old.body, &new.body) {
                (Some(old), Some(new)) if old.span == new.span => {
                    general_list(allocator, &old.statements, &new.statements, removed, edits)
                }
                (None, None) => Some(()),
                _ => None,
            }
        }
        (Declaration::VariableDeclaration(old), Declaration::VariableDeclaration(new))
            if old.kind == new.kind
                && old.declare == new.declare
                && old.declarations.len() == new.declarations.len()
                && old
                    .declarations
                    .iter()
                    .zip(&new.declarations)
                    .all(|(old, new)| {
                        old.id.content_eq(&new.id) && old.definite == new.definite
                    }) =>
        {
            for (old, new) in old.declarations.iter().zip(&new.declarations) {
                match (&old.init, &new.init) {
                    (Some(old), Some(new)) => {
                        if !old.content_eq(new) {
                            edits.push(Edit::ReplaceExpr {
                                old,
                                new: clone_keep(new, allocator),
                            });
                        }
                    }
                    (None, None) => {}
                    _ => return None,
                }
            }
            Some(())
        }
        _ => None,
    }
}

/// `list` for a nested statement list whose statements kept their places, but for the ones
/// the core removed (`removed`), which are removed from the text.
fn general_list<'p, 'a>(
    allocator: &'a Allocator,
    old: &'p [Statement<'a>],
    new: &[Statement<'a>],
    removed: &FxHashSet<Key>,
    edits: &mut Vec<Edit<'p, 'a>>,
) -> Option<()> {
    let kept: Vec<&'p Statement<'a>> = old
        .iter()
        .filter(|statement| !removed.contains(&key(statement.span())))
        .collect();
    if kept.len() != new.len()
        || kept
            .iter()
            .zip(new)
            .any(|(old, new)| old.span() != new.span())
    {
        return None;
    }
    for statement in old {
        if removed.contains(&key(statement.span())) {
            edits.push(Edit::RemoveItem {
                span: statement.span(),
            });
        }
    }
    for (old, new) in kept.into_iter().zip(new) {
        general_root(allocator, old, new, removed, edits)?;
    }
    Some(())
}

/// Refuses to reprint the authored statement at `span` of Flow input when the reprint would
/// lose Flow syntax the AST does not carry (see `FlowSource::unrestorable`).
fn check_flow_reprint(
    flow_unrestorable: Option<Option<&[std::ops::Range<u32>]>>,
    span: Span,
) -> Result<()> {
    let lost = match flow_unrestorable {
        None => false,
        Some(None) => true,
        Some(Some(ranges)) => ranges
            .iter()
            .any(|range| range.start < span.end && span.start < range.end),
    };
    if lost {
        return Err(anyhow!(
            "the compiler would have to reprint a statement with Flow syntax it cannot \
             reproduce (at {}..{}); the file is left uncompiled rather than changed",
            span.start,
            span.end
        ));
    }
    Ok(())
}

/// `check_flow_reprint` for the nodes `edits` replace: the emitter may reprint them.
fn check_flow_replacements(
    flow_unrestorable: Option<Option<&[std::ops::Range<u32>]>>,
    edits: &[Edit<'_, '_>],
) -> Result<()> {
    if flow_unrestorable.is_none() {
        return Ok(());
    }
    for edit in edits {
        match edit {
            Edit::ReplaceExpr { old, .. } => check_flow_reprint(flow_unrestorable, old.span())?,
            // The header stays and so do attributes kept as written; an attribute kept in
            // place with other content may be reprinted in part.
            Edit::ReplaceJsxOpening { old, new } => {
                for attribute in &old.attributes {
                    let span = attribute.span();
                    let changed = new
                        .attributes
                        .iter()
                        .find(|kept| kept.span() == span)
                        .is_some_and(|kept| !kept.content_eq(attribute));
                    if changed {
                        check_flow_reprint(flow_unrestorable, span)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Where generated statements go that are inserted before the authored statement at `next`
/// (or the end of the file), in Flow input read through Flow's parser. Flow declarations
/// (`type`, `export type`, `declare`, ...) were blanked, so they are not statements in the
/// AST; when the inserted statements replace authored ones (`origin`: where the last of
/// those ended, or 0 at the program's start), they go before the first blanked declaration
/// after them, where Babel's statement list puts them, rather than after the declarations.
fn flow_insert_at(blanked: &[std::ops::Range<u32>], origin: Option<u32>, next: u32) -> u32 {
    let Some(origin) = origin else {
        return next;
    };
    let first = blanked.partition_point(|range| range.start < origin);
    match blanked.get(first) {
        Some(range) if range.start < next => range.start,
        _ => next,
    }
}

/// Whether a logged or touched span lies inside `span`.
fn inside(keys: &[Key], span: Span) -> bool {
    let start = keys.partition_point(|key| key.0 < span.start);
    keys[start..]
        .iter()
        .take_while(|key| key.0 <= span.end)
        .any(|key| key.1 <= span.end)
}

/// The edits that turn the authored program `original` (the text `source`)
/// into the transformed `program`. `top_level_spans` are the spans of the
/// transformed program's statements before the transform ran.
#[allow(clippy::too_many_arguments)]
pub(super) fn build<'p, 'a>(
    allocator: &'a Allocator,
    source: &str,
    original: &'p Program<'a>,
    program: &Program<'a>,
    top_level_spans: &[Span],
    log: &EmitLog,
    alias_rewrites: &[(Span, String)],
    flow_unrestorable: Option<Option<&[std::ops::Range<u32>]>>,
) -> Result<Planned<'p, 'a>> {
    let mut replaced: FxHashMap<Key, u32> = FxHashMap::default();
    for (span, tag) in &log.replaced_exprs {
        // Two replacements at one span: the log cannot say which is final.
        if replaced.insert(key(*span), tag.index() as u32).is_some() {
            return Err(anyhow!("two replacements of one authored expression"));
        }
    }
    let tags: FxHashSet<u32> = replaced.values().copied().collect();
    let modified: FxHashSet<Key> = log.modified_exprs.iter().map(|span| key(*span)).collect();
    let openings: FxHashSet<Key> = log
        .modified_jsx_openings
        .iter()
        .map(|span| key(*span))
        .collect();
    let mut logged: Vec<Key> = replaced
        .keys()
        .chain(&modified)
        .chain(&openings)
        .copied()
        .collect();
    logged.sort_unstable();
    let mut touched: Vec<Key> = log.touched.iter().map(|span| key(*span)).collect();
    touched.sort_unstable();
    let mut unlogged: Vec<Key> = log.unlogged.iter().map(|span| key(*span)).collect();
    unlogged.sort_unstable();
    let mut removed: Vec<Key> = log
        .removed_statements
        .iter()
        .map(|span| key(*span))
        .collect();
    removed.sort_unstable();
    let removed_set: FxHashSet<Key> = removed.iter().copied().collect();

    let logged_ranges = Ranges::new(logged.iter().copied());
    let mut collector = Collect {
        tags: &tags,
        modified: &modified,
        openings: &openings,
        by_tag: FxHashMap::default(),
        by_span: FxHashMap::default(),
        opening_by_span: FxHashMap::default(),
        ambiguous: false,
    };
    collect(&mut collector, program);
    if collector.ambiguous {
        return Err(anyhow!(
            "a logged node appears twice in the compiled program"
        ));
    }
    let Collect {
        by_tag,
        by_span,
        opening_by_span,
        ..
    } = collector;

    // The authored statements by span, and the transformed ones that kept theirs.
    let authored: FxHashMap<Key, &'p Statement<'a>> = original
        .body
        .iter()
        .map(|statement| (key(statement.span()), statement))
        .collect();
    let original_spans: FxHashSet<Key> = top_level_spans.iter().map(|span| key(*span)).collect();
    let surviving: FxHashSet<Key> = program
        .body
        .iter()
        .map(|statement| key(statement.span()))
        .filter(|span| original_spans.contains(span))
        .collect();

    let mut edits: Vec<Edit<'p, 'a>> = Vec::new();
    let mut unguided = false;

    // Where an authored top-level statement's text starts and ends: decorators written
    // before `export` belong to the exported class.
    let extent_of = |span: Span| {
        authored
            .get(&key(span))
            .map_or(span, |statement| item_extent(statement))
    };
    for span in top_level_spans {
        if !surviving.contains(&key(*span)) {
            edits.push(Edit::RemoveItem {
                span: extent_of(*span),
            });
        }
    }

    // Where a run of generated statements goes when the statements it replaces were followed
    // by blanked Flow declarations (see `flow_insert_at`).
    let flow_ranges: &[std::ops::Range<u32>] = match flow_unrestorable {
        Some(Some(ranges)) => ranges,
        _ => &[],
    };
    let mut removed_top: Vec<Span> = top_level_spans
        .iter()
        .filter(|span| !surviving.contains(&key(**span)))
        .copied()
        .collect();
    removed_top.sort_unstable_by_key(|span| (span.start, span.end));
    // The end of the last authored statement removed or reprinted since the last insertion
    // (the program's start before the first statement: Babel puts statements inserted
    // before the first one at the start of the list, ahead of any declaration).
    let mut origin: Option<u32> = Some(0);
    let mut previous_end = 0u32;
    let mut pending: Vec<Statement<'a>> = Vec::new();
    for statement in &program.body {
        let span = statement.span();
        if surviving.contains(&key(span)) && span.start >= previous_end {
            let gap = removed_top.partition_point(|removed| removed.start < previous_end);
            for removed in removed_top[gap..]
                .iter()
                .take_while(|removed| removed.end <= span.start)
            {
                origin = Some(origin.map_or(removed.end, |end| end.max(removed.end)));
            }
        }
        if !surviving.contains(&key(span)) {
            // Inserted (a generated statement).
            pending.push(clone_keep(statement, allocator));
            continue;
        }
        let Some(&old) = authored.get(&key(span)) else {
            return Err(anyhow!("a surviving statement has no authored counterpart"));
        };
        // The statement's own `span` identifies it; `extent` is the text it occupies.
        let statement_span = span;
        let span = item_extent(old);
        let mut item_edits: Vec<Edit<'p, 'a>> = Vec::new();
        let mut reprint = false;
        if let Statement::ImportDeclaration(import) = old {
            if let Some((literal, value)) = alias_rewrites
                .iter()
                .find(|(literal, _)| *literal == import.source.span)
            {
                item_edits.push(Edit::ReplaceText {
                    start: literal.start,
                    end: literal.end,
                    text: crate::utils::js_literal::string_literal(value),
                });
            }
        }
        // The authored nodes the logged rewrites replace whole.
        let mut covered: Vec<Key> = Vec::new();
        if inside(&logged, span) {
            let mut substitute = Substitute {
                allocator,
                logged: &logged_ranges,
                replaced: &replaced,
                by_tag: &by_tag,
                by_span: &by_span,
                opening_by_span: &opening_by_span,
                edits: Vec::new(),
                missing: false,
            };
            substitute.statement(old);
            reprint = substitute.missing;
            for edit in &substitute.edits {
                match edit {
                    Edit::ReplaceExpr { old, .. } => covered.push(key(old.span())),
                    Edit::ReplaceJsxOpening { old, .. } => covered.push(key(old.span)),
                    _ => {}
                }
            }
            check_flow_replacements(flow_unrestorable, &substitute.edits)?;
            item_edits.extend(substitute.edits);
        }
        // Rewrites the transform did not log, outside every node a logged rewrite replaces:
        // the statement is planned from the top, as today's general planner did.
        let uncovered = |keys: &[Key]| {
            let start = keys.partition_point(|touched| touched.0 < span.start);
            keys[start..]
                .iter()
                .take_while(|touched| touched.0 <= span.end)
                .filter(|touched| touched.1 <= span.end)
                .any(|touched| {
                    !covered
                        .iter()
                        .any(|cover| cover.0 <= touched.0 && touched.1 <= cover.1)
                })
        };
        if uncovered(&unlogged) {
            let mut general_edits: Vec<Edit<'p, 'a>> = Vec::new();
            match general_root(allocator, old, statement, &removed_set, &mut general_edits) {
                Some(()) => {
                    check_flow_replacements(flow_unrestorable, &general_edits)?;
                    if !pending.is_empty() {
                        edits.push(Edit::InsertItems {
                            at: flow_insert_at(flow_ranges, origin, span.start),
                            items: std::mem::take(&mut pending),
                        });
                    }
                    origin = None;
                    unguided = true;
                    edits.extend(general_edits);
                }
                None => {
                    check_flow_reprint(flow_unrestorable, span)?;
                    unguided = true;
                    edits.push(Edit::RemoveItem { span });
                    pending.push(clone_keep(statement, allocator));
                    origin = Some(span.end);
                }
            }
            previous_end = span.end;
            continue;
        }
        // A node changed in ways the log does not describe (touched, outside every node a
        // logged rewrite replaces): the log explains the statement only if the authored
        // statement with the logged nodes swapped in equals the compiled one, as today's
        // guided emission checked. Otherwise the statement is printed whole in its place
        // (removed, and inserted before the next statement that stays).
        // Statements the core removed from a list nested in this one, outside every node a
        // logged rewrite replaces: removed from the text when the rest is explained.
        let nested_removed: Vec<Span> = {
            let start = removed.partition_point(|removed| removed.0 < span.start);
            removed[start..]
                .iter()
                .take_while(|removed| removed.0 <= span.end)
                .filter(|removed| removed.1 <= span.end && **removed != key(statement_span))
                .filter(|removed| {
                    !covered
                        .iter()
                        .any(|cover| cover.0 <= removed.0 && removed.1 <= cover.1)
                })
                .map(|removed| Span::new(removed.0, removed.1))
                .collect()
        };
        if !reprint && (uncovered(&touched) || !nested_removed.is_empty()) {
            let copy = substituted(
                allocator,
                old,
                &replaced,
                &by_tag,
                &by_span,
                &opening_by_span,
                &removed_set,
            );
            reprint = !copy.content_eq(statement);
            if !reprint {
                item_edits.extend(
                    nested_removed
                        .iter()
                        .map(|span| Edit::RemoveItem { span: *span }),
                );
            }
            if reprint && std::env::var_os("STYLEX_DEBUG_EDITS").is_some() {
                eprintln!("unexplained: copy {copy:#?}\ncompiled {statement:#?}");
            }
        }
        if reprint && std::env::var_os("STYLEX_DEBUG_EDITS").is_some() {
            eprintln!("reprint statement at {:?}", span);
        }
        if reprint {
            check_flow_reprint(flow_unrestorable, span)?;
            unguided = true;
            edits.push(Edit::RemoveItem { span });
            pending.push(clone_keep(statement, allocator));
            origin = Some(span.end);
            previous_end = span.end;
            continue;
        }
        if !pending.is_empty() {
            edits.push(Edit::InsertItems {
                at: flow_insert_at(flow_ranges, origin, span.start),
                items: std::mem::take(&mut pending),
            });
        }
        origin = None;
        previous_end = span.end;
        edits.extend(item_edits);
    }
    if !pending.is_empty() {
        let gap = removed_top.partition_point(|removed| removed.start < previous_end);
        if let Some(removed) = removed_top[gap..].last() {
            origin = Some(origin.map_or(removed.end, |end| end.max(removed.end)));
        }
        edits.push(Edit::InsertItems {
            at: flow_insert_at(flow_ranges, origin, source.len() as u32),
            items: pending,
        });
    }

    Ok(Planned { edits, unguided })
}
