//! SWC's `resolver` replayed over the oxc AST.
//!
//! Each method mirrors the SWC `VisitMut` method named in its comment
//! (`swc_ecma_transforms_base` 51.0.1, `resolver/mod.rs`), including the
//! order in which children are visited and which flags are saved and
//! restored, because a flag left behind (`ident_type` after an import, for
//! example) decides how later identifiers bind. Contexts are written to maps
//! keyed by oxc span starts instead of into the nodes.
//!
//! Differences from SWC that cannot change a context:
//! - scopes materialize a mark only when a context is needed (SWC calls
//!   `Mark::fresh` for every scope);
//! - `strict_mode` is not tracked: the root resolves a `Module`, which sets it
//!   for the whole program;
//! - the facts SWC's TypeScript namespace pass needs (`NamespaceLookupState`
//!   there) are collected here with the same rules; the pass itself runs on
//!   the lowered IR (`super::namespace`).

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;
use rustc_hash::FxHashMap;
use swc_core::common::{DUMMY_SP, Mark, SyntaxContext};
use swc_core::ecma::ast::Id;
use swc_core::ecma::utils::ts_bindings::{TsLexicalNamespaceId, TsLexicalScopes};

use super::ScopeNode;
use super::hoister::Hoister;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScopeKind {
  Block,
  Fn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeclKind {
  Lexical,
  Param,
  Var,
  Function,
  Type,
}

impl DeclKind {
  fn of(kind: VariableDeclarationKind) -> Self {
    match kind {
      VariableDeclarationKind::Var => Self::Var,
      _ => Self::Lexical,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IdentType {
  Binding,
  Ref,
}

/// Hashes an `Ident` by the hash it already carries.
#[derive(Default)]
pub(super) struct IdentHasher(u64);

impl std::hash::Hasher for IdentHasher {
  #[inline]
  fn write_u64(&mut self, packed: u64) {
    // `Ident` writes `len | hash << 32`.
    self.0 = (packed ^ (packed >> 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
  }

  fn write(&mut self, bytes: &[u8]) {
    // Not reached for `Ident` keys; kept correct for any other key.
    for &b in bytes {
      self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
  }

  #[inline]
  fn finish(&self) -> u64 {
    self.0
  }
}

pub(super) type IdentMap<'a, V> =
  std::collections::HashMap<Ident<'a>, V, std::hash::BuildHasherDefault<IdentHasher>>;
pub(super) type IdentSet<'a> =
  std::collections::HashSet<Ident<'a>, std::hash::BuildHasherDefault<IdentHasher>>;

pub(super) struct Scope<'a> {
  pub(super) kind: ScopeKind,
  /// The scope's mark when it is fixed (top level, enum members).
  fixed: Option<Mark>,
  /// Materialized context, `empty` until first needed.
  ctxt: SyntaxContext,
  pub(super) symbols: IdentMap<'a, DeclKind>,
  pub(super) types: IdentSet<'a>,
}

pub(super) struct Output {
  pub(super) idents: FxHashMap<u32, SyntaxContext>,
  pub(super) scopes: FxHashMap<(ScopeNode, u32), SyntaxContext>,
  /// What SWC's namespace pass takes, when SWC would run it.
  pub(super) namespace_lookup: Option<NamespaceLookupFacts>,
}

/// SWC's `NamespaceLookupFacts`: what its TypeScript namespace pass takes
/// from the lexical walk.
pub(crate) struct NamespaceLookupFacts {
  pub(crate) scopes: TsLexicalScopes,
  pub(crate) collect_type_scopes: bool,
  pub(crate) alias_fallbacks: FxHashMap<Id, SyntaxContext>,
}

/// SWC's `NamespaceLookupState` (`resolver/typescript/state.rs`).
#[derive(Default)]
struct NamespaceLookupState {
  scopes: TsLexicalScopes,
  collect_type_scopes: bool,
  required: bool,
  has_aliases: bool,
  alias_fallbacks: FxHashMap<Id, SyntaxContext>,
}

impl NamespaceLookupState {
  /// `NamespaceLookupState::namespace`: interns `(sym, ctxt)`; a second
  /// declaration of the same binding is a merge and needs the lookup.
  fn namespace(&mut self, sym: &str, ctxt: SyntaxContext) -> TsLexicalNamespaceId {
    let ident = swc_core::ecma::ast::Ident::new(sym.into(), DUMMY_SP, ctxt);
    let (owner, inserted) = self.scopes.namespace(&ident);
    if !inserted {
      self.required = true;
    }
    owner
  }

  /// `NamespaceLookupState::needs_lookup`.
  fn needs_lookup(&self) -> bool {
    self.required || (self.scopes.has_namespaces() && self.has_aliases)
  }

  fn take_facts(self) -> NamespaceLookupFacts {
    NamespaceLookupFacts {
      scopes: self.scopes,
      collect_type_scopes: self.collect_type_scopes,
      alias_fallbacks: self.alias_fallbacks,
    }
  }
}

pub(super) struct Resolver<'a> {
  top_level_mark: Mark,
  unresolved_mark: Mark,
  pub(super) handle_types: bool,
  unresolved_ctxt: SyntaxContext,

  /// The current scope chain; the last entry is the current scope.
  pub(super) scopes: Vec<Scope<'a>>,
  pool: Vec<(IdentMap<'a, DeclKind>, IdentSet<'a>)>,

  pub(super) ident_type: IdentType,
  pub(super) in_type: bool,
  in_ts_module: bool,
  /// Inside erased type syntax (SWC's `in_erased_type`).
  in_erased_type: bool,
  /// The nearest enclosing identifier-named namespace (SWC's
  /// `namespace_owner`).
  namespace_owner: Option<TsLexicalNamespaceId>,
  /// The next `function` is an object getter or setter.
  accessor: bool,
  pub(super) decl_kind: DeclKind,

  idents: FxHashMap<u32, SyntaxContext>,
  nodes: FxHashMap<(ScopeNode, u32), SyntaxContext>,
  ns: NamespaceLookupState,
}

pub(super) fn resolve(
  program: &Program<'_>,
  unresolved_mark: Mark,
  top_level_mark: Mark,
  typescript: bool,
) -> Output {
  assert_ne!(unresolved_mark, Mark::root());
  let mut resolver = Resolver {
    top_level_mark,
    unresolved_mark,
    handle_types: typescript,
    unresolved_ctxt: SyntaxContext::empty().apply_mark(unresolved_mark),
    scopes: Vec::with_capacity(32),
    pool: Vec::new(),
    ident_type: IdentType::Ref,
    in_type: false,
    in_ts_module: false,
    in_erased_type: false,
    namespace_owner: None,
    accessor: false,
    decl_kind: DeclKind::Lexical,
    idents: FxHashMap::with_capacity_and_hasher(program.source_text.len() / 16, Default::default()),
    nodes: FxHashMap::default(),
    ns: NamespaceLookupState::default(),
  };
  resolver.push(ScopeKind::Fn, Some(top_level_mark));
  resolver.visit_program(program);
  let namespace_lookup = resolver
    .ns
    .needs_lookup()
    .then(|| std::mem::take(&mut resolver.ns).take_facts());
  Output {
    idents: resolver.idents,
    scopes: resolver.nodes,
    namespace_lookup,
  }
}

/// Saved per-resolver flags: SWC's `with_child` runs the child on a new
/// `Resolver` that copies them, so the parent's are untouched afterwards.
struct Flags {
  ident_type: IdentType,
  in_type: bool,
  in_ts_module: bool,
  in_erased_type: bool,
  namespace_owner: Option<TsLexicalNamespaceId>,
  decl_kind: DeclKind,
}

impl<'a> Resolver<'a> {
  // ----- scopes -----

  fn push(&mut self, kind: ScopeKind, fixed: Option<Mark>) {
    let (symbols, types) = self.pool.pop().unwrap_or_default();
    self.scopes.push(Scope {
      kind,
      fixed,
      ctxt: SyntaxContext::empty(),
      symbols,
      types,
    });
  }

  fn pop(&mut self) {
    let scope = self.scopes.pop().expect("scope stack underflow");
    let (mut symbols, mut types) = (scope.symbols, scope.types);
    symbols.clear();
    types.clear();
    self.pool.push((symbols, types));
  }

  #[inline]
  pub(super) fn current(&mut self) -> &mut Scope<'a> {
    self.scopes.last_mut().expect("no scope")
  }

  /// `Scope::ctxt`.
  fn scope_ctxt(&mut self, index: usize) -> SyntaxContext {
    let top_level_mark = self.top_level_mark;
    let scope = &mut self.scopes[index];
    if scope.ctxt == SyntaxContext::empty() {
      let mark = scope.fixed.unwrap_or_else(|| Mark::fresh(top_level_mark));
      scope.ctxt = SyntaxContext::empty().apply_mark(mark);
    }
    scope.ctxt
  }

  fn current_ctxt(&mut self) -> SyntaxContext {
    self.scope_ctxt(self.scopes.len() - 1)
  }

  /// `Resolver::with_child`.
  pub(super) fn with_child(&mut self, kind: ScopeKind, op: impl FnOnce(&mut Self)) {
    let flags = Flags {
      ident_type: self.ident_type,
      in_type: self.in_type,
      in_ts_module: self.in_ts_module,
      in_erased_type: self.in_erased_type,
      namespace_owner: self.namespace_owner,
      decl_kind: self.decl_kind,
    };
    self.push(kind, None);
    self.ident_type = IdentType::Ref;
    op(self);
    // A scope inside a namespace body records its namespace, so the
    // namespace pass can tell which body a declaration belongs to.
    if let Some(owner) = self.namespace_owner
      && self.namespace_owner == flags.namespace_owner
    {
      let unresolved_mark = self.unresolved_mark;
      let scope = self.current();
      // Enum members deliberately share the unresolved context.
      if scope.fixed != Some(unresolved_mark)
        && (!scope.symbols.is_empty() || !scope.types.is_empty())
      {
        let ctxt = self.current_ctxt();
        self.ns.scopes.scope(ctxt, owner);
      }
    }
    self.pop();
    self.ident_type = flags.ident_type;
    self.in_type = flags.in_type;
    self.in_ts_module = flags.in_ts_module;
    self.in_erased_type = flags.in_erased_type;
    self.namespace_owner = flags.namespace_owner;
    self.decl_kind = flags.decl_kind;
  }

  /// `NamespaceLookupState::require_type_scopes` for a function, arrow or
  /// class expression in erased type syntax.
  fn require_type_scopes_if_erased(&mut self) {
    if self.in_erased_type {
      self.ns.collect_type_scopes = true;
    }
  }

  /// `Resolver::mark_block`: a node keeps the first context it gets.
  fn mark_node(&mut self, node: ScopeNode, start: u32) {
    if !self.nodes.contains_key(&(node, start)) {
      let ctxt = self.current_ctxt();
      self.nodes.insert((node, start), ctxt);
    }
  }

  // ----- identifiers -----

  #[inline]
  pub(super) fn has_ctxt(&self, start: u32) -> bool {
    self.idents.contains_key(&start)
  }

  /// `Resolver::scope_for_ref_inner`. `None` means unresolved.
  pub(super) fn scope_for_ref(&self, sym: Ident<'a>, stop_an_fn_scope: bool) -> Option<usize> {
    if self.handle_types && self.in_type {
      for (index, scope) in self.scopes.iter().enumerate().rev() {
        if scope.types.contains(&sym) {
          return Some(index);
        }
        if scope.kind == ScopeKind::Fn && stop_an_fn_scope {
          return None;
        }
      }
    }
    for (index, scope) in self.scopes.iter().enumerate().rev() {
      if scope.symbols.contains_key(&sym) {
        // `undefined`, `NaN` and `Infinity` resolve as globals only in scripts;
        // the root always resolves a module.
        return Some(index);
      }
      if scope.kind == ScopeKind::Fn && stop_an_fn_scope {
        return None;
      }
    }
    None
  }

  /// `Resolver::modify`.
  pub(super) fn modify(&mut self, sym: Ident<'a>, start: u32, kind: DeclKind) {
    if self.has_ctxt(start) {
      return;
    }
    let in_type = self.in_type;
    let scope = self.current();
    if in_type {
      scope.types.insert(sym);
    } else {
      scope.symbols.insert(sym, kind);
    }
    let ctxt = self.current_ctxt();
    self.idents.insert(start, ctxt);
  }

  /// `visit_mut_ident`.
  fn ident(&mut self, sym: Ident<'a>, start: u32) {
    if self.has_ctxt(start) {
      return;
    }
    match self.ident_type {
      IdentType::Binding => self.modify(sym, start, self.decl_kind),
      IdentType::Ref => {
        let ctxt = match self.scope_for_ref(sym, false) {
          Some(index) => self.scope_ctxt(index),
          // The following `modify` ("support hoisting") is a no-op: the
          // identifier already has a context.
          None => self.unresolved_ctxt,
        };
        self.idents.insert(start, ctxt);
      },
    }
  }

  /// `Resolver::try_resolving_as_type`.
  fn try_resolving_as_type(&mut self, sym: Ident<'a>, start: u32) {
    if let Some(ctxt) = self.idents.get(&start)
      && ctxt.outer() == self.unresolved_mark
    {
      self.idents.remove(&start);
    }
    self.in_type = true;
    self.ident(sym, start);
    self.in_type = false;
  }

  // ----- statements -----

  /// `visit_mut_module_items`.
  fn module_items(&mut self, stmts: &[Statement<'a>]) {
    if !self.in_ts_module && self.current().kind != ScopeKind::Fn {
      for stmt in stmts {
        self.visit_statement(stmt);
      }
      return;
    }
    let kind = self.decl_kind;
    Hoister::new(self, kind).module_items(stmts);
    for stmt in stmts {
      self.visit_statement(stmt);
    }
  }

  /// `visit_mut_stmts`.
  fn stmts(&mut self, stmts: &[Statement<'a>]) {
    let kind = self.decl_kind;
    Hoister::new(self, kind).stmts(stmts);
    for stmt in stmts {
      self.visit_statement(stmt);
    }
  }

  /// `visit_mut_block_stmt` for a block the IR keeps as a `BlockStmt`.
  fn block(&mut self, node: ScopeNode, start: u32, stmts: &[Statement<'a>]) {
    self.with_child(ScopeKind::Block, |child| {
      child.mark_node(node, start);
      child.stmts(stmts);
    });
  }

  /// `visit_mut_stmt_within_child_scope`.
  fn stmt_within_child_scope(&mut self, stmt: &Statement<'a>) {
    self.with_child(ScopeKind::Block, |child| match stmt {
      Statement::BlockStatement(block) => {
        child.mark_node(ScopeNode::Block, block.span.start);
        child.stmts(&block.body);
      },
      _ => child.visit_statement(stmt),
    });
  }

  /// `visit_mut_var_decl` (and `visit_mut_using_decl`).
  fn var_decl(&mut self, decl: &VariableDeclaration<'a>) {
    if decl.declare && !self.handle_types {
      return;
    }
    let old_kind = self.decl_kind;
    self.decl_kind = DeclKind::of(decl.kind);
    for declarator in &decl.declarations {
      // `visit_mut_var_declarator`
      let old_type = self.ident_type;
      self.ident_type = IdentType::Binding;
      self.pat_with_ann(&declarator.id, declarator.type_annotation.as_deref());
      self.ident_type = old_type;
      if let Some(init) = &declarator.init {
        self.visit_expression(init);
      }
    }
    self.decl_kind = old_kind;
  }

  // ----- patterns -----

  /// A pattern with its type annotation, in SWC's order: a `BindingIdent`
  /// visits its annotation before its name (`visit_mut_binding_ident`);
  /// object and array patterns visit theirs last.
  fn pat_with_ann(&mut self, pat: &BindingPattern<'a>, ann: Option<&TSTypeAnnotation<'a>>) {
    match pat {
      BindingPattern::BindingIdentifier(id) => {
        let ident_type = self.ident_type;
        let in_type = self.in_type;
        self.ident_type = IdentType::Ref;
        if let Some(ann) = ann {
          self.visit_ts_type_annotation(ann);
        }
        self.ident_type = ident_type;
        self.ident(id.name, id.span.start);
        self.in_type = in_type;
        self.ident_type = ident_type;
      },
      _ => {
        self.visit_binding_pattern(pat);
        if let Some(ann) = ann {
          self.visit_ts_type_annotation(ann);
        }
      },
    }
  }

  /// `visit_mut_param` for one formal parameter (SWC `Param`, or an arrow's
  /// `Pat`): decorators, then the pattern (`AssignPat` when it has a default).
  fn param(&mut self, param: &FormalParameter<'a>) {
    for decorator in &param.decorators {
      self.visit_decorator(decorator);
    }
    self.pat_with_ann(&param.pattern, param.type_annotation.as_deref());
    if let Some(init) = &param.initializer {
      self.visit_expression(init);
    }
  }

  /// A rest parameter: `RestPat` visits its argument, then its annotation.
  fn rest_param(&mut self, rest: &FormalParameterRest<'a>) {
    for decorator in &rest.decorators {
      self.visit_decorator(decorator);
    }
    self.visit_binding_pattern(&rest.rest.argument);
    if let Some(ann) = &rest.type_annotation {
      self.visit_ts_type_annotation(ann);
    }
  }

  /// Declares the bindings of the non-rest parameters (`find_pat_ids`).
  fn predeclare_params<'p>(&mut self, params: impl Iterator<Item = &'p FormalParameter<'a>>)
  where
    'a: 'p,
  {
    for param in params {
      let scope = self.scopes.last_mut().expect("no scope");
      for_each_binding(&param.pattern, &mut |id| {
        scope.symbols.insert(id.name, DeclKind::Param);
      });
    }
  }

  // ----- functions and classes -----

  /// `visit_mut_function`, run in the function's scope. `decorators` are the
  /// method's (SWC keeps them on the `Function`).
  fn function(&mut self, f: &Function<'a>, decorators: &[Decorator<'a>]) {
    if !std::mem::take(&mut self.accessor) {
      self.require_type_scopes_if_erased();
    }
    self.mark_node(ScopeNode::Function, f.span.start);
    if let Some(type_params) = &f.type_parameters {
      self.visit_ts_type_parameter_declaration(type_params);
    }
    self.ident_type = IdentType::Ref;
    for decorator in decorators {
      self.visit_decorator(decorator);
    }
    self.predeclare_params(f.params.items.iter());
    if let Some(this_param) = &f.this_param {
      self.visit_ts_this_parameter(this_param);
    }
    self.ident_type = IdentType::Binding;
    for param in &f.params.items {
      self.ident_type = IdentType::Binding;
      self.param(param);
    }
    if let Some(rest) = &f.params.rest {
      self.ident_type = IdentType::Binding;
      self.rest_param(rest);
    }
    if let Some(return_type) = &f.return_type {
      self.visit_ts_type_annotation(return_type);
    }
    self.ident_type = IdentType::Ref;
    if let Some(body) = &f.body {
      // `FunctionBody` is not a block: its statements share the scope.
      self.stmts(&body.statements);
    }
  }

  /// `visit_mut_fn_decl`. The name is bound by the hoister.
  fn fn_decl(&mut self, f: &Function<'a>) {
    if f.declare && !self.handle_types {
      return;
    }
    self.with_child(ScopeKind::Fn, |child| child.function(f, &[]));
  }

  /// `visit_mut_fn_expr`.
  fn fn_expr(&mut self, f: &Function<'a>) {
    if let Some(id) = &f.id {
      self.with_child(ScopeKind::Fn, |child| {
        child.modify(id.name, id.span.start, DeclKind::Function);
        child.with_child(ScopeKind::Fn, |child| child.function(f, &[]));
      });
    } else {
      self.with_child(ScopeKind::Fn, |child| child.function(f, &[]));
    }
  }

  /// `visit_mut_arrow_expr`.
  fn arrow(&mut self, e: &ArrowFunctionExpression<'a>) {
    self.require_type_scopes_if_erased();
    self.with_child(ScopeKind::Fn, |child| {
      child.mark_node(ScopeNode::Arrow, e.span.start);
      if let Some(type_params) = &e.type_parameters {
        child.visit_ts_type_parameter_declaration(type_params);
      }
      let old = child.ident_type;
      child.ident_type = IdentType::Binding;
      child.predeclare_params(e.params.items.iter());
      for param in &e.params.items {
        child.param(param);
      }
      if let Some(rest) = &e.params.rest {
        child.rest_param(rest);
      }
      child.ident_type = old;
      match &e.body {
        ArrowFunctionBody::FunctionBody(body) => {
          child.stmts(&body.statements);
        },
        body => child.visit_expression(body.to_expression()),
      }
      if let Some(return_type) = &e.return_type {
        child.visit_ts_type_annotation(return_type);
      }
    });
  }

  /// `visit_mut_class_decl`.
  fn class_decl(&mut self, c: &Class<'a>) {
    if c.declare && !self.handle_types {
      return;
    }
    if let Some(id) = &c.id {
      self.modify(id.name, id.span.start, DeclKind::Lexical);
    }
    for decorator in &c.decorators {
      self.visit_decorator(decorator);
    }
    self.with_child(ScopeKind::Fn, |child| {
      child.ident_type = IdentType::Ref;
      child.class(c);
    });
  }

  /// `visit_mut_class_expr`.
  fn class_expr(&mut self, c: &Class<'a>) {
    self.require_type_scopes_if_erased();
    if let Some(heritage) = &c.heritage {
      self.visit_expression(&heritage.expression);
    }
    self.with_child(ScopeKind::Fn, |child| {
      child.ident_type = IdentType::Binding;
      if let Some(id) = &c.id {
        child.ident(id.name, id.span.start);
      }
      child.ident_type = IdentType::Ref;
      child.class(c);
    });
  }

  /// `visit_mut_class`.
  fn class(&mut self, c: &Class<'a>) {
    let old = self.ident_type;
    self.ident_type = IdentType::Ref;
    for decorator in &c.decorators {
      self.visit_decorator(decorator);
    }
    self.ident_type = IdentType::Ref;
    if let Some(heritage) = &c.heritage {
      self.visit_expression(&heritage.expression);
    }
    self.ident_type = IdentType::Binding;
    if let Some(type_params) = &c.type_parameters {
      self.visit_ts_type_parameter_declaration(type_params);
    }
    self.ident_type = IdentType::Ref;
    if let Some(type_args) = c
      .heritage
      .as_ref()
      .and_then(|h| h.type_arguments.as_deref())
    {
      self.visit_ts_type_parameter_instantiation(type_args);
    }
    self.ident_type = IdentType::Ref;
    for implements in &c.implements {
      self.expr_with_type_args(&implements.expression, implements.type_arguments.as_deref());
    }
    self.ident_type = old;
    for element in &c.body.body {
      self.class_element(element);
    }
  }

  fn class_element(&mut self, element: &ClassElement<'a>) {
    match element {
      ClassElement::MethodDefinition(m) if m.kind == MethodDefinitionKind::Constructor => {
        self.constructor(&m.value);
      },
      ClassElement::MethodDefinition(m) => {
        // `visit_mut_class_method` / `visit_mut_private_method`
        self.prop_key(&m.key, m.computed);
        if !matches!(m.key, PropertyKey::PrivateIdentifier(_)) {
          self.param_decorators(&m.value.params);
        }
        self.with_child(ScopeKind::Fn, |child| {
          child.function(&m.value, &m.decorators)
        });
      },
      ClassElement::PropertyDefinition(p) => {
        if let PropertyKey::PrivateIdentifier(_) = p.key {
          // `PrivateProp`: key, value, type, decorators.
          if let Some(value) = &p.value {
            self.visit_expression(value);
          }
          if let Some(ann) = &p.type_annotation {
            self.visit_ts_type_annotation(ann);
          }
          for decorator in &p.decorators {
            self.visit_decorator(decorator);
          }
        } else {
          // `visit_mut_class_prop`
          for decorator in &p.decorators {
            self.visit_decorator(decorator);
          }
          if p.computed {
            let old = self.ident_type;
            self.ident_type = IdentType::Binding;
            self.prop_key(&p.key, true);
            self.ident_type = old;
          }
          let old = self.ident_type;
          self.ident_type = IdentType::Ref;
          if let Some(value) = &p.value {
            self.visit_expression(value);
          }
          self.ident_type = old;
          if let Some(ann) = &p.type_annotation {
            self.visit_ts_type_annotation(ann);
          }
        }
      },
      ClassElement::AccessorProperty(p) => {
        // `AutoAccessor`: key, value, type, decorators.
        self.prop_key(&p.key, p.computed);
        if let Some(value) = &p.value {
          self.visit_expression(value);
        }
        if let Some(ann) = &p.type_annotation {
          self.visit_ts_type_annotation(ann);
        }
        for decorator in &p.decorators {
          self.visit_decorator(decorator);
        }
      },
      ClassElement::StaticBlock(block) => {
        self.block(ScopeNode::StaticBlock, block.span.start, &block.body);
      },
      ClassElement::TSIndexSignature(sig) => self.index_signature(sig),
    }
  }

  /// `visit_mut_prop_name`: only computed keys hold references.
  fn prop_key(&mut self, key: &PropertyKey<'a>, computed: bool) {
    if computed && let Some(expr) = key.as_expression() {
      self.visit_expression(expr);
    }
  }

  fn param_decorators(&mut self, params: &FormalParameters<'a>) {
    for param in &params.items {
      for decorator in &param.decorators {
        self.visit_decorator(decorator);
      }
    }
    if let Some(rest) = &params.rest {
      for decorator in &rest.decorators {
        self.visit_decorator(decorator);
      }
    }
  }

  /// `visit_mut_constructor`.
  fn constructor(&mut self, f: &Function<'a>) {
    self.param_decorators(&f.params);
    self.with_child(ScopeKind::Fn, |child| {
      child.mark_node(ScopeNode::Function, f.span.start);
      let old = child.ident_type;
      child.ident_type = IdentType::Binding;
      child.predeclare_params(f.params.items.iter().filter(|p| !is_param_prop(p)));
      for param in &f.params.items {
        // `visit_mut_param` and `visit_mut_ts_param_prop_param` both set
        // `Binding` and visit decorators, then the pattern.
        child.ident_type = IdentType::Binding;
        child.param(param);
      }
      if let Some(rest) = &f.params.rest {
        child.ident_type = IdentType::Binding;
        child.rest_param(rest);
      }
      child.ident_type = old;
      if let Some(body) = &f.body {
        child.stmts(&body.statements);
      }
    });
  }

  /// `visit_mut_ts_expr_with_type_args` for `implements` and interface
  /// `extends`: the name is an `Expr` (`Ident` or member chain) resolved in
  /// type space.
  fn expr_with_type_args(
    &mut self,
    name: &TSTypeName<'a>,
    type_args: Option<&TSTypeParameterInstantiation<'a>>,
  ) {
    if !self.handle_types {
      return;
    }
    let old = self.in_type;
    self.in_type = true;
    let in_erased_type = std::mem::replace(&mut self.in_erased_type, true);
    let ident_type = self.ident_type;
    self.ident_type = IdentType::Ref;
    self.type_name_leftmost(name);
    self.ident_type = ident_type;
    if let Some(type_args) = type_args {
      self.visit_ts_type_parameter_instantiation(type_args);
    }
    self.in_erased_type = in_erased_type;
    self.in_type = old;
  }

  /// The identifier SWC resolves in a type name: the leftmost one.
  fn type_name_leftmost(&mut self, name: &TSTypeName<'a>) {
    match name {
      TSTypeName::IdentifierReference(id) => self.ident(id.name, id.span.start),
      TSTypeName::QualifiedName(q) => self.type_name_leftmost(&q.left),
      TSTypeName::ThisExpression(t) => self.ident(Ident::from("this"), t.span.start),
    }
  }

  /// `visit_mut_ts_qualified_name` inside a `TsEntityName`.
  fn entity_name(&mut self, name: &TSTypeName<'a>) {
    match name {
      TSTypeName::IdentifierReference(id) => self.ident(id.name, id.span.start),
      TSTypeName::QualifiedName(q) => {
        self.ident_type = IdentType::Ref;
        self.entity_name(&q.left);
      },
      TSTypeName::ThisExpression(t) => self.ident(Ident::from("this"), t.span.start),
    }
  }

  // ----- TypeScript -----

  /// `visit_ts_signature_params`. `this_param` is SWC's leading `this`
  /// parameter.
  fn signature_params(
    &mut self,
    this_param: Option<&TSThisParameter<'a>>,
    params: &FormalParameters<'a>,
  ) {
    {
      let scope = self.scopes.last_mut().expect("no scope");
      if this_param.is_some() {
        scope.symbols.insert(Ident::from("this"), DeclKind::Param);
      }
      for param in &params.items {
        for_each_binding(&param.pattern, &mut |id| {
          scope.symbols.insert(id.name, DeclKind::Param);
        });
      }
      if let Some(rest) = &params.rest {
        for_each_binding(&rest.rest.argument, &mut |id| {
          scope.symbols.insert(id.name, DeclKind::Param);
        });
      }
    }
    let in_type = std::mem::replace(&mut self.in_type, false);
    let ident_type = std::mem::replace(&mut self.ident_type, IdentType::Binding);
    let decl_kind = std::mem::replace(&mut self.decl_kind, DeclKind::Param);
    if let Some(this_param) = this_param {
      self.ts_fn_param_ident(
        Ident::from("this"),
        this_param.this_span.start,
        this_param.type_annotation.as_deref(),
      );
    }
    for param in &params.items {
      self.pat_with_ann(&param.pattern, param.type_annotation.as_deref());
    }
    if let Some(rest) = &params.rest {
      self.visit_binding_pattern(&rest.rest.argument);
      if let Some(ann) = &rest.type_annotation {
        self.visit_ts_type_annotation(ann);
      }
    }
    self.decl_kind = decl_kind;
    self.ident_type = ident_type;
    self.in_type = in_type;
  }

  /// A `TsFnParam::Ident` the oxc AST does not keep as a `BindingIdentifier`.
  fn ts_fn_param_ident(&mut self, sym: Ident<'a>, start: u32, ann: Option<&TSTypeAnnotation<'a>>) {
    let ident_type = self.ident_type;
    let in_type = self.in_type;
    self.ident_type = IdentType::Ref;
    if let Some(ann) = ann {
      self.visit_ts_type_annotation(ann);
    }
    self.ident_type = ident_type;
    self.ident(sym, start);
    self.in_type = in_type;
    self.ident_type = ident_type;
  }

  /// `visit_mut_ts_index_signature`.
  fn index_signature(&mut self, sig: &TSIndexSignature<'a>) {
    if !self.handle_types {
      return;
    }
    self.with_child(ScopeKind::Block, |child| {
      let name = &sig.parameter;
      child.current().symbols.insert(name.name, DeclKind::Param);
      let in_type = std::mem::replace(&mut child.in_type, false);
      let ident_type = std::mem::replace(&mut child.ident_type, IdentType::Binding);
      let decl_kind = std::mem::replace(&mut child.decl_kind, DeclKind::Param);
      child.ts_fn_param_ident(name.name, name.span.start, Some(&name.type_annotation));
      child.decl_kind = decl_kind;
      child.ident_type = ident_type;
      child.in_type = in_type;
      child.visit_ts_type_annotation(&sig.type_annotation);
    });
  }

  /// `visit_ts_computed_key`.
  fn ts_computed_key(&mut self, key: &PropertyKey<'a>) {
    let in_type = std::mem::replace(&mut self.in_type, false);
    if let Some(expr) = key.as_expression() {
      self.visit_expression(expr);
    }
    self.in_type = in_type;
  }

  /// A signature with its own scope: type parameters, parameters, return
  /// type (`visit_mut_ts_fn_type` and friends).
  fn signature(
    &mut self,
    type_params: Option<&TSTypeParameterDeclaration<'a>>,
    this_param: Option<&TSThisParameter<'a>>,
    params: &FormalParameters<'a>,
    return_type: Option<&TSTypeAnnotation<'a>>,
  ) {
    self.with_child(ScopeKind::Fn, |child| {
      child.in_type = true;
      if let Some(type_params) = type_params {
        child.visit_ts_type_parameter_declaration(type_params);
      }
      child.signature_params(this_param, params);
      if let Some(return_type) = return_type {
        child.visit_ts_type_annotation(return_type);
      }
    });
  }

  /// `visit_mut_ts_type_param`.
  fn type_param(&mut self, param: &TSTypeParameter<'a>) {
    if !self.handle_types {
      return;
    }
    self.ident(param.name.name, param.name.span.start);
    let ident_type = self.ident_type;
    if let Some(default) = &param.default {
      self.visit_ts_type(default);
    }
    if let Some(constraint) = &param.constraint {
      self.visit_ts_type(constraint);
    }
    self.ident_type = ident_type;
  }

  /// Whether `expr` is the type of a const assertion (`x as const`), which
  /// SWC keeps as `TsConstAssertion` with no type.
  fn is_const_type(ty: &TSType<'a>) -> bool {
    matches!(ty, TSType::TSTypeReference(r)
      if r.type_arguments.is_none()
        && matches!(&r.type_name, TSTypeName::IdentifierReference(id) if id.name == "const"))
  }

  /// `visit_mut_ts_module_decl` / `visit_mut_ts_namespace_decl`.
  fn ts_namespace(&mut self, decl: &TSNamespaceDeclaration<'a>) {
    self.modify(decl.id.name, decl.id.span.start, DeclKind::Lexical);
    let owner = self.register_namespace(decl.id.name.as_str(), decl.id.span.start);
    self.with_child(ScopeKind::Block, |child| {
      child.in_ts_module = true;
      child.namespace_owner = Some(owner);
      match &decl.body {
        TSNamespaceDeclarationBody::TSModuleBlock(block) => child.module_items(&block.body),
        TSNamespaceDeclarationBody::TSNamespaceDeclaration(nested) => child.ts_namespace(nested),
      }
    });
  }

  /// `NamespaceLookupState::namespace` for the module name just bound.
  fn register_namespace(&mut self, sym: &str, start: u32) -> TsLexicalNamespaceId {
    let ctxt = self.idents.get(&start).copied().unwrap_or_default();
    self.ns.namespace(sym, ctxt)
  }
}

pub(super) fn is_param_prop(param: &FormalParameter<'_>) -> bool {
  param.accessibility.is_some() || param.readonly || param.r#override
}

/// Every `BindingIdentifier` a pattern declares, skipping expressions and
/// computed keys (`find_pat_ids`).
pub(super) fn for_each_binding<'a, 'p>(
  pat: &'p BindingPattern<'a>,
  op: &mut impl FnMut(&'p BindingIdentifier<'a>),
) {
  match pat {
    BindingPattern::BindingIdentifier(id) => op(id),
    BindingPattern::ObjectPattern(obj) => {
      for prop in &obj.properties {
        for_each_binding(&prop.value, op);
      }
      if let Some(rest) = &obj.rest {
        for_each_binding(&rest.argument, op);
      }
    },
    BindingPattern::ArrayPattern(arr) => {
      for elem in arr.elements.iter().flatten() {
        for_each_binding(elem, op);
      }
      if let Some(rest) = &arr.rest {
        for_each_binding(&rest.argument, op);
      }
    },
    BindingPattern::AssignmentPattern(assign) => for_each_binding(&assign.left, op),
  }
}

impl<'a> Visit<'a> for Resolver<'a> {
  /// `visit_mut_module`.
  fn visit_program(&mut self, program: &Program<'a>) {
    self.module_items(&program.body);
  }

  /// `visit_mut_expr`.
  fn visit_expression(&mut self, expr: &Expression<'a>) {
    let old = self.ident_type;
    self.ident_type = IdentType::Ref;
    match expr {
      Expression::FunctionExpression(f) => self.fn_expr(f),
      Expression::ClassExpression(c) => self.class_expr(c),
      Expression::ArrowFunctionExpression(e) => self.arrow(e),
      _ => walk::walk_expression(self, expr),
    }
    self.ident_type = old;
  }

  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    self.ident(it.name, it.span.start);
  }

  fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
    self.ident(it.name, it.span.start);
  }

  fn visit_label_identifier(&mut self, _: &LabelIdentifier<'a>) {}

  fn visit_identifier_name(&mut self, _: &IdentifierName<'a>) {}

  /// `visit_mut_object_lit`.
  fn visit_object_expression(&mut self, it: &ObjectExpression<'a>) {
    self.with_child(ScopeKind::Block, |child| {
      for prop in &it.properties {
        child.visit_object_property_kind(prop);
      }
    });
  }

  /// `visit_mut_prop`: methods and accessors are functions in their own
  /// scope, as anonymous function expressions are.
  fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
    self.prop_key(&it.key, it.computed);
    // SWC's getters and setters have no `Function`, so they never ask for
    // erased type scopes (`visit_mut_function` does).
    self.accessor = it.kind != PropertyKind::Init;
    self.visit_expression(&it.value);
    self.accessor = false;
  }

  /// `visit_mut_assign_pat` / `visit_mut_key_value_pat_prop`.
  fn visit_binding_property(&mut self, it: &BindingProperty<'a>) {
    self.prop_key(&it.key, it.computed);
    self.visit_binding_pattern(&it.value);
  }

  fn visit_assignment_target_property_property(
    &mut self,
    it: &AssignmentTargetPropertyProperty<'a>,
  ) {
    self.prop_key(&it.name, it.computed);
    self.visit_assignment_target_maybe_default(&it.binding);
  }

  fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
    self.block(ScopeNode::Block, it.span.start, &it.body);
  }

  fn visit_declaration(&mut self, it: &Declaration<'a>) {
    match it {
      Declaration::VariableDeclaration(decl) => self.var_decl(decl),
      Declaration::FunctionDeclaration(f) => self.fn_decl(f),
      Declaration::ClassDeclaration(c) => self.class_decl(c),
      Declaration::TSTypeAliasDeclaration(decl) => self.visit_ts_type_alias_declaration(decl),
      Declaration::TSInterfaceDeclaration(decl) => self.visit_ts_interface_declaration(decl),
      Declaration::TSEnumDeclaration(decl) => self.visit_ts_enum_declaration(decl),
      Declaration::TSExternalModuleDeclaration(decl) => {
        self.visit_ts_external_module_declaration(decl);
      },
      Declaration::TSNamespaceDeclaration(decl) => self.ts_namespace(decl),
      Declaration::TSGlobalDeclaration(decl) => self.visit_ts_global_declaration(decl),
      Declaration::TSImportEqualsDeclaration(decl) => {
        self.visit_ts_import_equals_declaration(decl);
      },
    }
  }

  fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
    self.var_decl(it);
  }

  /// SWC's `DoWhileStmt` visits its test first.
  fn visit_do_while_statement(&mut self, it: &DoWhileStatement<'a>) {
    self.visit_expression(&it.test);
    self.visit_statement(&it.body);
  }

  /// `visit_mut_for_stmt`.
  fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
    self.with_child(ScopeKind::Block, |child| {
      child.ident_type = IdentType::Binding;
      if let Some(init) = &it.init {
        child.visit_for_statement_init(init);
      }
      child.ident_type = IdentType::Ref;
      if let Some(test) = &it.test {
        child.visit_expression(test);
      }
      child.ident_type = IdentType::Ref;
      if let Some(update) = &it.update {
        child.visit_expression(update);
      }
      child.stmt_within_child_scope(&it.body);
    });
  }

  /// `visit_mut_for_in_stmt`.
  fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
    self.with_child(ScopeKind::Block, |child| {
      child.visit_for_statement_left(&it.left);
      child.visit_expression(&it.right);
      child.stmt_within_child_scope(&it.body);
    });
  }

  /// `visit_mut_for_of_stmt`.
  fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
    self.with_child(ScopeKind::Block, |child| {
      child.visit_for_statement_left(&it.left);
      child.visit_expression(&it.right);
      child.stmt_within_child_scope(&it.body);
    });
  }

  /// `visit_mut_switch_stmt` / `visit_mut_switch_case`.
  fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
    self.visit_expression(&it.discriminant);
    self.with_child(ScopeKind::Block, |child| {
      child.mark_node(ScopeNode::SwitchBody, it.span.start);
      for case in &it.cases {
        child.stmts(&case.consequent);
        if let Some(test) = &case.test {
          child.visit_expression(test);
        }
      }
    });
  }

  /// `visit_mut_catch_clause`.
  fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
    self.with_child(ScopeKind::Fn, |child| {
      child.ident_type = IdentType::Binding;
      if let Some(param) = &it.param {
        child.pat_with_ann(&param.pattern, param.type_annotation.as_deref());
      }
      child.ident_type = IdentType::Ref;
      child.mark_node(ScopeNode::Block, it.body.span.start);
      child.stmts(&it.body.body);
    });
  }

  fn visit_break_statement(&mut self, _: &BreakStatement<'a>) {}

  fn visit_continue_statement(&mut self, _: &ContinueStatement<'a>) {}

  fn visit_labeled_statement(&mut self, it: &LabeledStatement<'a>) {
    self.visit_statement(&it.body);
  }

  fn visit_function(&mut self, it: &Function<'a>, _: ScopeFlags) {
    // Reached only through paths not routed above; treat as an expression.
    self.fn_expr(it);
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    self.arrow(it);
  }

  fn visit_class(&mut self, it: &Class<'a>) {
    self.class_expr(it);
  }

  // ----- modules -----

  /// `visit_mut_import_decl`. Specifiers are bound by the hoister; this
  /// leaves `ident_type` at `Binding`, as SWC does.
  fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
    self.ident_type = IdentType::Binding;
    let old_in_type = self.in_type;
    self.in_type = it.import_kind.is_type();
    if let Some(specifiers) = &it.specifiers {
      for specifier in specifiers {
        let local = specifier.local();
        self.ident(local.name, local.span.start);
        if self.handle_types {
          self.current().types.insert(local.name);
        }
      }
    }
    self.in_type = old_in_type;
  }

  /// `visit_mut_named_export` without a source.
  fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
    if self.in_ts_module && !it.specifiers.is_empty() {
      self.ns.required = true;
    }
    for specifier in &it.specifiers {
      // `visit_mut_export_specifier` / `visit_mut_export_named_specifier`
      let old = self.ident_type;
      self.ident_type = IdentType::Ref;
      let orig = match &specifier.local {
        ModuleExportName::IdentifierReference(id) => Some((id.name, id.span.start)),
        ModuleExportName::IdentifierName(id) => Some((id.name, id.span.start)),
        ModuleExportName::StringLiteral(_) => None,
      };
      if let Some((sym, start)) = orig {
        self.ident(sym, start);
      }
      if specifier.exported.span() != specifier.local.span()
        && let ModuleExportName::IdentifierName(id) = &specifier.exported
      {
        self.ident(id.name, id.span.start);
      }
      if self.handle_types
        && let Some((sym, start)) = orig
      {
        self.try_resolving_as_type(sym, start);
      }
      self.ident_type = old;
    }
  }

  fn visit_export_from_declaration(&mut self, _: &ExportFromDeclaration<'a>) {}

  fn visit_export_all_declaration(&mut self, _: &ExportAllDeclaration<'a>) {}

  fn visit_export_declaration(&mut self, it: &ExportDeclaration<'a>) {
    self.visit_declaration(&it.declaration);
  }

  /// `visit_mut_export_default_decl` / `visit_mut_export_default_expr`.
  fn visit_export_default_declaration(&mut self, it: &ExportDefaultDeclaration<'a>) {
    match &it.declaration {
      ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
        if f.id.is_some() {
          self.with_child(ScopeKind::Fn, |child| child.function(f, &[]));
        } else {
          self.fn_expr(f);
        }
      },
      // Visited as a declaration, in the current scope.
      ExportDefaultDeclarationKind::ClassDeclaration(c) => self.class(c),
      ExportDefaultDeclarationKind::TSInterfaceDeclaration(decl) => {
        self.visit_ts_interface_declaration(decl);
      },
      kind => {
        let expr = kind.to_expression();
        self.visit_expression(expr);
        if self.handle_types
          && let Expression::Identifier(id) = expr
        {
          self.try_resolving_as_type(id.name, id.span.start);
        }
      },
    }
  }

  /// `visit_mut_ts_export_assignment`.
  fn visit_ts_export_assignment(&mut self, it: &TSExportAssignment<'a>) {
    self.visit_expression(&it.expression);
    if self.handle_types
      && let Some(id) = leftmost(&it.expression)
    {
      self.try_resolving_as_type(id.name, id.span.start);
    }
  }

  /// `TsNamespaceExportDecl` (typed): its name is visited with whatever
  /// `ident_type` is current.
  fn visit_ts_namespace_export_declaration(&mut self, it: &TSNamespaceExportDeclaration<'a>) {
    if self.handle_types {
      self.ident(it.id.name, it.id.span.start);
    }
  }

  // ----- JSX -----

  /// `visit_mut_jsx_element_name`.
  fn visit_jsx_element_name(&mut self, it: &JSXElementName<'a>) {
    match it {
      // Lowercase and dashed names never resolve.
      JSXElementName::Identifier(id) => {
        if !self.has_ctxt(id.span.start) {
          self.idents.insert(id.span.start, self.unresolved_ctxt);
        }
      },
      JSXElementName::ThisExpression(t) => {
        if !self.has_ctxt(t.span.start) {
          self.idents.insert(t.span.start, self.unresolved_ctxt);
        }
      },
      JSXElementName::IdentifierReference(id) => self.ident(id.name, id.span.start),
      JSXElementName::NamespacedName(_) => {},
      JSXElementName::MemberExpression(member) => self.visit_jsx_member_expression(member),
    }
  }

  fn visit_jsx_member_expression_object(&mut self, it: &JSXMemberExpressionObject<'a>) {
    match it {
      JSXMemberExpressionObject::IdentifierReference(id) => {
        self.ident(id.name, id.span.start);
      },
      JSXMemberExpressionObject::ThisExpression(t) => self.ident(Ident::from("this"), t.span.start),
      JSXMemberExpressionObject::MemberExpression(member) => {
        self.visit_jsx_member_expression(member);
      },
    }
  }

  fn visit_jsx_attribute_name(&mut self, _: &JSXAttributeName<'a>) {}

  // ----- TypeScript declarations -----

  /// `visit_mut_ts_type_alias_decl`.
  fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
    let old_in_type = self.in_type;
    self.in_type = true;
    self.modify(it.id.name, it.id.span.start, DeclKind::Type);
    if !self.handle_types {
      self.in_type = old_in_type;
      return;
    }
    self.with_child(ScopeKind::Fn, |child| {
      child.in_type = true;
      if let Some(type_params) = &it.type_parameters {
        child.visit_ts_type_parameter_declaration(type_params);
      }
      child.visit_ts_type(&it.type_annotation);
    });
    self.in_type = old_in_type;
  }

  /// `visit_mut_ts_interface_decl`.
  fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
    let old_in_type = self.in_type;
    let old_ident_type = self.ident_type;
    self.in_type = true;
    self.ident_type = IdentType::Ref;
    self.modify(it.id.name, it.id.span.start, DeclKind::Type);
    if self.handle_types {
      self.with_child(ScopeKind::Fn, |child| {
        child.in_type = true;
        child.in_erased_type = true;
        if let Some(type_params) = &it.type_parameters {
          child.visit_ts_type_parameter_declaration(type_params);
        }
        for heritage in &it.extends {
          child.expr_with_type_args(&heritage.type_name, heritage.type_arguments.as_deref());
        }
        for sig in &it.body.body {
          child.visit_ts_signature(sig);
        }
      });
    }
    self.in_type = old_in_type;
    self.ident_type = old_ident_type;
  }

  /// `visit_mut_ts_enum_decl`.
  fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
    self.modify(it.id.name, it.id.span.start, DeclKind::Lexical);
    let unresolved_mark = self.unresolved_mark;
    self.with_child(ScopeKind::Block, |child| {
      // Enum members share the unresolved context.
      let scope = child.current();
      scope.fixed = Some(unresolved_mark);
      for member in &it.body.members {
        let name = match &member.id {
          TSEnumMemberName::Identifier(id) => Some(id.name),
          TSEnumMemberName::String(s) | TSEnumMemberName::ComputedString(s) => {
            s.value.as_str().map(Ident::from)
          },
          TSEnumMemberName::ComputedTemplateString(t) => t
            .quasis
            .first()
            .and_then(|q| q.value.cooked)
            .and_then(|cooked| cooked.as_str())
            .map(Ident::from),
        };
        if let Some(name) = name {
          scope.symbols.insert(name, DeclKind::Lexical);
        }
      }
      for member in &it.body.members {
        if let Some(init) = &member.initializer {
          child.visit_expression(init);
        }
      }
    });
  }

  /// `visit_mut_ts_module_decl` for `declare module "name"`.
  fn visit_ts_external_module_declaration(&mut self, it: &TSExternalModuleDeclaration<'a>) {
    self.ns.required = true;
    self.with_child(ScopeKind::Block, |child| {
      child.in_ts_module = true;
      if let Some(body) = &it.body {
        child.module_items(&body.body);
      }
    });
  }

  /// `visit_mut_ts_module_decl` for `declare global`: SWC names it `global`.
  fn visit_ts_global_declaration(&mut self, it: &TSGlobalDeclaration<'a>) {
    let start = it.global_span.start;
    self.modify(Ident::from("global"), start, DeclKind::Lexical);
    // Interned like any identifier-named module, but not an owner.
    self.register_namespace("global", start);
    self.with_child(ScopeKind::Block, |child| {
      child.in_ts_module = true;
      child.module_items(&it.body.body);
    });
  }

  fn visit_ts_namespace_declaration(&mut self, it: &TSNamespaceDeclaration<'a>) {
    self.ts_namespace(it);
  }

  /// `visit_mut_ts_import_equals_decl`.
  fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
    self.modify(it.id.name, it.id.span.start, DeclKind::Lexical);
    self.ns.has_aliases = true;
    // The nearest enclosing scope (not the alias's own) that declares the
    // name as a value: where a value use falls back to when the alias has no
    // value meaning. Unresolved is implicit.
    let parent = (0..self.scopes.len().saturating_sub(1))
      .rev()
      .find(|&index| self.scopes[index].symbols.contains_key(&it.id.name));
    if let Some(index) = parent {
      let fallback = self.scope_ctxt(index);
      let ctxt = self
        .idents
        .get(&it.id.span.start)
        .copied()
        .unwrap_or_default();
      self
        .ns
        .alias_fallbacks
        .insert((it.id.name.as_str().into(), ctxt), fallback);
    }
    match &it.module_reference {
      TSModuleReference::ExternalModuleReference(_) => {},
      TSModuleReference::IdentifierReference(id) => self.ident(id.name, id.span.start),
      TSModuleReference::QualifiedName(q) => {
        self.ident_type = IdentType::Ref;
        self.entity_name(&q.left);
      },
    }
  }

  // ----- TypeScript types -----

  /// `visit_mut_ts_type_ann` (`typed_ref_init`).
  fn visit_ts_type_annotation(&mut self, it: &TSTypeAnnotation<'a>) {
    if !self.handle_types {
      return;
    }
    let in_type = self.in_type;
    let ident_type = self.ident_type;
    self.ident_type = IdentType::Ref;
    self.in_type = true;
    self.visit_ts_type(&it.type_annotation);
    self.ident_type = ident_type;
    self.in_type = in_type;
  }

  /// `visit_mut_ts_type`.
  fn visit_ts_type(&mut self, it: &TSType<'a>) {
    if !self.handle_types {
      return;
    }
    let in_type = std::mem::replace(&mut self.in_type, true);
    let ident_type = std::mem::replace(&mut self.ident_type, IdentType::Ref);
    let in_erased_type = std::mem::replace(&mut self.in_erased_type, true);
    match it {
      // `TsTupleElement` skips its label.
      TSType::TSNamedTupleMember(member) => self.visit_ts_tuple_element(&member.element_type),
      _ => walk::walk_ts_type(self, it),
    }
    self.in_erased_type = in_erased_type;
    self.ident_type = ident_type;
    self.in_type = in_type;
  }

  /// `visit_mut_ts_type_param_instantiation` (`typed_ref_init`).
  fn visit_ts_type_parameter_instantiation(&mut self, it: &TSTypeParameterInstantiation<'a>) {
    if !self.handle_types {
      return;
    }
    let in_type = self.in_type;
    let ident_type = self.ident_type;
    self.ident_type = IdentType::Ref;
    self.in_type = true;
    for param in &it.params {
      self.visit_ts_type(param);
    }
    self.ident_type = ident_type;
    self.in_type = in_type;
  }

  /// `visit_mut_ts_type_param_decl` (`typed_decl`) and
  /// `visit_mut_ts_type_params`: all names first.
  fn visit_ts_type_parameter_declaration(&mut self, it: &TSTypeParameterDeclaration<'a>) {
    if !self.handle_types {
      return;
    }
    let in_type = self.in_type;
    self.ident_type = IdentType::Binding;
    self.in_type = true;
    for param in &it.params {
      self.ident(param.name.name, param.name.span.start);
    }
    for param in &it.params {
      self.type_param(param);
    }
    self.in_type = in_type;
  }

  fn visit_ts_type_parameter(&mut self, it: &TSTypeParameter<'a>) {
    self.type_param(it);
  }

  /// `TsTypeRef` (`typed_ref`): the entity name, then type arguments.
  fn visit_ts_type_reference(&mut self, it: &TSTypeReference<'a>) {
    let in_type = self.in_type;
    let ident_type = self.ident_type;
    self.in_type = true;
    self.entity_name(&it.type_name);
    if let Some(type_args) = &it.type_arguments {
      self.visit_ts_type_parameter_instantiation(type_args);
    }
    self.ident_type = ident_type;
    self.in_type = in_type;
  }

  /// `TsTypeQuery` (`typed_ref`) / `visit_mut_ts_type_query_expr`.
  fn visit_ts_type_query(&mut self, it: &TSTypeQuery<'a>) {
    let in_type = self.in_type;
    let ident_type = self.ident_type;
    self.in_type = true;
    {
      let in_type = std::mem::replace(&mut self.in_type, false);
      let ident_type = std::mem::replace(&mut self.ident_type, IdentType::Ref);
      match &it.expr_name {
        TSTypeQueryExprName::TSImportType(import) => self.visit_ts_import_type(import),
        name => self.entity_name(name.to_ts_type_name()),
      }
      self.ident_type = ident_type;
      self.in_type = in_type;
    }
    if let Some(type_args) = &it.type_arguments {
      self.visit_ts_type_parameter_instantiation(type_args);
    }
    self.ident_type = ident_type;
    self.in_type = in_type;
  }

  /// `visit_mut_ts_import_type`: only the type arguments.
  fn visit_ts_import_type(&mut self, it: &TSImportType<'a>) {
    if !self.handle_types {
      return;
    }
    if let Some(type_args) = &it.type_arguments {
      self.visit_ts_type_parameter_instantiation(type_args);
    }
  }

  /// `visit_mut_ts_fn_type`.
  fn visit_ts_function_type(&mut self, it: &TSFunctionType<'a>) {
    if !self.handle_types {
      return;
    }
    self.signature(
      it.type_parameters.as_deref(),
      it.this_param.as_deref(),
      &it.params,
      Some(&it.return_type),
    );
  }

  /// `visit_mut_ts_constructor_type`.
  fn visit_ts_constructor_type(&mut self, it: &TSConstructorType<'a>) {
    if !self.handle_types {
      return;
    }
    self.signature(
      it.type_parameters.as_deref(),
      None,
      &it.params,
      Some(&it.return_type),
    );
  }

  fn visit_ts_signature(&mut self, it: &TSSignature<'a>) {
    match it {
      TSSignature::TSIndexSignature(sig) => self.index_signature(sig),
      // `visit_mut_ts_property_signature`
      TSSignature::TSPropertySignature(sig) => {
        if !self.handle_types {
          return;
        }
        if sig.computed {
          self.ts_computed_key(&sig.key);
        }
        self.with_child(ScopeKind::Fn, |child| {
          child.in_type = true;
          if let Some(ann) = &sig.type_annotation {
            child.visit_ts_type_annotation(ann);
          }
        });
      },
      // `visit_mut_ts_call_signature_decl`
      TSSignature::TSCallSignatureDeclaration(sig) => {
        if !self.handle_types {
          return;
        }
        self.signature(
          sig.type_parameters.as_deref(),
          sig.this_param.as_deref(),
          &sig.params,
          sig.return_type.as_deref(),
        );
      },
      // `visit_mut_ts_construct_signature_decl`
      TSSignature::TSConstructSignatureDeclaration(sig) => {
        if !self.handle_types {
          return;
        }
        self.signature(
          sig.type_parameters.as_deref(),
          None,
          &sig.params,
          sig.return_type.as_deref(),
        );
      },
      TSSignature::TSMethodSignature(sig) => match sig.kind {
        // `visit_mut_ts_method_signature`
        TSMethodSignatureKind::Method => {
          if !self.handle_types {
            return;
          }
          if sig.computed {
            self.ts_computed_key(&sig.key);
          }
          self.signature(
            sig.type_parameters.as_deref(),
            sig.this_param.as_deref(),
            &sig.params,
            sig.return_type.as_deref(),
          );
        },
        // `visit_mut_ts_getter_signature`
        TSMethodSignatureKind::Get => {
          if sig.computed {
            self.ts_computed_key(&sig.key);
          }
          if let Some(ann) = &sig.return_type {
            self.visit_ts_type_annotation(ann);
          }
        },
        // `visit_mut_ts_setter_signature`
        TSMethodSignatureKind::Set => {
          if !self.handle_types {
            return;
          }
          if sig.computed {
            self.ts_computed_key(&sig.key);
          }
          self.with_child(ScopeKind::Fn, |child| {
            child.signature_params(sig.this_param.as_deref(), &sig.params);
          });
        },
      },
    }
  }

  /// `visit_mut_ts_mapped_type`: the key binds in the current scope.
  fn visit_ts_mapped_type(&mut self, it: &TSMappedType<'a>) {
    if !self.handle_types {
      return;
    }
    self.ident_type = IdentType::Binding;
    // `visit_mut_ts_type_param` on `[key in constraint]`.
    self.ident(it.key.name, it.key.span.start);
    {
      let ident_type = self.ident_type;
      self.visit_ts_type(&it.constraint);
      self.ident_type = ident_type;
    }
    self.ident_type = IdentType::Ref;
    if let Some(name_type) = &it.name_type {
      self.visit_ts_type(name_type);
    }
    self.ident_type = IdentType::Ref;
    if let Some(ty) = &it.type_annotation {
      self.visit_ts_type(ty);
    }
  }

  /// `visit_mut_ts_infer_type`: the name is visited as a reference.
  fn visit_ts_infer_type(&mut self, it: &TSInferType<'a>) {
    if !self.handle_types {
      return;
    }
    // `infer` names have no scope of their own: the namespace pass collects
    // erased owners itself.
    self.ns.collect_type_scopes = true;
    let in_type = std::mem::replace(&mut self.in_type, true);
    let ident_type = self.ident_type;
    self.type_param(&it.type_parameter);
    self.ident_type = ident_type;
    self.in_type = in_type;
  }

  /// `TsTypePredicate` (typed) / `visit_mut_ts_this_type_or_ident`.
  fn visit_ts_type_predicate(&mut self, it: &TSTypePredicate<'a>) {
    if !self.handle_types {
      return;
    }
    if let TSTypePredicateName::Identifier(id) = &it.parameter_name {
      let in_type = std::mem::replace(&mut self.in_type, false);
      let ident_type = std::mem::replace(&mut self.ident_type, IdentType::Ref);
      self.ident(id.name, id.span.start);
      self.ident_type = ident_type;
      self.in_type = in_type;
    }
    if let Some(ann) = &it.type_annotation {
      self.visit_ts_type_annotation(ann);
    }
  }

  /// `visit_mut_ts_tuple_element`.
  fn visit_ts_tuple_element(&mut self, it: &TSTupleElement<'a>) {
    if !self.handle_types {
      return;
    }
    self.ident_type = IdentType::Ref;
    walk::walk_ts_tuple_element(self, it);
  }

  fn visit_ts_this_parameter(&mut self, it: &TSThisParameter<'a>) {
    if let Some(ann) = &it.type_annotation {
      self.visit_ts_type_annotation(ann);
    }
  }

  // ----- TypeScript expressions -----

  /// `visit_mut_ts_as_expr`: the type first.
  fn visit_ts_as_expression(&mut self, it: &TSAsExpression<'a>) {
    if self.handle_types && !Self::is_const_type(&it.type_annotation) {
      self.visit_ts_type(&it.type_annotation);
    }
    self.visit_expression(&it.expression);
  }

  /// `visit_mut_ts_satisfies_expr`.
  fn visit_ts_satisfies_expression(&mut self, it: &TSSatisfiesExpression<'a>) {
    if self.handle_types {
      self.visit_ts_type(&it.type_annotation);
    }
    self.visit_expression(&it.expression);
  }

  /// `visit_mut_ts_type_assertion`.
  fn visit_ts_type_assertion(&mut self, it: &TSTypeAssertion<'a>) {
    if self.handle_types && !Self::is_const_type(&it.type_annotation) {
      self.visit_ts_type(&it.type_annotation);
    }
    self.visit_expression(&it.expression);
  }

  fn visit_ts_class_implements(&mut self, it: &TSClassImplements<'a>) {
    self.expr_with_type_args(&it.expression, it.type_arguments.as_deref());
  }

  fn visit_ts_interface_heritage(&mut self, it: &TSInterfaceHeritage<'a>) {
    self.expr_with_type_args(&it.type_name, it.type_arguments.as_deref());
  }
}

/// `leftmost` in `visit_mut_ts_export_assignment`.
fn leftmost<'b, 'a>(expr: &'b Expression<'a>) -> Option<&'b IdentifierReference<'a>> {
  match expr {
    Expression::Identifier(id) => Some(id),
    Expression::StaticMemberExpression(m) => leftmost(&m.object),
    Expression::ComputedMemberExpression(m) => leftmost(&m.object),
    Expression::PrivateFieldExpression(m) => leftmost(&m.object),
    Expression::ParenthesizedExpression(p) => leftmost(&p.expression),
    _ => None,
  }
}
