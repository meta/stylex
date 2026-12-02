//! Guided emission: splice only the nodes the transform says it rewrote.
//!
//! The transform keeps an [`EmitLog`] of the authored expressions it replaced
//! or changed in place and of the JSX opening elements whose attributes it
//! rewrote. When the typed planner meets a changed statement or module item
//! that holds logged nodes, it finds their compiled counterparts (by slot
//! address for replacements, by span for in-place changes) and puts them into
//! a copy of the authored item. If the copy then equals the compiled item, the
//! log explains every change in it: the item's edits are just those nodes,
//! each planned from the authored node and its replacement, and nothing else
//! in the item is printed. Otherwise the planner handles the item as before.
//! The equality check is what makes this safe; the log only has to be right
//! where it says something.
use super::*;
use stylex_transform::EmitLog;
use swc_core::ecma::visit::{VisitMut, VisitMutWith};

type Key = (u32, u32);

fn key(span: Span) -> Key {
    (span.lo.0, span.hi.0)
}

/// The log, indexed by original span.
pub(super) struct Guide<'a> {
    /// Slot address of each replacement in the compiled module, and the span
    /// of the authored node it replaced. A stale or reused address can match
    /// an unrelated node; the item equality check then rejects the guess.
    replaced: HashMap<usize, Key>,
    _log: std::marker::PhantomData<&'a EmitLog>,
    modified_exprs: HashSet<Key>,
    modified_openings: HashSet<Key>,
    /// Every logged span, sorted.
    keys: Vec<Key>,
}

impl<'a> Guide<'a> {
    pub(super) fn new(log: &'a EmitLog) -> Option<Self> {
        if log.is_empty() {
            return None;
        }
        let mut replaced = HashMap::with_capacity(log.replaced_exprs.len());
        let mut replaced_spans = HashSet::with_capacity(log.replaced_exprs.len());
        for (span, slot) in &log.replaced_exprs {
            // Two replacements at one span or slot: the log cannot say which is final.
            if !replaced_spans.insert(key(*span)) || replaced.insert(*slot, key(*span)).is_some() {
                return None;
            }
        }
        let modified_exprs: HashSet<Key> =
            log.modified_exprs.iter().map(|span| key(*span)).collect();
        let modified_openings: HashSet<Key> = log
            .modified_jsx_openings
            .iter()
            .map(|span| key(*span))
            .collect();
        let mut keys: Vec<Key> = replaced_spans
            .iter()
            .chain(&modified_exprs)
            .chain(&modified_openings)
            .copied()
            .collect();
        keys.sort_unstable();
        Some(Self {
            replaced,
            _log: std::marker::PhantomData,
            modified_exprs,
            modified_openings,
            keys,
        })
    }

    /// Whether a logged node lies inside `span`.
    fn touches(&self, span: Span) -> bool {
        let (lo, hi) = key(span);
        let start = self.keys.partition_point(|key| key.0 < lo);
        self.keys[start..]
            .iter()
            .take_while(|key| key.0 <= hi)
            .any(|key| key.1 <= hi)
    }
}

enum Rewrite {
    Expr { old: Expr, new: Expr },
    Opening { old: JSXOpeningElement, new: JSXOpeningElement },
}

/// Puts the compiled nodes found for logged spans into a copy of an authored
/// item, outermost first, and records each authored node it replaced.
struct Substitute {
    late_exprs: HashMap<Key, Expr>,
    late_openings: HashMap<Key, JSXOpeningElement>,
    rewrites: Vec<Rewrite>,
}

impl VisitMut for Substitute {
    fn visit_mut_expr(&mut self, expr: &mut Expr) {
        let span = expr.span();
        if !span.is_dummy() {
            if let Some(new) = self.late_exprs.get(&key(span)) {
                let old = std::mem::replace(expr, new.clone());
                self.rewrites.push(Rewrite::Expr {
                    old,
                    new: new.clone(),
                });
                return;
            }
        }
        expr.visit_mut_children_with(self);
    }

    fn visit_mut_jsx_opening_element(&mut self, opening: &mut JSXOpeningElement) {
        if !opening.span.is_dummy() {
            if let Some(new) = self.late_openings.get(&key(opening.span)) {
                let old = std::mem::replace(opening, new.clone());
                self.rewrites.push(Rewrite::Opening {
                    old,
                    new: new.clone(),
                });
                return;
            }
        }
        opening.visit_mut_children_with(self);
    }
}

/// Collects the compiled nodes at the spans the log says changed in place.
struct Collect<'g, 'a> {
    guide: &'g Guide<'a>,
    /// The compiled node for each authored span replaced or changed.
    exprs: HashMap<Key, Expr>,
    openings: HashMap<Key, JSXOpeningElement>,
    ambiguous: bool,
}

impl Visit for Collect<'_, '_> {
    fn visit_expr(&mut self, expr: &Expr) {
        if let Some(original) = self.guide.replaced.get(&(std::ptr::from_ref(expr) as usize)) {
            if self.exprs.insert(*original, expr.clone()).is_some() {
                self.ambiguous = true;
            }
            return;
        }
        let span = expr.span();
        if !span.is_dummy() && self.guide.modified_exprs.contains(&key(span)) {
            if self.exprs.insert(key(span), expr.clone()).is_some() {
                self.ambiguous = true;
            }
            return;
        }
        expr.visit_children_with(self);
    }

    fn visit_jsx_opening_element(&mut self, opening: &JSXOpeningElement) {
        if !opening.span.is_dummy()
            && self.guide.modified_openings.contains(&key(opening.span))
            && self
                .openings
                .insert(key(opening.span), opening.clone())
                .is_some()
        {
            self.ambiguous = true;
        }
        opening.visit_children_with(self);
    }
}

impl TypedPlanner<'_> {
    /// The edits of a changed item when the log explains every change in it.
    pub(super) fn guided_root(&mut self, before: Root<'_>, after: Root<'_>) -> Option<Vec<TextEdit>> {
        let guide = self.guide.as_ref()?;
        if before.span().is_dummy() || !guide.touches(before.span()) {
            return None;
        }
        let mut substitute = Substitute {
            late_exprs: HashMap::new(),
            late_openings: HashMap::new(),
            rewrites: Vec::new(),
        };
        let mut collect = Collect {
            guide,
            exprs: HashMap::new(),
            openings: HashMap::new(),
            ambiguous: false,
        };
        after.visit(&mut collect);
        if collect.ambiguous {
            return None;
        }
        substitute.late_exprs = collect.exprs;
        substitute.late_openings = collect.openings;
        let explained = match (before, after) {
            (Root::Module(old), Root::Module(new)) => {
                let mut copy = old.clone();
                copy.visit_mut_with(&mut substitute);
                copy == *new && copy.eq_ignore_span(new)
            }
            (Root::Statement(old), Root::Statement(new)) => {
                let mut copy = old.clone();
                copy.visit_mut_with(&mut substitute);
                copy == *new && copy.eq_ignore_span(new)
            }
            _ => false,
        };
        if !explained || substitute.rewrites.is_empty() {
            return None;
        }
        // Planning reserves source roots; a failed attempt must leave none.
        let reserved = self.used_source_roots.clone();
        let unguided = self.unguided;
        let mut edits = Vec::new();
        for rewrite in &substitute.rewrites {
            let planned = match rewrite {
                Rewrite::Expr { old, new } => self.expr(old, new),
                Rewrite::Opening { old, new } => {
                    if old.name != new.name
                        || old.self_closing != new.self_closing
                        || old.type_args != new.type_args
                    {
                        self.used_source_roots = reserved;
                        self.unguided = unguided;
                        return None;
                    }
                    self.jsx_attributes(old, new)
                }
            };
            match planned {
                Ok(planned) => edits.extend(planned),
                Err(_) => {
                    self.used_source_roots = reserved;
                    self.unguided = unguided;
                    return None;
                }
            }
        }
        Some(edits)
    }
}

/// Finds statements followed, in the same list, by a statement whose edited
/// text starts with a token that would continue them.
struct AsiGuard<'p, 'a> {
    planner: &'p TypedPlanner<'a>,
    /// New text of each edit, by start offset, for edits that start risky.
    texts: &'p HashMap<usize, &'p str>,
    terminators: Vec<usize>,
}

impl AsiGuard<'_, '_> {
    fn check(&mut self, previous: Root<'_>, next: Span) {
        let Ok(next) = source_range(self.planner.file, next) else {
            return;
        };
        let Some(text) = self.texts.get(&next.start) else {
            return;
        };
        let Ok(range) = self.planner.statement_range(previous, next.start) else {
            return;
        };
        if self.planner.needs_asi_terminator(previous, &range, text) {
            self.terminators.push(range.end);
        }
    }
}

impl Visit for AsiGuard<'_, '_> {
    fn visit_module_items(&mut self, items: &[ModuleItem]) {
        for pair in items.windows(2) {
            self.check(Root::Module(&pair[0]), pair[1].span());
        }
        items.visit_children_with(self);
    }

    fn visit_stmts(&mut self, statements: &[Stmt]) {
        for pair in statements.windows(2) {
            self.check(Root::Statement(&pair[0]), pair[1].span());
        }
        statements.visit_children_with(self);
    }
}

fn starts_risky(text: &str) -> bool {
    let text = text.trim_start();
    matches!(text.chars().next(), Some('(' | '[' | '`' | '/'))
        || text.starts_with('+') && !text.starts_with("++")
        || text.starts_with('-') && !text.starts_with("--")
}

impl TypedPlanner<'_> {
    /// An edit that makes a statement start with `(`, `[`, a template, a
    /// regex or a sign would continue the statement before it when that one
    /// has no semicolon: add one, as `list` does for items it moves.
    pub(super) fn terminate_before_risky_starts(&self, original: &Module, edits: &mut Vec<TextEdit>) {
        let texts: HashMap<usize, &str> = edits
            .iter()
            .filter(|edit| edit.end > edit.start && starts_risky(&edit.new_text))
            .map(|edit| (edit.start, edit.new_text.as_str()))
            .collect();
        if texts.is_empty() {
            return;
        }
        let mut guard = AsiGuard {
            planner: self,
            texts: &texts,
            terminators: Vec::new(),
        };
        original.visit_with(&mut guard);
        let mut terminators = guard.terminators;
        let existing: HashSet<usize> = edits
            .iter()
            .filter(|edit| edit.start == edit.end && edit.new_text == ";")
            .map(|edit| edit.start)
            .collect();
        terminators.sort_unstable();
        terminators.dedup();
        for position in terminators {
            if !existing.contains(&position) {
                edits.push(TextEdit {
                    start: position,
                    end: position,
                    new_text: ";".into(),
                });
            }
        }
    }
}
