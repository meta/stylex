//! Typed lexical planning and emission of source-owned regions.
use super::*;
use swc_core::common::{comments::SingleThreadedComments, EqIgnoreSpan, SourceFile, Span, Spanned};
use swc_core::ecma::ast::{
    Class, ClassMember, ClassMethod, Constructor, Decl, Expr, ExprStmt, Lit, Module, ModuleDecl,
    ModuleItem, PrivateMethod, Prop, PropOrSpread, Stmt, TsType,
};
use swc_core::ecma::parser::Syntax;
use swc_core::ecma::visit::{Visit, VisitWith};

#[derive(Clone, Copy)]
enum Root<'a> {
    Module(&'a ModuleItem),
    Statement(&'a Stmt),
}
impl<'a> Root<'a> {
    fn span(self) -> Span {
        match self {
            Self::Module(item) => item.span(),
            Self::Statement(item) => item.span(),
        }
    }
    fn stmt(self) -> Option<&'a Stmt> {
        match self {
            Self::Module(ModuleItem::Stmt(stmt)) | Self::Statement(stmt) => Some(stmt),
            _ => None,
        }
    }
    fn visit(self, visitor: &mut impl Visit) {
        match self {
            Self::Module(item) => item.visit_with(visitor),
            Self::Statement(item) => item.visit_with(visitor),
        }
    }
    fn terminated(self) -> bool {
        match self {
            Self::Module(ModuleItem::ModuleDecl(declaration)) => {
                matches!(
                    declaration,
                    ModuleDecl::Import(_)
                        | ModuleDecl::ExportDefaultExpr(_)
                        | ModuleDecl::ExportNamed(_)
                        | ModuleDecl::ExportAll(_)
                ) || matches!(declaration, ModuleDecl::ExportDecl(export) if matches!(export.decl, Decl::Var(_)))
            }
            _ => matches!(
                self.stmt(),
                Some(
                    Stmt::Decl(Decl::Var(_))
                        | Stmt::Expr(_)
                        | Stmt::Return(_)
                        | Stmt::Throw(_)
                        | Stmt::Break(_)
                        | Stmt::Continue(_)
                        | Stmt::Debugger(_)
                )
            ),
        }
    }
    fn expression_ending(self) -> bool {
        match self {
            Self::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultExpr(_))) => true,
            Self::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(export))) => {
                matches!(export.decl, Decl::Var(_))
            }
            _ => match self.stmt() {
                Some(Stmt::Decl(Decl::Var(_)) | Stmt::Expr(_) | Stmt::Throw(_)) => true,
                Some(Stmt::Return(returned)) => returned.arg.is_some(),
                _ => false,
            },
        }
    }
    fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::Module(a), Self::Module(b)) => a == b && a.eq_ignore_span(b),
            (Self::Statement(a), Self::Statement(b)) => a == b && a.eq_ignore_span(b),
            _ => false,
        }
    }
    fn kind(self) -> &'static str {
        match self {
            Self::Module(ModuleItem::ModuleDecl(ModuleDecl::Import(_))) => "import",
            Self::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(_))) => "exportDecl",
            Self::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultExpr(_))) => "exportExpr",
            Self::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultDecl(_))) => {
                "exportDefault"
            }
            Self::Module(ModuleItem::ModuleDecl(_)) => "moduleDecl",
            Self::Module(ModuleItem::Stmt(stmt)) | Self::Statement(stmt) => match stmt {
                Stmt::Expr(_) => "expression",
                Stmt::Return(_) => "return",
                Stmt::Throw(_) => "throw",
                Stmt::Block(_) => "block",
                Stmt::Decl(Decl::Var(_)) => "var",
                Stmt::Decl(Decl::Fn(_)) => "function",
                Stmt::Decl(Decl::Class(_)) => "class",
                _ => "statement",
            },
        }
    }
    fn directive(self) -> Option<&'a Str> {
        match self.stmt()? {
            Stmt::Expr(ExprStmt { expr, .. }) => match &**expr {
                Expr::Lit(Lit::Str(value)) => Some(value),
                _ => None,
            },
            _ => None,
        }
    }
}

#[derive(Clone)]
enum TypedAnchor {
    Ident(Ident),
    Name(IdentName),
    String(Str),
    Number(Number),
    BigInt(BigInt),
    Bool(Bool),
    Null(Null),
    Private(PrivateName),
}
impl TypedAnchor {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Ident(a), Self::Ident(b)) => a == b && a.eq_ignore_span(b),
            (Self::Name(a), Self::Name(b)) => a == b && a.eq_ignore_span(b),
            (Self::String(a), Self::String(b)) => a == b && a.eq_ignore_span(b),
            (Self::Number(a), Self::Number(b)) => a == b && a.eq_ignore_span(b),
            (Self::BigInt(a), Self::BigInt(b)) => a == b && a.eq_ignore_span(b),
            (Self::Bool(a), Self::Bool(b)) => a == b && a.eq_ignore_span(b),
            (Self::Null(a), Self::Null(b)) => a == b && a.eq_ignore_span(b),
            (Self::Private(a), Self::Private(b)) => a == b && a.eq_ignore_span(b),
            _ => false,
        }
    }
}
struct TypedAnchors<'a> {
    file: &'a SourceFile,
    nodes: HashMap<(u32, u32, &'static str), Vec<TypedAnchor>>,
}
impl<'a> TypedAnchors<'a> {
    fn new(file: &'a SourceFile) -> Self {
        Self {
            file,
            nodes: HashMap::new(),
        }
    }
    fn add(&mut self, span: Span, kind: &'static str, node: TypedAnchor) {
        if source_range(self.file, span).is_ok() {
            self.nodes
                .entry((span.lo.0, span.hi.0, kind))
                .or_default()
                .push(node);
        }
    }
}
impl Visit for TypedAnchors<'_> {
    fn visit_ident(&mut self, node: &Ident) {
        self.add(node.span, "identifier", TypedAnchor::Ident(node.clone()));
    }
    fn visit_ident_name(&mut self, node: &IdentName) {
        self.add(node.span, "name", TypedAnchor::Name(node.clone()));
    }
    fn visit_str(&mut self, node: &Str) {
        self.add(node.span, "string", TypedAnchor::String(node.clone()));
    }
    fn visit_number(&mut self, node: &Number) {
        self.add(node.span, "number", TypedAnchor::Number(node.clone()));
    }
    fn visit_big_int(&mut self, node: &BigInt) {
        self.add(node.span, "bigint", TypedAnchor::BigInt(node.clone()));
    }
    fn visit_bool(&mut self, node: &Bool) {
        self.add(node.span, "bool", TypedAnchor::Bool(*node));
    }
    fn visit_null(&mut self, node: &Null) {
        self.add(node.span, "null", TypedAnchor::Null(*node));
    }
    fn visit_private_name(&mut self, node: &PrivateName) {
        self.add(node.span, "private", TypedAnchor::Private(node.clone()));
    }
}

/// Looks for a leaf of the modified item that is an anchor of the original item, as
/// [`TypedAnchors`] would record it, without copying the modified item's leaves.
struct TypedAnchorMatch<'a> {
    file: &'a SourceFile,
    before: &'a HashMap<(u32, u32, &'static str), Vec<TypedAnchor>>,
    found: bool,
}
impl TypedAnchorMatch<'_> {
    fn check(&mut self, span: Span, kind: &'static str, node: impl FnOnce() -> TypedAnchor) {
        if self.found || source_range(self.file, span).is_err() {
            return;
        }
        if let Some(old) = self.before.get(&(span.lo.0, span.hi.0, kind)) {
            let node = node();
            self.found = old.iter().any(|old| old.same(&node));
        }
    }
}
impl Visit for TypedAnchorMatch<'_> {
    fn visit_ident(&mut self, node: &Ident) {
        self.check(node.span, "identifier", || TypedAnchor::Ident(node.clone()));
    }
    fn visit_ident_name(&mut self, node: &IdentName) {
        self.check(node.span, "name", || TypedAnchor::Name(node.clone()));
    }
    fn visit_str(&mut self, node: &Str) {
        self.check(node.span, "string", || TypedAnchor::String(node.clone()));
    }
    fn visit_number(&mut self, node: &Number) {
        self.check(node.span, "number", || TypedAnchor::Number(node.clone()));
    }
    fn visit_big_int(&mut self, node: &BigInt) {
        self.check(node.span, "bigint", || TypedAnchor::BigInt(node.clone()));
    }
    fn visit_bool(&mut self, node: &Bool) {
        self.check(node.span, "bool", || TypedAnchor::Bool(*node));
    }
    fn visit_null(&mut self, node: &Null) {
        self.check(node.span, "null", || TypedAnchor::Null(*node));
    }
    fn visit_private_name(&mut self, node: &PrivateName) {
        self.check(node.span, "private", || TypedAnchor::Private(node.clone()));
    }
}

/// Pairs retained keyword wrappers whose operand is generated or the same authored node.
fn keyword_operands<'a, 'b>(
    before: &'a Expr,
    after: &'b Expr,
) -> Option<(Span, &'static str, &'a Expr, &'b Expr)> {
    let pair = match (before, after) {
        (Expr::Paren(old), Expr::Paren(new)) if !old.span.is_dummy() && old.span == new.span => {
            return keyword_operands(&old.expr, &new.expr)
        }
        (Expr::Yield(old), Expr::Yield(new))
            if !old.span.is_dummy() && old.span == new.span && old.delegate == new.delegate =>
        {
            (old.span, "yield", old.arg.as_deref()?, new.arg.as_deref()?)
        }
        (Expr::Await(old), Expr::Await(new)) if !old.span.is_dummy() && old.span == new.span => {
            (old.span, "await", &*old.arg, &*new.arg)
        }
        _ => return None,
    };
    (pair.3.span().is_dummy()
        || pair.2.span() == pair.3.span()
            && std::mem::discriminant(pair.2) == std::mem::discriminant(pair.3))
    .then_some(pair)
}

fn arrow_header(arrow: &ArrowExpr) -> ArrowExpr {
    // Lists every header field, so a new upstream field fails to compile here.
    ArrowExpr {
        span: arrow.span,
        ctxt: arrow.ctxt,
        params: arrow.params.clone(),
        body: Box::new(ArrowFunctionBody::FunctionBody(FunctionBody {
            span: DUMMY_SP,
            stmts: Vec::new(),
        })),
        is_async: arrow.is_async,
        is_generator: arrow.is_generator,
        type_params: arrow.type_params.clone(),
        return_type: arrow.return_type.clone(),
    }
}

/// Whether two classes differ only in their members. Compares the header fields in place, so the
/// members are not copied.
fn same_class_header(before: &Class, after: &Class) -> bool {
    // Lists every header field, so a new upstream field fails to compile here.
    let Class {
        span,
        ctxt,
        decorators,
        body,
        super_class,
        is_abstract,
        type_params,
        super_type_params,
        implements,
    } = before;
    *span == after.span
        && *ctxt == after.ctxt
        && body.len() == after.body.len()
        && *is_abstract == after.is_abstract
        && *decorators == after.decorators
        && decorators.eq_ignore_span(&after.decorators)
        && *super_class == after.super_class
        && super_class.eq_ignore_span(&after.super_class)
        && *type_params == after.type_params
        && type_params.eq_ignore_span(&after.type_params)
        && *super_type_params == after.super_type_params
        && super_type_params.eq_ignore_span(&after.super_type_params)
        && *implements == after.implements
        && implements.eq_ignore_span(&after.implements)
}

/// Whether two methods differ only in their function bodies.
fn same_method_header(before: &ClassMethod, after: &ClassMethod) -> bool {
    let ClassMethod {
        span,
        key,
        function,
        kind,
        is_static,
        accessibility,
        is_abstract,
        is_optional,
        is_override,
    } = before;
    *span == after.span
        && *key == after.key
        && key.eq_ignore_span(&after.key)
        && *kind == after.kind
        && *is_static == after.is_static
        && *accessibility == after.accessibility
        && *is_abstract == after.is_abstract
        && *is_optional == after.is_optional
        && *is_override == after.is_override
        && same_function_header(function, &after.function)
}

/// [`same_method_header`] for a `#private` method.
fn same_private_method_header(before: &PrivateMethod, after: &PrivateMethod) -> bool {
    let PrivateMethod {
        span,
        key,
        function,
        kind,
        is_static,
        accessibility,
        is_abstract,
        is_optional,
        is_override,
    } = before;
    *span == after.span
        && *key == after.key
        && *kind == after.kind
        && *is_static == after.is_static
        && *accessibility == after.accessibility
        && *is_abstract == after.is_abstract
        && *is_optional == after.is_optional
        && *is_override == after.is_override
        && same_function_header(function, &after.function)
}

/// Whether two constructors differ only in their body statements.
fn same_constructor_header(before: &Constructor, after: &Constructor) -> bool {
    let Constructor {
        span,
        ctxt,
        key,
        params,
        body,
        accessibility,
        is_optional,
    } = before;
    *span == after.span
        && *ctxt == after.ctxt
        && *key == after.key
        && *params == after.params
        && params.eq_ignore_span(&after.params)
        && *accessibility == after.accessibility
        && *is_optional == after.is_optional
        && matches!((body, &after.body), (Some(old), Some(new)) if old.span == new.span)
}

/// Whether two class fields differ only in their initializers.
fn same_field_header<T: Clone + PartialEq + EqIgnoreSpan>(
    before: &T,
    after: &T,
    without_value: impl Fn(&mut T),
) -> bool {
    let (mut before, mut after) = (before.clone(), after.clone());
    without_value(&mut before);
    without_value(&mut after);
    before == after && before.eq_ignore_span(&after)
}

/// Whether two functions differ only in their bodies. Compares the header fields in place, so
/// the body (the whole function, for a component) is not copied at every nesting level.
fn same_function_header(before: &Function, after: &Function) -> bool {
    // Lists every header field, so a new upstream field fails to compile here.
    let Function {
        params,
        this_param,
        decorators,
        span,
        ctxt,
        body: _,
        is_generator,
        is_async,
        type_params,
        return_type,
    } = before;
    *span == after.span
        && *ctxt == after.ctxt
        && *is_generator == after.is_generator
        && *is_async == after.is_async
        && *params == after.params
        && params.eq_ignore_span(&after.params)
        && *this_param == after.this_param
        && this_param.eq_ignore_span(&after.this_param)
        && *decorators == after.decorators
        && decorators.eq_ignore_span(&after.decorators)
        && *type_params == after.type_params
        && type_params.eq_ignore_span(&after.type_params)
        && *return_type == after.return_type
        && return_type.eq_ignore_span(&after.return_type)
}

fn import_literal_only_changed(before: &ImportDecl, after: &ImportDecl) -> bool {
    if before.src.span.is_dummy() || before.src.span != after.src.span {
        return false;
    }
    // Compares every field after substituting only the edited literal.
    let mut header = before.clone();
    header.src = after.src.clone();
    header == *after
}

pub(super) fn emit(
    file: &SourceFile,
    original: &Module,
    transformed: &Module,
    comments: &SingleThreadedComments,
    grammar: ParseOptions,
    with_map: bool,
) -> Result<SourcePreservingOutput> {
    if original.shebang != transformed.shebang {
        bail!("source-preserving emission cannot rewrite a shebang");
    }
    let (leading, trailing) = comments.borrow_all();
    let mut ranges = leading
        .values()
        .chain(trailing.values())
        .flatten()
        .map(|comment| source_range(file, comment.span))
        .collect::<Result<Vec<_>>>()?;
    ranges.sort_by_key(|range| (range.start, range.end));
    ranges.dedup();
    let mut planner = TypedPlanner {
        file,
        source_module: original,
        source_prefix: std::cell::OnceCell::new(),
        grammar: grammar.syntax,
        comments: &ranges,
        used_source_roots: HashSet::new(),
        assignment_slot: false,
    };
    let before: Vec<_> = original.body.iter().map(Root::Module).collect();
    let after: Vec<_> = transformed.body.iter().map(Root::Module).collect();
    let edits = planner.list(&before, &after, file.src.len())?;
    finish_source_output(
        file,
        original,
        transformed,
        &ranges,
        edits,
        grammar,
        with_map,
    )
}

struct TypedPlanner<'a> {
    file: &'a SourceFile,
    source_module: &'a Module,
    source_prefix: std::cell::OnceCell<String>,
    grammar: Syntax,
    comments: &'a [Range<usize>],
    used_source_roots: HashSet<(u32, u32, &'static str)>,
    /// The next [`Self::expr`] call edits an expression in a slot that takes any assignment
    /// expression (an initializer, argument, element, property value, JSX container,
    /// conditional branch, assigned value, or a parenthesized, returned or tested expression).
    /// A replacement there needs no parentheses unless it is a sequence.
    assignment_slot: bool,
}
impl TypedPlanner<'_> {
    fn source_prefix(&self) -> &str {
        self.source_prefix
            .get_or_init(|| source_unique_prefix(self.file))
    }
    fn retain(&self, range: &Range<usize>, text: String) -> Result<String> {
        retain_comments(self.file, self.comments, range, &[], text)
    }
    fn append_arguments(
        &mut self,
        span: Span,
        old: &[ExprOrSpread],
        new: &[ExprOrSpread],
    ) -> Result<Vec<TextEdit>> {
        let range = source_range(self.file, span)?;
        if !self.file.src[range.clone()].ends_with(')') {
            bail!("call arguments have no owned closing parenthesis");
        }
        let end = range.end - 1;
        let mut trailing_comma = false;
        if let Some(last) = old.last() {
            let mut cursor = source_range(self.file, last.expr.span())?.end;
            while cursor < end {
                if let Some(comment) = self
                    .comments
                    .iter()
                    .find(|comment| comment.start == cursor && comment.end <= end)
                {
                    cursor = comment.end;
                    continue;
                }
                let character = self.file.src[cursor..end]
                    .chars()
                    .next()
                    .context("call argument trivia")?;
                if character.is_whitespace() {
                    cursor += character.len_utf8();
                    continue;
                }
                trailing_comma = character == ',';
                break;
            }
        }
        let mut values = Vec::new();
        for argument in &new[old.len()..] {
            let code = emit_node(&*argument.expr)?;
            // An argument takes any assignment expression; only a sequence needs grouping.
            let code = code.trim();
            values.push(format!(
                "{}{}",
                if argument.spread.is_some() { "..." } else { "" },
                if matches!(&*argument.expr, Expr::Seq(_)) {
                    format!("({code})")
                } else {
                    code.to_owned()
                }
            ));
        }
        Ok(vec![TextEdit {
            start: end,
            end,
            new_text: format!(
                "{} {}",
                if old.is_empty() || trailing_comma {
                    ""
                } else {
                    ","
                },
                values.join(", ")
            ),
        }])
    }
    fn template(&mut self, before: &Tpl, after: &Tpl) -> Result<Vec<TextEdit>> {
        if before.exprs.len() != after.exprs.len()
            || before.quasis.len() != after.quasis.len()
            || !before
                .quasis
                .iter()
                .zip(&after.quasis)
                .all(|(old, new)| old.tail == new.tail)
        {
            bail!("template interpolation shape requires an explicit source boundary");
        }
        let mut edits = Vec::new();
        for (old, new) in before.exprs.iter().zip(&after.exprs) {
            edits.extend(self.slot_expr(old, new)?);
        }
        for (old, new) in before.quasis.iter().zip(&after.quasis) {
            if old.raw != new.raw {
                let range = source_range(self.file, old.span)?;
                if &self.file.src[range.clone()] != old.raw.as_ref() {
                    bail!("template raw text has no owned original quasi span");
                }
                edits.push(TextEdit {
                    start: range.start,
                    end: range.end,
                    new_text: new.raw.to_string(),
                });
            } else if old.cooked != new.cooked {
                bail!("template cooked value cannot change without its raw source");
            }
        }
        Ok(edits)
    }
    fn jsx_attribute_range(
        &self,
        opening: &JSXOpeningElement,
        attribute: &JSXAttrOrSpread,
    ) -> Result<Range<usize>> {
        let range = source_range(self.file, attribute.span())?;
        if !matches!(attribute, JSXAttrOrSpread::SpreadElement(_)) {
            return Ok(range);
        }
        let bounds = source_range(self.file, opening.span)?;
        let mut start = range.start;
        loop {
            if let Some(comment) = self
                .comments
                .iter()
                .find(|comment| comment.end == start && comment.start >= bounds.start)
            {
                start = comment.start;
                continue;
            }
            if start <= bounds.start {
                bail!("JSX spread has no owned opening brace");
            }
            let c = self.file.src[bounds.start..start]
                .chars()
                .next_back()
                .context("JSX opening trivia")?;
            if c.is_whitespace() {
                start -= c.len_utf8();
                continue;
            }
            if c != '{' {
                bail!("JSX spread has no owned opening brace");
            }
            start -= 1;
            break;
        }
        let mut end = range.end;
        loop {
            if let Some(comment) = self
                .comments
                .iter()
                .find(|comment| comment.start == end && comment.end <= bounds.end)
            {
                end = comment.end;
                continue;
            }
            let c = self.file.src[end..bounds.end]
                .chars()
                .next()
                .context("JSX spread closing brace")?;
            if c.is_whitespace() {
                end += c.len_utf8();
                continue;
            }
            if c != '}' {
                bail!("JSX spread has no owned closing brace");
            }
            end += 1;
            break;
        }
        Ok(start..end)
    }
    fn insert_jsx_attributes(
        &self,
        position: usize,
        attributes: &[&JSXAttrOrSpread],
    ) -> Result<TextEdit> {
        let mut text = String::from(" ");
        for attribute in attributes {
            text.push_str(
                &emit_region_from_source_cached(
                    self.source_prefix(),
                    self.file,
                    self.source_module,
                    *attribute,
                )?
                .code,
            );
            text.push(' ');
        }
        Ok(TextEdit {
            start: position,
            end: position,
            new_text: text,
        })
    }
    fn jsx_attributes(
        &mut self,
        before: &JSXOpeningElement,
        after: &JSXOpeningElement,
    ) -> Result<Vec<TextEdit>> {
        let key = |attribute: &JSXAttrOrSpread| match attribute {
            JSXAttrOrSpread::JSXAttr(a) => (a.span, false),
            JSXAttrOrSpread::SpreadElement(a) => (a.dot3_token, true),
        };
        let old: HashMap<_, _> = before
            .attrs
            .iter()
            .enumerate()
            .map(|(index, attr)| {
                let (span, spread) = key(attr);
                ((span.lo.0, span.hi.0, spread), index)
            })
            .collect();
        if old.len() != before.attrs.len() {
            bail!("duplicate source-owned JSX attribute anchor");
        }
        let mut matched = Vec::new();
        let mut previous = None;
        for attribute in &after.attrs {
            let (span, spread) = key(attribute);
            if span.is_dummy() {
                matched.push(None);
                continue;
            }
            let index = *old
                .get(&(span.lo.0, span.hi.0, spread))
                .context("new JSX attribute has an untrusted source span")?;
            if previous.is_some_and(|old| index <= old) {
                bail!("source attributes cannot be reordered or reused twice");
            }
            previous = Some(index);
            matched.push(Some(index));
        }
        let kept: HashSet<_> = matched.iter().flatten().copied().collect();
        let mut edits = Vec::new();
        for (index, attribute) in before.attrs.iter().enumerate() {
            if !kept.contains(&index) {
                let range = self.jsx_attribute_range(before, attribute)?;
                edits.push(TextEdit {
                    start: range.start,
                    end: range.end,
                    new_text: self.retain(&range, String::new())?,
                });
            }
        }
        let bounds = source_range(self.file, before.span)?;
        let end = bounds.end - if before.self_closing { 2 } else { 1 };
        let mut pending = Vec::new();
        for (attribute, matched) in after.attrs.iter().zip(matched) {
            let Some(index) = matched else {
                pending.push(attribute);
                continue;
            };
            if !pending.is_empty() {
                edits.push(
                    self.insert_jsx_attributes(
                        self.jsx_attribute_range(before, &before.attrs[index])?
                            .start,
                        &pending,
                    )?,
                );
                pending.clear();
            }
            let original = &before.attrs[index];
            if original == attribute {
                continue;
            }
            match (original, attribute) {
                (JSXAttrOrSpread::SpreadElement(old), JSXAttrOrSpread::SpreadElement(new))
                    if old.dot3_token == new.dot3_token =>
                {
                    edits.extend(self.slot_expr(&old.expr, &new.expr)?)
                }
                (JSXAttrOrSpread::JSXAttr(old), JSXAttrOrSpread::JSXAttr(new))
                    if old.name == new.name =>
                {
                    match (&old.value, &new.value) {
                        (
                            Some(JSXAttrValue::JSXExprContainer(old)),
                            Some(JSXAttrValue::JSXExprContainer(new)),
                        ) => match (&old.expr, &new.expr) {
                            (JSXExpr::Expr(old), JSXExpr::Expr(new)) => {
                                edits.extend(self.slot_expr(old, new)?)
                            }
                            _ => bail!("JSX expression kind changed without a source boundary"),
                        },
                        _ => {
                            let range = self.jsx_attribute_range(before, original)?;
                            let region = emit_region_from_source_cached(
                                self.source_prefix(),
                                self.file,
                                original,
                                attribute,
                            )?;
                            let text = retain_comments(
                                self.file,
                                self.comments,
                                &range,
                                &region.reused,
                                region.code,
                            )?;
                            edits.push(TextEdit {
                                start: range.start,
                                end: range.end,
                                new_text: text,
                            });
                        }
                    }
                }
                _ => {
                    let range = self.jsx_attribute_range(before, original)?;
                    let region = emit_region_from_source_cached(
                        self.source_prefix(),
                        self.file,
                        original,
                        attribute,
                    )?;
                    let text = retain_comments(
                        self.file,
                        self.comments,
                        &range,
                        &region.reused,
                        region.code,
                    )?;
                    edits.push(TextEdit {
                        start: range.start,
                        end: range.end,
                        new_text: text,
                    });
                }
            }
        }
        if !pending.is_empty() {
            edits.push(self.insert_jsx_attributes(end, &pending)?);
        }
        Ok(edits)
    }
    fn jsx_children(
        &mut self,
        before: &[JSXElementChild],
        after: &[JSXElementChild],
    ) -> Result<Vec<TextEdit>> {
        if before.len() != after.len() {
            bail!("JSX child layout changes require explicit source boundaries");
        }
        let mut edits = Vec::new();
        for (old, new) in before.iter().zip(after) {
            if old == new {
                continue;
            }
            match (old, new) {
                (JSXElementChild::JSXElement(old), JSXElementChild::JSXElement(new)) => {
                    edits.extend(self.jsx_element(old, new)?)
                }
                (JSXElementChild::JSXFragment(old), JSXElementChild::JSXFragment(new))
                    if old.opening == new.opening && old.closing == new.closing =>
                {
                    edits.extend(self.jsx_children(&old.children, &new.children)?)
                }
                (
                    JSXElementChild::JSXExprContainer(old),
                    JSXElementChild::JSXExprContainer(new),
                ) if old.span == new.span => match (&old.expr, &new.expr) {
                    (JSXExpr::Expr(old), JSXExpr::Expr(new)) => {
                        edits.extend(self.slot_expr(old, new)?)
                    }
                    _ => bail!("JSX child expression kind changed"),
                },
                (JSXElementChild::JSXSpreadChild(old), JSXElementChild::JSXSpreadChild(new))
                    if old.span == new.span =>
                {
                    edits.extend(self.slot_expr(&old.expr, &new.expr)?)
                }
                _ => bail!("JSX child changed without an owned matching lexical container"),
            }
        }
        Ok(edits)
    }
    fn jsx_element(&mut self, before: &JSXElement, after: &JSXElement) -> Result<Vec<TextEdit>> {
        if before.opening.name != after.opening.name
            || before.opening.self_closing != after.opening.self_closing
            || before.opening.type_args != after.opening.type_args
            || before.closing != after.closing
        {
            bail!("JSX tag/header changed without an owned lexical edit");
        }
        let mut edits = self.jsx_attributes(&before.opening, &after.opening)?;
        edits.extend(self.jsx_children(&before.children, &after.children)?);
        Ok(edits)
    }
    fn has_comments(&self, span: Span) -> bool {
        source_range(self.file, span).is_ok_and(|range| {
            self.comments
                .iter()
                .any(|comment| range.start <= comment.start && comment.end <= range.end)
        })
    }
    /// [`Self::expr`] for an expression in an assignment-expression slot.
    fn slot_expr(&mut self, before: &Expr, after: &Expr) -> Result<Vec<TextEdit>> {
        self.assignment_slot = true;
        self.expr(before, after)
    }
    fn expr(&mut self, before: &Expr, after: &Expr) -> Result<Vec<TextEdit>> {
        let slot = std::mem::take(&mut self.assignment_slot);
        if before == after && before.eq_ignore_span(after) {
            return Ok(Vec::new());
        }
        if let Some((_, _, old, new)) = keyword_operands(before, after) {
            // Rewrites only the operand, keeping the keyword and trivia.
            return self.expr(old, new);
        }
        match (before, after) {
            (Expr::Arrow(old), Expr::Arrow(new))
                if !old.span.is_dummy()
                    && self.has_comments(old.span)
                    && arrow_header(old) == arrow_header(new) =>
            {
                match (&*old.body, &*new.body) {
                    (
                        ArrowFunctionBody::FunctionBody(old),
                        ArrowFunctionBody::FunctionBody(new),
                    ) if old.span == new.span => self.list(
                        &old.stmts.iter().map(Root::Statement).collect::<Vec<_>>(),
                        &new.stmts.iter().map(Root::Statement).collect::<Vec<_>>(),
                        source_range(self.file, old.span)?.end - 1,
                    ),
                    (ArrowFunctionBody::Expr(old), ArrowFunctionBody::Expr(new)) => {
                        self.expr(old, new)
                    }
                    _ => self.legacy_expr(before, after, slot),
                }
            }
            (Expr::Fn(old), Expr::Fn(new))
                if self.has_comments(old.function.span) && old.ident == new.ident =>
            {
                self.function_body(&old.function, &new.function)
            }
            (Expr::JSXElement(old), Expr::JSXElement(new)) => self.jsx_element(old, new),
            (Expr::JSXFragment(old), Expr::JSXFragment(new))
                if old.opening == new.opening && old.closing == new.closing =>
            {
                self.jsx_children(&old.children, &new.children)
            }
            (Expr::Tpl(old), Expr::Tpl(new)) => self.template(old, new),
            (Expr::TaggedTpl(old), Expr::TaggedTpl(new))
                if old.tag == new.tag && old.type_params == new.type_params =>
            {
                self.template(&old.tpl, &new.tpl)
            }
            (Expr::Call(old), Expr::Call(new))
                if old.callee == new.callee
                    && old.type_args == new.type_args
                    && old.ctxt == new.ctxt
                    && old.args.len() == new.args.len()
                    && old
                        .args
                        .iter()
                        .zip(&new.args)
                        .all(|(old, new)| old.spread == new.spread) =>
            {
                // Rewrites only the argument, keeping separators and comments.
                let mut edits = Vec::new();
                for (old, new) in old.args.iter().zip(&new.args) {
                    edits.extend(self.slot_expr(&old.expr, &new.expr)?);
                }
                Ok(edits)
            }
            (Expr::Call(old), Expr::Call(new))
                if old.callee == new.callee
                    && old.type_args == new.type_args
                    && old.ctxt == new.ctxt
                    && new.args.len() > old.args.len()
                    && old.args.iter().zip(&new.args).all(|(old, new)| old == new) =>
            {
                self.append_arguments(old.span, &old.args, &new.args)
            }
            (Expr::OptChain(old), Expr::OptChain(new)) if old.optional == new.optional => {
                match (&*old.base, &*new.base) {
                    (OptChainBase::Call(old), OptChainBase::Call(new))
                        if old.callee == new.callee
                            && old.type_args == new.type_args
                            && old.ctxt == new.ctxt
                            && new.args.len() > old.args.len()
                            && old.args.iter().zip(&new.args).all(|(old, new)| old == new) =>
                    {
                        self.append_arguments(old.span, &old.args, &new.args)
                    }
                    _ => self.legacy_expr(before, after, slot),
                }
            }
            (Expr::Array(before), Expr::Array(after))
                if before.elems.len() == after.elems.len() =>
            {
                let mut edits = Vec::new();
                for (old, new) in before.elems.iter().zip(&after.elems) {
                    match (old, new) {
                        (None, None) => {}
                        (Some(old), Some(new)) if old.spread == new.spread => {
                            edits.extend(self.slot_expr(&old.expr, &new.expr)?)
                        }
                        _ => {
                            return self.legacy_expr(
                                &Expr::Array(before.clone()),
                                &Expr::Array(after.clone()),
                                slot,
                            )
                        }
                    }
                }
                Ok(edits)
            }
            (Expr::Paren(before), Expr::Paren(after)) => self.slot_expr(&before.expr, &after.expr),
            // Operators keep their source text and edit each operand, so comments between
            // operands stay where they are. A replaced operand is parenthesized
            // (`legacy_expr`), so precedence cannot change.
            (Expr::Cond(old), Expr::Cond(new)) if !old.span.is_dummy() && old.span == new.span => {
                let mut edits = self.expr(&old.test, &new.test)?;
                edits.extend(self.slot_expr(&old.cons, &new.cons)?);
                edits.extend(self.slot_expr(&old.alt, &new.alt)?);
                Ok(edits)
            }
            (Expr::Bin(old), Expr::Bin(new))
                if !old.span.is_dummy() && old.span == new.span && old.op == new.op =>
            {
                let mut edits = self.expr(&old.left, &new.left)?;
                edits.extend(self.expr(&old.right, &new.right)?);
                Ok(edits)
            }
            (Expr::Assign(old), Expr::Assign(new))
                if !old.span.is_dummy()
                    && old.span == new.span
                    && old.op == new.op
                    && old.left == new.left =>
            {
                self.slot_expr(&old.right, &new.right)
            }
            (Expr::TsAs(before), Expr::TsAs(after)) if before.type_ann == after.type_ann => {
                self.expr(&before.expr, &after.expr)
            }
            (Expr::TsSatisfies(before), Expr::TsSatisfies(after))
                if before.type_ann == after.type_ann =>
            {
                self.expr(&before.expr, &after.expr)
            }
            (Expr::TsNonNull(before), Expr::TsNonNull(after)) => {
                self.expr(&before.expr, &after.expr)
            }
            (Expr::Object(before), Expr::Object(after))
                if before.props.len() == after.props.len() =>
            {
                let mut edits = Vec::new();
                for (old, new) in before.props.iter().zip(&after.props) {
                    match (old, new) {
                        (PropOrSpread::Prop(old), PropOrSpread::Prop(new)) => {
                            match (&**old, &**new) {
                                (Prop::KeyValue(old), Prop::KeyValue(new))
                                    if old.key == new.key =>
                                {
                                    edits.extend(self.slot_expr(&old.value, &new.value)?)
                                }
                                // A method edits its body, like a function declaration.
                                (Prop::Method(old), Prop::Method(new)) if old.key == new.key => {
                                    edits.extend(self.function_body(&old.function, &new.function)?)
                                }
                                _ if old == new => {}
                                _ => {
                                    return self.legacy_expr(
                                        &Expr::Object(before.clone()),
                                        &Expr::Object(after.clone()),
                                        slot,
                                    )
                                }
                            }
                        }
                        _ if old == new => {}
                        _ => {
                            return self.legacy_expr(
                                &Expr::Object(before.clone()),
                                &Expr::Object(after.clone()),
                                slot,
                            )
                        }
                    }
                }
                Ok(edits)
            }
            _ => self.legacy_expr(before, after, slot),
        }
    }
    fn legacy_expr(&mut self, before: &Expr, after: &Expr, slot: bool) -> Result<Vec<TextEdit>> {
        let range = source_range(self.file, before.span())?;
        let region =
            emit_region_from_source_cached(self.source_prefix(), self.file, before, after)?;
        let code = region.code.trim();
        // Elsewhere the replacement's precedence may differ from the original's, so it is
        // grouped. Babel prints no such parentheses, and minifiers keep them around functions
        // as an eager-compile hint.
        let code = if slot && !matches!(after, Expr::Seq(_)) {
            code.to_owned()
        } else {
            format!("({code})")
        };
        let code =
            retain_expression_comments(self.file, self.comments, &range, &region.reused, code)?;
        Ok(vec![TextEdit {
            start: range.start,
            end: range.end,
            new_text: code,
        }])
    }
    fn typed_root_region(&mut self, before: Root<'_>, after: Root<'_>) -> Result<Vec<TextEdit>> {
        let range = source_range(self.file, before.span())?;
        let region = match (before, after) {
            (Root::Module(before), Root::Module(after)) => {
                emit_region_from_source_cached(self.source_prefix(), self.file, before, after)?
            }
            (Root::Statement(before), Root::Statement(after)) => {
                emit_region_from_source_cached(self.source_prefix(), self.file, before, after)?
            }
            _ => bail!("source region changes a statement/module container kind"),
        };
        let text = retain_comments(
            self.file,
            self.comments,
            &range,
            &region.reused,
            region.code,
        )?;
        Ok(vec![TextEdit {
            start: range.start,
            end: range.end,
            new_text: text,
        }])
    }
    fn import_source(&mut self, before: &ImportDecl, after: &ImportDecl) -> Result<Vec<TextEdit>> {
        let declaration = source_range(self.file, before.span)?;
        let literal = source_range(self.file, before.src.span)?;
        if literal.start < declaration.start || literal.end > declaration.end {
            bail!("import specifier literal is not owned by its declaration");
        }
        if before.src.value == after.src.value {
            return Ok(Vec::new());
        }
        let value = after
            .src
            .value
            .as_str()
            .context("rewritten import specifier is not representable as UTF-8")?;
        let code = js_literal::string_literal(value);
        Ok(vec![TextEdit {
            start: literal.start,
            end: literal.end,
            new_text: code,
        }])
    }
    fn root(&mut self, before: Root<'_>, after: Root<'_>) -> Result<Vec<TextEdit>> {
        if before.same(after) {
            return Ok(Vec::new());
        }
        if before
            .directive()
            .zip(after.directive())
            .is_some_and(|(old, new)| {
                old.value == new.value
                    && old.raw.as_ref().is_some_and(|raw| raw.contains('\\'))
                        == new.raw.as_ref().is_some_and(|raw| raw.contains('\\'))
            })
        {
            // An authored directive stays a directive.
            return Ok(Vec::new());
        }
        match (before, after) {
            (
                Root::Module(ModuleItem::ModuleDecl(ModuleDecl::Import(old))),
                Root::Module(ModuleItem::ModuleDecl(ModuleDecl::Import(new))),
            ) if import_literal_only_changed(old, new) => self.import_source(old, new),
            (
                Root::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(old))),
                Root::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(new))),
            ) => self.decl(&old.decl, &new.decl),
            (
                Root::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultDecl(old))),
                Root::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultDecl(new))),
            ) => match (&old.decl, &new.decl) {
                // `export default function` edits its body statement by statement, as a
                // function declaration does, so comments between statements stay in place.
                (DefaultDecl::Fn(old), DefaultDecl::Fn(new)) if old.ident == new.ident => {
                    self.function_body(&old.function, &new.function)
                }
                // `export default class` edits member by member, as a class declaration does.
                (DefaultDecl::Class(old), DefaultDecl::Class(new)) if old.ident == new.ident => {
                    match self.class_members(&old.class, &new.class)? {
                        Some(edits) => Ok(edits),
                        None => self.typed_root_region(before, after),
                    }
                }
                _ => self.typed_root_region(before, after),
            },
            (
                Root::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultExpr(old))),
                Root::Module(ModuleItem::ModuleDecl(ModuleDecl::ExportDefaultExpr(new))),
            ) => self.expr(&old.expr, &new.expr),
            _ => match (before.stmt(), after.stmt()) {
                (Some(Stmt::Decl(old)), Some(Stmt::Decl(new))) => self.decl(old, new),
                (Some(Stmt::Expr(old)), Some(Stmt::Expr(new))) => self.expr(&old.expr, &new.expr),
                (Some(Stmt::Return(old)), Some(Stmt::Return(new))) => match (&old.arg, &new.arg) {
                    (Some(old), Some(new)) => self.slot_expr(old, new),
                    _ => self.typed_root_region(before, after),
                },
                (Some(Stmt::Throw(old)), Some(Stmt::Throw(new))) => {
                    self.slot_expr(&old.arg, &new.arg)
                }
                (Some(Stmt::If(old)), Some(Stmt::If(new)))
                    if old.span == new.span && old.alt.is_some() == new.alt.is_some() =>
                {
                    let mut edits = self.slot_expr(&old.test, &new.test)?;
                    edits
                        .extend(self.root(Root::Statement(&old.cons), Root::Statement(&new.cons))?);
                    if let (Some(old), Some(new)) = (&old.alt, &new.alt) {
                        edits.extend(self.root(Root::Statement(old), Root::Statement(new))?);
                    }
                    Ok(edits)
                }
                (Some(Stmt::Switch(old)), Some(Stmt::Switch(new)))
                    if old.span == new.span
                        && old.cases.len() == new.cases.len()
                        && old.cases.iter().zip(&new.cases).all(|(old, new)| {
                            old.span == new.span && old.test.is_some() == new.test.is_some()
                        }) =>
                {
                    let mut edits = self.slot_expr(&old.discriminant, &new.discriminant)?;
                    for (old, new) in old.cases.iter().zip(&new.cases) {
                        if let (Some(old), Some(new)) = (&old.test, &new.test) {
                            edits.extend(self.slot_expr(old, new)?);
                        }
                        edits.extend(self.list(
                            &old.cons.iter().map(Root::Statement).collect::<Vec<_>>(),
                            &new.cons.iter().map(Root::Statement).collect::<Vec<_>>(),
                            source_range(self.file, old.span)?.end,
                        )?);
                    }
                    Ok(edits)
                }
                // Loops whose header is unchanged edit only their body.
                (Some(Stmt::For(old)), Some(Stmt::For(new)))
                    if old.span == new.span
                        && old.init == new.init
                        && old.test == new.test
                        && old.update == new.update =>
                {
                    self.root(Root::Statement(&old.body), Root::Statement(&new.body))
                }
                (Some(Stmt::ForOf(old)), Some(Stmt::ForOf(new)))
                    if old.span == new.span
                        && old.is_await == new.is_await
                        && old.left == new.left
                        && old.right == new.right =>
                {
                    self.root(Root::Statement(&old.body), Root::Statement(&new.body))
                }
                (Some(Stmt::ForIn(old)), Some(Stmt::ForIn(new)))
                    if old.span == new.span && old.left == new.left && old.right == new.right =>
                {
                    self.root(Root::Statement(&old.body), Root::Statement(&new.body))
                }
                (Some(Stmt::While(old)), Some(Stmt::While(new)))
                    if old.span == new.span && old.test == new.test =>
                {
                    self.root(Root::Statement(&old.body), Root::Statement(&new.body))
                }
                (Some(Stmt::Block(old)), Some(Stmt::Block(new))) if old.ctxt == new.ctxt => self
                    .list(
                        &old.stmts.iter().map(Root::Statement).collect::<Vec<_>>(),
                        &new.stmts.iter().map(Root::Statement).collect::<Vec<_>>(),
                        source_range(self.file, old.span)?.end - 1,
                    ),
                _ => self.typed_root_region(before, after),
            },
        }
    }
    fn function_body(&mut self, before: &Function, after: &Function) -> Result<Vec<TextEdit>> {
        if !same_function_header(before, after) {
            bail!("source preserving emission cannot rewrite an unsupported function header");
        }
        match (&before.body, &after.body) {
            (Some(old), Some(new)) if old.span == new.span => self.list(&old.stmts.iter().map(Root::Statement).collect::<Vec<_>>(), &new.stmts.iter().map(Root::Statement).collect::<Vec<_>>(), source_range(self.file, old.span)?.end - 1),
            (None, None) => Ok(Vec::new()),
            _ => bail!("source preserving emission cannot replace a function body without a retained source container"),
        }
    }
    /// Edits a class member by member, so a change inside one method keeps the rest of the class,
    /// its formatting and its comments in place. `None` when a header or a member's shape changed
    /// and the class has to be printed as a whole.
    fn class_members(&mut self, before: &Class, after: &Class) -> Result<Option<Vec<TextEdit>>> {
        if !same_class_header(before, after) {
            return Ok(None);
        }
        let mut edits = Vec::new();
        for (old, new) in before.body.iter().zip(&after.body) {
            if old == new {
                continue;
            }
            match (old, new) {
                (ClassMember::Method(old), ClassMember::Method(new))
                    if same_method_header(old, new) =>
                {
                    edits.extend(self.function_body(&old.function, &new.function)?);
                }
                (ClassMember::PrivateMethod(old), ClassMember::PrivateMethod(new))
                    if same_private_method_header(old, new) =>
                {
                    edits.extend(self.function_body(&old.function, &new.function)?);
                }
                (ClassMember::Constructor(old), ClassMember::Constructor(new))
                    if same_constructor_header(old, new) =>
                {
                    let (Some(old_body), Some(new_body)) = (&old.body, &new.body) else {
                        return Ok(None);
                    };
                    edits.extend(
                        self.list(
                            &old_body
                                .stmts
                                .iter()
                                .map(Root::Statement)
                                .collect::<Vec<_>>(),
                            &new_body
                                .stmts
                                .iter()
                                .map(Root::Statement)
                                .collect::<Vec<_>>(),
                            source_range(self.file, old_body.span)?.end - 1,
                        )?,
                    );
                }
                (ClassMember::ClassProp(old), ClassMember::ClassProp(new))
                    if same_field_header(old, new, |prop| prop.value = None) =>
                {
                    match (&old.value, &new.value) {
                        (Some(old), Some(new)) => edits.extend(self.slot_expr(old, new)?),
                        _ => return Ok(None),
                    }
                }
                (ClassMember::PrivateProp(old), ClassMember::PrivateProp(new))
                    if same_field_header(old, new, |prop| prop.value = None) =>
                {
                    match (&old.value, &new.value) {
                        (Some(old), Some(new)) => edits.extend(self.slot_expr(old, new)?),
                        _ => return Ok(None),
                    }
                }
                _ => return Ok(None),
            }
        }
        Ok(Some(edits))
    }
    fn typed_decl_region(&mut self, before: &Decl, after: &Decl) -> Result<Vec<TextEdit>> {
        let range = source_range(self.file, before.span())?;
        let region =
            emit_region_from_source_cached(self.source_prefix(), self.file, before, after)?;
        let code = retain_comments(
            self.file,
            self.comments,
            &range,
            &region.reused,
            region.code,
        )?;
        Ok(vec![TextEdit {
            start: range.start,
            end: range.end,
            new_text: code,
        }])
    }
    fn decl(&mut self, before: &Decl, after: &Decl) -> Result<Vec<TextEdit>> {
        match (before, after) {
            (Decl::TsTypeAlias(old), Decl::TsTypeAlias(new))
                if self.grammar.flow() && old != new =>
            {
                bail!("original Flow type declarations require an explicit authored lexical edit")
            }
            (Decl::Fn(old), Decl::Fn(new))
                if old.ident == new.ident && old.declare == new.declare =>
            {
                self.function_body(&old.function, &new.function)
            }
            (Decl::Class(old), Decl::Class(new))
                if old.ident == new.ident && old.declare == new.declare =>
            {
                match self.class_members(&old.class, &new.class)? {
                    Some(edits) => Ok(edits),
                    None => self.typed_decl_region(before, after),
                }
            }
            (Decl::Var(old), Decl::Var(new))
                if old.kind == new.kind
                    && old.declare == new.declare
                    && old.ctxt == new.ctxt
                    && old.decls.len() == new.decls.len()
                    && old
                        .decls
                        .iter()
                        .zip(&new.decls)
                        .all(|(old, new)| old.name == new.name && old.definite == new.definite) =>
            {
                let mut edits = Vec::new();
                for (old, new) in old.decls.iter().zip(&new.decls) {
                    match (&old.init, &new.init) {
                        (Some(old), Some(new)) => edits.extend(self.slot_expr(old, new)?),
                        (None, None) => {}
                        _ => return self.typed_decl_region(before, after),
                    }
                }
                Ok(edits)
            }
            _ => self.typed_decl_region(before, after),
        }
    }
    /// Whether a modified list item (`!before.same(after)`) still owns its original's source.
    fn provenance(&self, before: Root<'_>, after: Root<'_>) -> Result<bool> {
        if let (
            Root::Module(ModuleItem::ModuleDecl(ModuleDecl::Import(old))),
            Root::Module(ModuleItem::ModuleDecl(ModuleDecl::Import(new))),
        ) = (before, after)
        {
            if import_literal_only_changed(old, new) {
                let declaration = source_range(self.file, old.span)?;
                let literal = source_range(self.file, old.src.span)?;
                return Ok(declaration.start <= literal.start && literal.end <= declaration.end);
            }
        }
        if let (Some(Stmt::Expr(old)), Some(Stmt::Expr(new))) = (before.stmt(), after.stmt()) {
            if old.span == new.span {
                if let Some((span, keyword, operand, _)) = keyword_operands(&old.expr, &new.expr) {
                    let container = source_range(self.file, old.span)?;
                    let wrapper = source_range(self.file, span)?;
                    let argument = source_range(self.file, operand.span())?;
                    // A generated operand keeps the statement's provenance.
                    return Ok(container.start <= wrapper.start
                        && wrapper.end <= container.end
                        && wrapper.start <= argument.start
                        && argument.end <= wrapper.end
                        && self.file.src[wrapper].starts_with(keyword));
                }
            }
            if old.span == new.span && new.expr.span().is_dummy() {
                // A retained statement may contain a generated (DUMMY root) expression.
                let container = source_range(self.file, old.span)?;
                let expression = source_range(self.file, old.expr.span())?;
                return Ok(container.start <= expression.start && expression.end <= container.end);
            }
        }
        if let (Some(Stmt::Block(old)), Some(Stmt::Block(new))) = (before.stmt(), after.stmt()) {
            if old.span == new.span && old.ctxt == new.ctxt {
                let range = source_range(self.file, old.span)?;
                let source = &self.file.src[range];
                // A retained block stays owned even when every leaf was replaced.
                return Ok(source.starts_with('{') && source.ends_with('}'));
            }
        }
        if matches!(
            before.kind(),
            "return" | "throw" | "exportDecl" | "exportExpr" | "exportDefault"
        ) {
            return Ok(true);
        }
        if let (Some(Stmt::Decl(Decl::Var(old))), Some(Stmt::Decl(Decl::Var(new)))) =
            (before.stmt(), after.stmt())
        {
            if old
                .decls
                .iter()
                .any(|old| new.decls.iter().any(|new| old.name == new.name))
            {
                return Ok(true);
            }
        }
        // Anchors are typed source-owned leaves, not coincident spans.
        let mut before_anchors = TypedAnchors::new(self.file);
        before.visit(&mut before_anchors);
        let mut matcher = TypedAnchorMatch {
            file: self.file,
            before: &before_anchors.nodes,
            found: false,
        };
        after.visit(&mut matcher);
        Ok(matcher.found)
    }
    fn statement_range(&self, root: Root<'_>, limit: usize) -> Result<Range<usize>> {
        let mut range = source_range(self.file, root.span())?;
        if !root.terminated() || self.file.src[range.clone()].ends_with(';') {
            return Ok(range);
        }
        let mut cursor = range.end;
        while cursor < limit {
            if let Some(comment) = self
                .comments
                .iter()
                .find(|comment| comment.start == cursor && comment.end <= limit)
            {
                cursor = comment.end;
                continue;
            }
            let character = self.file.src[cursor..limit]
                .chars()
                .next()
                .context("statement trivia cursor")?;
            if character.is_whitespace() {
                cursor += character.len_utf8();
                continue;
            }
            if character == ';' {
                range.end = cursor + 1;
            }
            break;
        }
        Ok(range)
    }
    fn needs_asi_terminator(&self, root: Root<'_>, range: &Range<usize>, next: &str) -> bool {
        if self.file.src[range.clone()].ends_with(';') || !root.expression_ending() {
            return false;
        }
        let next = next.trim_start();
        matches!(next.chars().next(), Some('(' | '[' | '`' | '/'))
            || next.starts_with('+') && !next.starts_with("++")
            || next.starts_with('-') && !next.starts_with("--")
    }
    fn list(
        &mut self,
        before: &[Root<'_>],
        after: &[Root<'_>],
        end: usize,
    ) -> Result<Vec<TextEdit>> {
        let mut roots = HashMap::new();
        for (index, item) in before.iter().enumerate() {
            let span = item.span();
            source_range(self.file, span)?;
            if roots
                .insert((span.lo.0, span.hi.0, item.kind()), index)
                .is_some()
            {
                bail!("ambiguous original list-item provenance")
            }
        }
        let mut matched = Vec::new();
        // Whether each matched item is its original unchanged, compared once here: the
        // comparison walks the whole item, and an unchanged item needs no edit.
        let mut unchanged = Vec::new();
        let mut previous = None;
        for item in after {
            let span = item.span();
            if span.is_dummy() {
                matched.push(None);
                continue;
            }
            let index = *roots
                .get(&(span.lo.0, span.hi.0, item.kind()))
                .context("new list item has an untrusted snippet span; mark its root DUMMY_SP")?;
            let same = before[index].same(*item);
            if !same && !self.provenance(before[index], *item)? {
                bail!("ambiguous modified list-item provenance at {:?}; numeric snippet spans are not origins",span)
            }
            let key = (span.lo.0, span.hi.0, item.kind());
            if !self.used_source_roots.insert(key) {
                // Further copies of a source-owned root print as generated.
                matched.push(None);
                continue;
            }
            if previous.is_some_and(|old| index <= old) {
                bail!("source-preserving emission does not reorder original statements/attributes")
            }
            previous = Some(index);
            matched.push(Some(index));
            unchanged.push(same);
        }
        let directive_count = before
            .iter()
            .take_while(|item| item.directive().is_some())
            .count();
        let after_directives = after
            .iter()
            .enumerate()
            .take_while(|(index, item)| {
                let Some(literal) = item.directive() else {
                    return false;
                };
                // Printed as `(string)` so it cannot become a directive.
                !(!item.span().is_dummy()
                    && literal.span.is_dummy()
                    && matched[*index]
                        .is_some_and(|original| before[original].directive().is_none()))
            })
            .count();
        if after_directives != directive_count {
            bail!("source edits must preserve the original directive prologue without promoting later strings")
        }
        for index in 0..directive_count {
            if matched[index] != Some(index) {
                bail!("original directive items must retain their source-owned containers")
            }
            let old = before[index].directive().unwrap();
            let new = after[index].directive().unwrap();
            if old.value != new.value
                || old.raw.as_ref().is_some_and(|raw| raw.contains('\\'))
                    != new.raw.as_ref().is_some_and(|raw| raw.contains('\\'))
            {
                bail!("source edits cannot change escape-sensitive directive semantics")
            }
        }
        let kept: HashSet<_> = matched.iter().flatten().copied().collect();
        let mut ranges = Vec::new();
        for (i, item) in before.iter().enumerate() {
            let limit = before
                .get(i + 1)
                .map(|item| source_range(self.file, item.span()).map(|range| range.start))
                .transpose()?
                .unwrap_or(end);
            ranges.push(self.statement_range(*item, limit)?);
        }
        let mut edits = Vec::new();
        let mut terminators = HashSet::new();
        for i in 0..after.len().saturating_sub(1) {
            let Some(old) = matched[i] else { continue };
            if matched[i + 1] == Some(old + 1) {
                continue;
            }
            let next = if let Some(next) = matched[i + 1] {
                self.file.src[ranges[next].clone()].to_owned()
            } else {
                self.generated(after[i + 1])?
            };
            if self.needs_asi_terminator(before[old], &ranges[old], &next)
                && terminators.insert(ranges[old].end)
            {
                edits.push(TextEdit {
                    start: ranges[old].end,
                    end: ranges[old].end,
                    new_text: ";".into(),
                });
            }
        }
        for (i, range) in ranges.iter().enumerate() {
            if !kept.contains(&i) {
                edits.push(TextEdit {
                    start: range.start,
                    end: range.end,
                    new_text: self.retain(range, String::new())?,
                })
            }
        }
        let mut pending = Vec::new();
        let mut unchanged = unchanged.into_iter();
        for (item, matched) in after.iter().zip(matched) {
            if let Some(i) = matched {
                if !pending.is_empty() {
                    edits.push(self.insert(ranges[i].start, &pending)?);
                    pending.clear()
                }
                if unchanged.next() != Some(true) {
                    edits.extend(self.root(before[i], *item)?)
                }
            } else {
                pending.push(*item)
            }
        }
        if !pending.is_empty() {
            edits.push(self.insert(end, &pending)?)
        }
        Ok(edits)
    }
    fn generated(&self, root: Root<'_>) -> Result<String> {
        // Hoists that carry original Flow code must be registered explicitly.
        struct Types(bool);
        impl Visit for Types {
            fn visit_ts_type(&mut self, _: &TsType) {
                self.0 = true;
            }
            fn visit_expr(&mut self, expr: &Expr) {
                if matches!(
                    expr,
                    Expr::TsAs(_)
                        | Expr::TsTypeAssertion(_)
                        | Expr::TsSatisfies(_)
                        | Expr::TsInstantiation(_)
                ) {
                    self.0 = true
                }
                expr.visit_children_with(self)
            }
        }
        let mut types = Types(false);
        match root {
            Root::Module(item) => item.visit_with(&mut types),
            Root::Statement(stmt) => stmt.visit_with(&mut types),
        }
        if self.grammar.flow() && types.0 {
            bail!("new/modified Flow types require an authored generated module item")
        }
        match root {
            Root::Module(item) => emit_node(item),
            Root::Statement(stmt) => emit_node(stmt),
        }
    }
    fn insert(&mut self, position: usize, items: &[Root<'_>]) -> Result<TextEdit> {
        let mut code = String::from("\n");
        for item in items {
            code.push_str(&self.generated(*item)?);
            code.push('\n');
        }
        Ok(TextEdit {
            start: position,
            end: position,
            new_text: code,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::parser::{parse_expr, parse_module};
    use swc_core::common::DUMMY_SP;
    use swc_core::ecma::ast::Str;

    #[test]
    fn placeholder_prefix_is_selected_once_per_file_and_not_for_unchanged_files() {
        let parsed = parse_module("const a=old(1); const b=old(2);", "prefix.js").unwrap();
        let mut changed = parsed.module.clone();
        for item in &mut changed.body {
            let ModuleItem::Stmt(Stmt::Decl(Decl::Var(var))) = item else {
                unreachable!()
            };
            var.decls[0].init = Some(Box::new(Expr::Lit(Lit::Str(Str {
                span: DUMMY_SP,
                value: "generated".into(),
                raw: None,
            }))));
        }
        let scans = super::super::source_regions::prefix_scans();
        let output = emit(
            &parsed.file,
            &parsed.module,
            &changed,
            &parsed.comments,
            parsed.syntax.into(),
            true,
        )
        .unwrap();
        assert!(output.code.contains("generated"));
        assert_eq!(super::super::source_regions::prefix_scans() - scans, 1);
        let scans = super::super::source_regions::prefix_scans();
        emit(
            &parsed.file,
            &parsed.module,
            &parsed.module,
            &parsed.comments,
            parsed.syntax.into(),
            true,
        )
        .unwrap();
        assert_eq!(super::super::source_regions::prefix_scans(), scans);
    }

    #[test]
    fn retained_block_anchor_does_not_authorize_real_span_child_snippets() {
        let parsed = parse_module("{stylex.props(value);}", "block.js").unwrap();
        let mut transformed = parsed.module.clone();
        let ModuleItem::Stmt(Stmt::Block(block)) = &mut transformed.body[0] else {
            unreachable!()
        };
        let Stmt::Expr(statement) = &mut block.stmts[0] else {
            unreachable!()
        };
        statement.expr = parse_expr("inject()", "snippet.js").unwrap();
        let error = emit(
            &parsed.file,
            &parsed.module,
            &transformed,
            &parsed.comments,
            parsed.syntax.into(),
            true,
        )
        .unwrap_err();
        assert!(error.to_string().contains("provenance"), "{error}");
    }

    #[test]
    fn rewritten_import_specifiers_change_only_the_owned_string_literal_bytes() {
        for source in [
            "/* license */ import { colors as theme } from '~t/tokens.stylex'; // keep\nexport const value=1;\n",
            "import  \"~t/tokens.stylex\"  ; // bare\nexport const value=1;\n",
            "import type { Props } from '~t/tokens.stylex'; /* type */\nconst value: Props=null;",
            "import { colors } from '~t/tokens.stylex' with { type: 'json' }; // attributes\n",
        ] {
            let parsed=parse_module(source,"imports.js").unwrap();
            let mut transformed=parsed.module.clone();
            let ModuleItem::ModuleDecl(ModuleDecl::Import(import))=&mut transformed.body[0] else { unreachable!() };
            let original_range=source_range(&parsed.file,import.src.span).unwrap();
            import.src.value="./theme/tokens.stylex".into();
            import.src.raw=None;
            let output=emit(&parsed.file,&parsed.module,&transformed,&parsed.comments,parsed.syntax.into(),true).unwrap();
            let expected=format!("{}\"./theme/tokens.stylex\"{}",&source[..original_range.start],&source[original_range.end..]);
            assert_eq!(output.code,expected);
            assert_eq!(output.edits.len(),1);
            assert_eq!((output.edits[0].start,output.edits[0].end),(original_range.start,original_range.end));
        }
    }

    #[test]
    fn keyword_operand_pair_requires_retained_headers_and_owned_or_dummy_roots() {
        for source in [
            "function* f(){yield old();}",
            "async function f(){await old();}",
        ] {
            let parsed = parse_module(source, "keyword.js").unwrap();
            let ModuleItem::Stmt(Stmt::Decl(Decl::Fn(function))) = &parsed.module.body[0] else {
                unreachable!()
            };
            let Stmt::Expr(statement) = &function.function.body.as_ref().unwrap().stmts[0] else {
                unreachable!()
            };
            let before = &*statement.expr;
            let mut after = before.clone();
            match &mut after {
                Expr::Yield(value) => {
                    value.arg = Some(Box::new(Expr::Lit(Lit::Num(Number {
                        span: DUMMY_SP,
                        value: 1.0,
                        raw: None,
                    }))))
                }
                Expr::Await(value) => {
                    *value.arg = Expr::Lit(Lit::Num(Number {
                        span: DUMMY_SP,
                        value: 1.0,
                        raw: None,
                    }))
                }
                _ => unreachable!(),
            }
            assert!(keyword_operands(before, &after).is_some());
            let mut fake = after.clone();
            let original_operand = match before {
                Expr::Yield(value) => value.arg.as_ref().unwrap().span(),
                Expr::Await(value) => value.arg.span(),
                _ => unreachable!(),
            };
            let fake_operand = Box::new(Expr::Lit(Lit::Num(Number {
                span: original_operand,
                value: 1.0,
                raw: None,
            })));
            match &mut fake {
                Expr::Yield(value) => value.arg = Some(fake_operand),
                Expr::Await(value) => value.arg = fake_operand,
                _ => unreachable!(),
            }
            assert!(
                keyword_operands(before, &fake).is_none(),
                "a matching snippet number is not a retained operand"
            );
            match &mut after {
                Expr::Yield(value) => value.delegate = !value.delegate,
                Expr::Await(value) => value.span = DUMMY_SP,
                _ => unreachable!(),
            }
            assert!(
                keyword_operands(before, &after).is_none(),
                "keyword flags and authored wrapper spans remain mandatory"
            );
        }
    }

    #[test]
    fn retained_source_expression_statement_accepts_generated_dummy_expression() {
        let parsed = parse_module("import stylex from 'stylex'; stylex();", "paired.js").unwrap();
        let mut transformed = parsed.module.clone();
        let ModuleItem::Stmt(Stmt::Expr(statement)) = &mut transformed.body[1] else {
            panic!()
        };
        *statement.expr = Expr::Lit(Lit::Str(Str {
            span: DUMMY_SP,
            value: "".into(),
            raw: None,
        }));
        let output = emit(
            &parsed.file,
            &parsed.module,
            &transformed,
            &parsed.comments,
            parsed.syntax.into(),
            true,
        )
        .unwrap();
        assert!(output.code.starts_with("import stylex from 'stylex';"));
        assert!(!output.code.contains("stylex()"));
        assert!(super::super::source_compare::modules_equivalent(
            &parse_module(&output.code, "paired.js").unwrap().module,
            &transformed,
        ));
    }

    #[test]
    fn generated_expression_statement_inside_flow_function_keeps_header() {
        let parsed = parse_module(
            "import stylex from 'stylex'; function f<T: ?number>(value:T): mixed{stylex(value);}",
            "nested.js",
        )
        .unwrap();
        let mut transformed = parsed.module.clone();
        struct Replace;
        impl swc_core::ecma::visit::VisitMut for Replace {
            fn visit_mut_expr(&mut self, expression: &mut Expr) {
                if matches!(expression, Expr::Call(call) if matches!(&call.callee, swc_core::ecma::ast::Callee::Expr(callee) if matches!(&**callee, Expr::Ident(id) if id.sym == "stylex")))
                {
                    *expression = Expr::Lit(Lit::Str(Str {
                        span: DUMMY_SP,
                        value: "x123".into(),
                        raw: None,
                    }));
                } else {
                    swc_core::ecma::visit::VisitMutWith::visit_mut_children_with(expression, self);
                }
            }
        }
        swc_core::ecma::visit::VisitMutWith::visit_mut_with(&mut transformed, &mut Replace);
        let output = emit(
            &parsed.file,
            &parsed.module,
            &transformed,
            &parsed.comments,
            parsed.syntax.into(),
            true,
        )
        .unwrap();
        assert!(output
            .code
            .contains("function f<T: ?number>(value:T): mixed{"));
        assert!(!output.code.contains("stylex(value)"));
    }

    #[test]
    fn retained_statement_does_not_authorize_a_real_span_snippet_collision() {
        let parsed = parse_module("stylex.props(value);", "collision.js").unwrap();
        let mut transformed = parsed.module.clone();
        let ModuleItem::Stmt(Stmt::Expr(statement)) = &mut transformed.body[0] else {
            panic!()
        };
        statement.expr = parse_expr("inject()", "snippet.js").unwrap();
        let error = emit(
            &parsed.file,
            &parsed.module,
            &transformed,
            &parsed.comments,
            parsed.syntax.into(),
            true,
        )
        .unwrap_err();
        assert!(error.to_string().contains("provenance"));
    }
}
