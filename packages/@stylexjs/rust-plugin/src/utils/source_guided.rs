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

fn rewrite_parts(rewrite: &Rewrite) -> super::shadow::Planned<'_> {
    match rewrite {
        Rewrite::Expr { old, new } => super::shadow::Planned::Expr(old.span(), new),
        Rewrite::Opening { old, new } => super::shadow::Planned::Opening(old.span, new),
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
                Ok(planned) => {
                    super::shadow::rewrite(self.file, rewrite_parts(rewrite));
                    edits.extend(planned)
                }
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

/// Finds statements whose edited text starts with a token that would continue
/// the nearest statement before them that survives.
struct AsiGuard<'p, 'a> {
    planner: &'p TypedPlanner<'a>,
    /// New text of each edit, by start offset, for edits that start risky.
    texts: &'p HashMap<usize, &'p str>,
    /// Every non-empty edit, sorted by start.
    edits: &'p [&'p TextEdit],
    terminators: Vec<usize>,
    /// A predecessor was rewritten whole: leave the boundary to the check.
    unchecked: bool,
}

impl AsiGuard<'_, '_> {
    /// The edit that covers all of `range`, if any.
    fn covering(&self, range: &Range<usize>) -> Option<&TextEdit> {
        let index = self.edits.partition_point(|edit| edit.start <= range.start);
        self.edits[..index]
            .iter()
            .rev()
            .find(|edit| edit.start <= range.start && range.end <= edit.end)
            .copied()
    }

    fn check(&mut self, list: &[Root<'_>]) {
        for next in 1..list.len() {
            let Ok(start) = source_range(self.planner.file, list[next].span()) else {
                continue;
            };
            let Some(text) = self.texts.get(&start.start) else {
                continue;
            };
            let mut previous = next;
            while previous > 0 {
                previous -= 1;
                let limit = source_range(self.planner.file, list[previous + 1].span())
                    .map_or(start.start, |range| range.start);
                let Ok(range) = self.planner.statement_range(list[previous], limit) else {
                    self.unchecked = true;
                    break;
                };
                match self.covering(&range) {
                    // Removed (comments may stay): look further back.
                    Some(edit) if is_trivia(&edit.new_text) => continue,
                    Some(_) => {
                        self.unchecked = true;
                        break;
                    }
                    None => {
                        let source = &self.planner.file.src[range.clone()];
                        if !source.trim_end().ends_with(';')
                            && list[previous].expression_ending()
                            && starts_risky(text)
                        {
                            self.terminators.push(range.end);
                        }
                        break;
                    }
                }
            }
        }
    }
}

impl Visit for AsiGuard<'_, '_> {
    fn visit_module_items(&mut self, items: &[ModuleItem]) {
        self.check(&items.iter().map(Root::Module).collect::<Vec<_>>());
        items.visit_children_with(self);
    }

    fn visit_stmts(&mut self, statements: &[Stmt]) {
        self.check(&statements.iter().map(Root::Statement).collect::<Vec<_>>());
        statements.visit_children_with(self);
    }
}

/// Whether `text` holds only whitespace and comments.
fn is_trivia(text: &str) -> bool {
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        if let Some(line) = rest.strip_prefix("//") {
            rest = line.find('\n').map_or("", |end| &line[end..]).trim_start();
        } else if let Some(block) = rest.strip_prefix("/*") {
            match block.find("*/") {
                Some(end) => rest = block[end + 2..].trim_start(),
                None => return false,
            }
        } else {
            return false;
        }
    }
    true
}

/// Whether a statement's last token can be continued by `(`, `[`, a template,
/// a regex or a sign on the next line: it ends in an expression, directly or
/// through an unbraced body (`if (a) b()`, `for (;;) c()`, `x: d()`).
pub(super) fn ends_with_expression(root: Root<'_>) -> bool {
    fn statement(stmt: &Stmt) -> bool {
        match stmt {
            Stmt::Expr(_) | Stmt::Throw(_) | Stmt::Decl(Decl::Var(_)) => true,
            Stmt::Decl(Decl::Using(_)) => true,
            Stmt::Return(returned) => returned.arg.is_some(),
            Stmt::If(branch) => statement(branch.alt.as_deref().unwrap_or(&branch.cons)),
            Stmt::For(looped) => statement(&looped.body),
            Stmt::ForIn(looped) => statement(&looped.body),
            Stmt::ForOf(looped) => statement(&looped.body),
            Stmt::While(looped) => statement(&looped.body),
            Stmt::With(with) => statement(&with.body),
            Stmt::Labeled(labeled) => statement(&labeled.body),
            _ => false,
        }
    }
    match root {
        Root::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultExpr(_))) => true,
        Root::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(export))) => {
            matches!(export.decl, Decl::Var(_) | Decl::Using(_))
        }
        Root::Module(ModuleItem::ModuleDecl(_)) => false,
        Root::Module(ModuleItem::Stmt(stmt)) | Root::Statement(stmt) => statement(stmt),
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
    pub(super) fn terminate_before_risky_starts(&mut self, original: &Module, edits: &mut Vec<TextEdit>) {
        let texts: HashMap<usize, &str> = edits
            .iter()
            .filter(|edit| edit.end > edit.start && starts_risky(&edit.new_text))
            .map(|edit| (edit.start, edit.new_text.as_str()))
            .collect();
        if texts.is_empty() {
            return;
        }
        let mut sorted: Vec<&TextEdit> = edits.iter().filter(|edit| edit.end > edit.start).collect();
        sorted.sort_by_key(|edit| (edit.start, std::cmp::Reverse(edit.end)));
        let mut guard = AsiGuard {
            planner: self,
            texts: &texts,
            edits: &sorted,
            terminators: Vec::new(),
            unchecked: false,
        };
        original.visit_with(&mut guard);
        let (mut terminators, unchecked) = (guard.terminators, guard.unchecked);
        if unchecked {
            self.unguided = true;
        }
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
