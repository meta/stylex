//! Binding identity.
//!
//! [`Bindings`] assigns plain contexts ([`Ctxt`]) with the semantics of SWC's
//! `resolver(unresolved_mark, top_level_mark, typescript)` as the root runs it
//! (always on a `Module`, so always strict), computed from the oxc AST. It
//! uses no SWC type: [`Ctxt::UNRESOLVED`] and [`Ctxt::TOP_LEVEL`] stand for
//! the two marks' contexts, and every other scope gets a fresh number.
//!
//! [`Binder`] is the adapter for today's lowering: the same partition as
//! SWC `SyntaxContext`s (one fresh mark per context), built inside the
//! caller's `GLOBALS`.
//!
//! Equivalence, not equality, is the contract: two IR identifiers (or scoped
//! nodes) share a context under this binder exactly when they do under SWC's
//! resolver. Unresolved references get `unresolved_mark`'s context, top-level
//! bindings `top_level_mark`'s, and identifiers SWC leaves alone (labels,
//! enum member names, signature keys) stay `SyntaxContext::empty()`.
//!
//! The binder replays SWC's scope rules over the oxc AST instead of mapping
//! `oxc_semantic` symbols, because SWC's scopes differ from the language's
//! (and from `oxc_semantic`'s) in ways contexts expose:
//!
//! - a named function expression has an extra scope for its name, and a class
//!   (declaration or expression) a scope for its body;
//! - a catch clause is one scope for its parameter and body, and the hoister's
//!   catch rules move some `var`s and parameters to the enclosing scope;
//! - object literals, `switch` bodies and each `for` head and body are scopes;
//!   a `switch` hoists case by case, and visits each case's body before its
//!   test;
//! - TypeScript types are looked up in a separate namespace first, interfaces,
//!   type aliases and signatures get their own scopes, mapped-type keys bind in
//!   the enclosing scope and `infer` names are references;
//! - enum members resolve to the unresolved context;
//! - `import x = ...` binds only when reached, not hoisted.
//!
//! SWC's resolver ends with a TypeScript namespace pass when its lexical walk
//! found merged namespaces, string-named modules, exports by specifier inside
//! a namespace, or `import x = ...` aliases next to namespaces. The binder
//! collects the same facts and runs the same pass (`namespace`) on the oxc
//! AST, over a declaration graph it builds from that AST (`ts_bindings`), so
//! the contexts are final when `Bindings::new` returns.
//!
//! # Hooks for the lowering
//!
//! Build the binder from the parsed `Program` (no `oxc_semantic` pass is
//! needed) and create the `Lowerer` with `Lowerer::with_binder`. Then:
//!
//! | IR field | oxc node | call |
//! | --- | --- | --- |
//! | `Ident.ctxt` of a declared name (patterns, params, function, class, import, enum, namespace, interface, type alias, type parameter, mapped-type key, `infer` name) | `BindingIdentifier` | `binding` |
//! | `Ident.ctxt` of a reference (expressions, assignment targets, shorthand values, export locals, JSX component names and member objects, type names, `typeof` names, `import x = A.B`) | `IdentifierReference` | `reference` |
//! | `Ident.ctxt` of a JSX element name | `JSXIdentifier`, `ThisExpression` | `name(span)` |
//! | `Ident.ctxt` of `this` as a JSX member object or type name | `ThisExpression` | `name(span)` |
//! | `exported` of `export { a as b }` (only when it differs from `local`) | `IdentifierName` | `name(span)` |
//! | `TsThisTypeOrIdent::Ident` (`x is T`) | `TSTypePredicateName::Identifier` | `name(span)` |
//! | `TsNamespaceExportDecl.id` | `TSNamespaceExportDeclaration.id` | `name(span)` |
//! | `TsIndexSignature` parameter `Ident` | `TSIndexSignatureName` | `name(span)` |
//! | `this` parameter `Ident` of a type signature (function type, call or method signature, setter) | `TSThisParameter.this_span` | `name(this_span)` |
//! | `TsModuleName::Ident("global")` | `TSGlobalDeclaration.global_span` | `name(global_span)` |
//! | `BlockStmt.ctxt` (block, catch body, loop body) | `BlockStatement` | `block` |
//! | `StaticBlock.body.ctxt` | `StaticBlock` | `static_block` |
//! | `Function.ctxt`, `Constructor.ctxt` | `Function` | `function` |
//! | `ArrowExpr.ctxt` | `ArrowFunctionExpression` | `arrow` |
//! | `SwitchStmt.body_ctxt` | `SwitchStatement` | `switch_body` |
//!
//! Everything else stays empty (`Ctxt::EMPTY`, `SyntaxContext::empty()`), as SWC leaves it: labels,
//! enum member names, `imported` names, non-computed signature keys, import
//! type qualifiers, tuple labels, a `Function`'s own `TsThisParam`, and the
//! `ctxt` of `Class`, `PrivateProp`, `VarDecl`, `CallExpr`, `NewExpr`,
//! `OptCall` and `TaggedTpl`. A function body (`FunctionBody`) has no context:
//! its statements are in the function's scope. Never call `name` for a
//! shorthand property key or an `imported`/`exported` name equal to its local:
//! SWC has no identifier there, and the span start belongs to the local.

use oxc_ast::ast::{
  ArrowFunctionExpression, BindingIdentifier, BlockStatement, Function, IdentifierReference,
  Program, StaticBlock, SwitchStatement,
};
use rustc_hash::FxHashMap;
use swc_core::common::{Mark, SyntaxContext};
use swc_core::ecma::ast as ir;

pub use crate::ctxt::{Ctxt, CtxtCounter};

mod hoister;
mod namespace;
mod resolver;
mod ts_bindings;

/// A node whose IR form carries a scope context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ScopeNode {
  /// `BlockStmt.ctxt` for a `BlockStatement` (including catch and loop bodies).
  Block,
  /// `Function.ctxt`, or `Constructor.ctxt` for a constructor.
  Function,
  /// `ArrowExpr.ctxt`.
  Arrow,
  /// `SwitchStmt.body_ctxt`.
  SwitchBody,
  /// `BlockStmt.ctxt` of `StaticBlock.body`.
  StaticBlock,
}

/// Contexts for every identifier and scoped node of one program, as plain
/// numbers (no SWC types). Identifiers are keyed by their oxc span start.
pub struct Bindings {
  idents: FxHashMap<u32, Ctxt>,
  scopes: FxHashMap<(ScopeNode, u32), Ctxt>,
  counter: CtxtCounter,
  namespace_pass: bool,
}

impl Bindings {
  /// Binds `program`, TypeScript namespace pass included. `typescript` is
  /// the resolver's flag: true for TypeScript syntax.
  pub fn new(program: &Program<'_>, typescript: bool) -> Self {
    Self::bind(program, typescript, true)
  }

  /// `new` without SWC's TypeScript namespace pass, to show what the pass
  /// changes. Not part of the API (the binder tests).
  #[doc(hidden)]
  pub fn without_namespace_pass(program: &Program<'_>, typescript: bool) -> Self {
    Self::bind(program, typescript, false)
  }

  fn bind(program: &Program<'_>, typescript: bool, namespace_pass: bool) -> Self {
    let out = resolver::resolve(program, typescript);
    let mut idents = out.idents;
    let needed = out.namespace_lookup.is_some();
    if let Some(facts) = out.namespace_lookup.filter(|_| namespace_pass) {
      namespace::resolve(program, &mut idents, facts);
    }
    Self {
      idents,
      scopes: out.scopes,
      counter: out.counter,
      namespace_pass: needed,
    }
  }

  /// Whether SWC's resolver would run its TypeScript namespace pass on this
  /// program (merged namespaces, string-named modules, exports by specifier
  /// inside a namespace, or `import x = ...` next to a namespace).
  pub fn namespace_pass(&self) -> bool {
    self.namespace_pass
  }

  /// Context for a declared name.
  #[inline]
  pub fn binding(&self, ident: &BindingIdentifier<'_>) -> Ctxt {
    self.name(ident.span)
  }

  /// Context for a referenced name.
  #[inline]
  pub fn reference(&self, ident: &IdentifierReference<'_>) -> Ctxt {
    self.name(ident.span)
  }

  /// Context of the identifier at `span` (only the start is used): the IR
  /// identifiers lowered from nodes that are not a `BindingIdentifier` or
  /// `IdentifierReference` (see the table in the module docs). Anything never
  /// recorded is `Ctxt::EMPTY`, as SWC leaves it.
  #[inline]
  pub fn name(&self, span: oxc_span::Span) -> Ctxt {
    self.idents.get(&span.start).copied().unwrap_or_default()
  }

  /// `BlockStmt.ctxt` for a block statement (also catch and loop bodies).
  #[inline]
  pub fn block(&self, block: &BlockStatement<'_>) -> Ctxt {
    self.scope(ScopeNode::Block, block.span)
  }

  /// `Function.ctxt`, or `Constructor.ctxt` for a constructor's value.
  #[inline]
  pub fn function(&self, function: &Function<'_>) -> Ctxt {
    self.scope(ScopeNode::Function, function.span)
  }

  /// `ArrowExpr.ctxt`.
  #[inline]
  pub fn arrow(&self, arrow: &ArrowFunctionExpression<'_>) -> Ctxt {
    self.scope(ScopeNode::Arrow, arrow.span)
  }

  /// `SwitchStmt.body_ctxt`.
  #[inline]
  pub fn switch_body(&self, switch: &SwitchStatement<'_>) -> Ctxt {
    self.scope(ScopeNode::SwitchBody, switch.span)
  }

  /// `BlockStmt.ctxt` of the IR `StaticBlock.body`.
  #[inline]
  pub fn static_block(&self, block: &StaticBlock<'_>) -> Ctxt {
    self.scope(ScopeNode::StaticBlock, block.span)
  }

  /// A counter for contexts no binding here uses (generated identifiers
  /// that need their own context).
  pub fn fresh_counter(&self) -> CtxtCounter {
    self.counter.clone()
  }

  /// Every identifier context, by span start.
  pub fn idents(&self) -> impl Iterator<Item = (u32, Ctxt)> + '_ {
    self.idents.iter().map(|(start, ctxt)| (*start, *ctxt))
  }

  #[inline]
  fn scope(&self, node: ScopeNode, span: oxc_span::Span) -> Ctxt {
    self
      .scopes
      .get(&(node, span.start))
      .copied()
      .unwrap_or_default()
  }
}

/// [`Bindings`] as SWC `SyntaxContext`s, for the lowering: `Ctxt::EMPTY` is
/// `SyntaxContext::empty()`, the unresolved and top-level contexts are the
/// marks' contexts, and every other context gets its own fresh mark (a child
/// of the top-level mark, as SWC's resolver makes them). Same partition.
pub struct Binder {
  bindings: Bindings,
  contexts: Vec<SyntaxContext>,
}

impl Binder {
  /// Binds `program`. `typescript` is the resolver's flag: true for
  /// TypeScript syntax. Call inside the `GLOBALS` that owns both marks.
  pub fn new(
    program: &Program<'_>,
    unresolved_mark: Mark,
    top_level_mark: Mark,
    typescript: bool,
  ) -> Self {
    Self::from_bindings(
      Bindings::new(program, typescript),
      unresolved_mark,
      top_level_mark,
    )
  }

  /// The adapter for bindings already computed. Call inside the `GLOBALS`
  /// that owns both marks.
  pub fn from_bindings(bindings: Bindings, unresolved_mark: Mark, top_level_mark: Mark) -> Self {
    assert_ne!(unresolved_mark, Mark::root());
    let end = bindings.counter.end() as usize;
    let mut contexts = Vec::with_capacity(end);
    contexts.push(SyntaxContext::empty());
    contexts.push(SyntaxContext::empty().apply_mark(unresolved_mark));
    contexts.push(SyntaxContext::empty().apply_mark(top_level_mark));
    for _ in Ctxt::FIRST_FRESH as usize..end {
      contexts.push(SyntaxContext::empty().apply_mark(Mark::fresh(top_level_mark)));
    }
    Self { bindings, contexts }
  }

  /// The plain contexts.
  pub fn bindings(&self) -> &Bindings {
    &self.bindings
  }

  #[inline]
  fn swc(&self, ctxt: Ctxt) -> SyntaxContext {
    self.contexts[ctxt.0 as usize]
  }

  /// Context for a declared name.
  #[inline]
  pub fn binding(&self, ident: &BindingIdentifier<'_>) -> SyntaxContext {
    self.swc(self.bindings.binding(ident))
  }

  /// Context for a referenced name.
  #[inline]
  pub fn reference(&self, ident: &IdentifierReference<'_>) -> SyntaxContext {
    self.swc(self.bindings.reference(ident))
  }

  /// See [`Bindings::name`].
  #[inline]
  pub fn name(&self, span: oxc_span::Span) -> SyntaxContext {
    self.swc(self.bindings.name(span))
  }

  /// `BlockStmt.ctxt` for a block statement (also catch and loop bodies).
  #[inline]
  pub fn block(&self, block: &BlockStatement<'_>) -> SyntaxContext {
    self.swc(self.bindings.block(block))
  }

  /// `Function.ctxt`, or `Constructor.ctxt` when `function` is a constructor's
  /// value.
  #[inline]
  pub fn function(&self, function: &Function<'_>) -> SyntaxContext {
    self.swc(self.bindings.function(function))
  }

  /// `ArrowExpr.ctxt`.
  #[inline]
  pub fn arrow(&self, arrow: &ArrowFunctionExpression<'_>) -> SyntaxContext {
    self.swc(self.bindings.arrow(arrow))
  }

  /// `SwitchStmt.body_ctxt`.
  #[inline]
  pub fn switch_body(&self, switch: &SwitchStatement<'_>) -> SyntaxContext {
    self.swc(self.bindings.switch_body(switch))
  }

  /// `BlockStmt.ctxt` of the IR `StaticBlock.body`.
  #[inline]
  pub fn static_block(&self, block: &StaticBlock<'_>) -> SyntaxContext {
    self.swc(self.bindings.static_block(block))
  }

  /// `unresolved_mark`'s context.
  #[inline]
  pub fn unresolved(&self) -> SyntaxContext {
    self.contexts[Ctxt::UNRESOLVED.0 as usize]
  }

  /// `top_level_mark`'s context.
  #[inline]
  pub fn top_level(&self) -> SyntaxContext {
    self.contexts[Ctxt::TOP_LEVEL.0 as usize]
  }

  /// Always false: the namespace pass runs on the oxc AST when the binder is
  /// built. Kept for callers of the earlier API.
  #[inline]
  pub fn needs_namespace_lookup(&self) -> bool {
    false
  }

  /// Does nothing: the namespace pass already ran (see
  /// `needs_namespace_lookup`). Kept for callers of the earlier API.
  pub fn complete_namespaces(&mut self, _module: &mut ir::Module, _base: u32) {}
}

/// Writes the contexts `bindings` holds into `program`'s semantic-id cells,
/// where the core reads them: `reference_id` of a reference, `symbol_id` of a
/// binding, `scope_id` of a function, arrow or block (each as the context's
/// number; an empty context leaves the cell empty).
pub fn write_contexts(program: &Program<'_>, bindings: &Bindings) {
  use oxc_ast_visit::{Visit, walk};
  use oxc_syntax::{reference::ReferenceId, scope::ScopeFlags, scope::ScopeId, symbol::SymbolId};

  struct Writer<'b>(&'b Bindings);

  fn scope(ctxt: Ctxt) -> Option<ScopeId> {
    (!ctxt.is_empty()).then(|| ScopeId::new(ctxt.0 as usize))
  }

  impl<'a> Visit<'a> for Writer<'_> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
      let ctxt = self.0.reference(it);
      it.reference_id
        .set((!ctxt.is_empty()).then(|| ReferenceId::new(ctxt.0 as usize)));
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
      let ctxt = self.0.binding(it);
      it.symbol_id
        .set((!ctxt.is_empty()).then(|| SymbolId::new(ctxt.0 as usize)));
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
      it.scope_id.set(scope(self.0.arrow(it)));
      walk::walk_arrow_function_expression(self, it);
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
      it.scope_id.set(scope(self.0.function(it)));
      walk::walk_function(self, it, flags);
    }

    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
      it.scope_id.set(scope(self.0.block(it)));
      walk::walk_block_statement(self, it);
    }
  }

  Writer(bindings).visit_program(program);
}
