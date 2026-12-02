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

use stylex_frontend_oxc::emit::Edit;
use stylex_oxc_ast::{
    allocator::Allocator,
    ast::{Expression, JSXOpeningElement, Program, Statement},
    clone_keep,
    span::{ContentEq, GetSpan, Span},
    visit::{walk, Visit},
};
use stylex_transform::EmitLog;

type Key = (u32, u32);

fn key(span: Span) -> Key {
    (span.start, span.end)
}

fn is_dummy(span: Span) -> bool {
    span.start == 0 && span.end == 0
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
                        },
                        Some(None) => {
                            self.substitute.missing = true;
                            return;
                        },
                        None => {},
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
pub(super) fn build<'p, 'a>(
    allocator: &'a Allocator,
    source: &str,
    original: &'p Program<'a>,
    program: &Program<'a>,
    top_level_spans: &[Span],
    log: &EmitLog,
    alias_rewrites: &[(Span, String)],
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
        return Err(anyhow!("a logged node appears twice in the compiled program"));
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

    for span in top_level_spans {
        if !surviving.contains(&key(*span)) {
            edits.push(Edit::RemoveItem { span: *span });
        }
    }

    let mut pending: Vec<Statement<'a>> = Vec::new();
    for statement in &program.body {
        let span = statement.span();
        if !surviving.contains(&key(span)) {
            // Inserted (a generated statement).
            pending.push(clone_keep(statement, allocator));
            continue;
        }
        let Some(&old) = authored.get(&key(span)) else {
            return Err(anyhow!("a surviving statement has no authored counterpart"));
        };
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
                    _ => {},
                }
            }
            item_edits.extend(substitute.edits);
        }
        // A node changed in ways the log does not describe, outside every node a logged
        // rewrite replaces: the statement is printed whole in its place (removed, and inserted
        // before the next statement that stays), as today's general planner reprinted it.
        if !reprint {
            let start = touched.partition_point(|touched| touched.0 < span.start);
            reprint = touched[start..]
                .iter()
                .take_while(|touched| touched.0 <= span.end)
                .filter(|touched| touched.1 <= span.end)
                .any(|touched| {
                    !covered
                        .iter()
                        .any(|cover| cover.0 <= touched.0 && touched.1 <= cover.1)
                });
        }
        // A touched statement may have come out as authored (an in-place rewrite that left
        // the nodes as they were): then nothing changed, as today's emitter found by comparing.
        if reprint && old.content_eq(statement) {
            reprint = false;
            item_edits.clear();
        }
        if reprint {
            unguided = true;
            edits.push(Edit::RemoveItem { span });
            pending.push(clone_keep(statement, allocator));
            continue;
        }
        if !pending.is_empty() {
            edits.push(Edit::InsertItems {
                at: span.start,
                items: std::mem::take(&mut pending),
            });
        }
        edits.extend(item_edits);
    }
    if !pending.is_empty() {
        edits.push(Edit::InsertItems {
            at: source.len() as u32,
            items: pending,
        });
    }

    Ok(Planned { edits, unguided })
}
