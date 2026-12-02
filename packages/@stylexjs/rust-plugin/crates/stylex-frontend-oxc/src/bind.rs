//! Binding identity for the IR (stage A2).
//!
//! Assigns `SyntaxContext`s with the semantics of SWC's
//! `resolver(unresolved_mark, top_level_mark, typescript)` as the root runs it
//! (always on a `Module`, so always strict), computed from the oxc AST while
//! its arena is alive and read by the lowering as it creates each node. Must
//! be built inside the caller's `GLOBALS`.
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
//! collects the same facts and runs the same pass (`namespace`) on the
//! lowered module: see `Binder::complete_namespaces`.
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
//! When `needs_namespace_lookup` is true, call `complete_namespaces` on the
//! lowered module: it changes the contexts of some identifiers in the module
//! and in the binder.
//!
//! Everything else stays `SyntaxContext::empty()`, as SWC leaves it: labels,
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

mod hoister;
mod namespace;
mod resolver;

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

/// Contexts for every identifier and scoped node of one program.
pub struct Binder {
  /// Keyed by the identifier's oxc span start.
  idents: FxHashMap<u32, SyntaxContext>,
  /// Keyed by node kind and oxc span start.
  scopes: FxHashMap<(ScopeNode, u32), SyntaxContext>,
  unresolved: SyntaxContext,
  top_level: SyntaxContext,
  /// Facts for SWC's namespace pass, while it has not run.
  namespace_lookup: Option<resolver::NamespaceLookupFacts>,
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
    let out = resolver::resolve(program, unresolved_mark, top_level_mark, typescript);
    Self {
      idents: out.idents,
      scopes: out.scopes,
      unresolved: SyntaxContext::empty().apply_mark(unresolved_mark),
      top_level: SyntaxContext::empty().apply_mark(top_level_mark),
      namespace_lookup: out.namespace_lookup,
    }
  }

  /// Context for a declared name.
  #[inline]
  pub fn binding(&self, ident: &BindingIdentifier<'_>) -> SyntaxContext {
    self.name(ident.span)
  }

  /// Context for a referenced name.
  #[inline]
  pub fn reference(&self, ident: &IdentifierReference<'_>) -> SyntaxContext {
    self.name(ident.span)
  }

  /// Context for an IR identifier lowered from a node that is not a
  /// `BindingIdentifier` or `IdentifierReference`, by that node's span (only
  /// the start is used):
  ///
  /// - `JSXIdentifier` and `ThisExpression` used as a JSX element name or JSX
  ///   member object (`<div>`, `<this.x>`);
  /// - `ThisExpression` as a `TSTypeName` (`typeof this.x`);
  /// - the `IdentifierName` of `ExportSpecifier.exported` when it differs from
  ///   `local` (`export { a as b }`);
  /// - `TSTypePredicateName::Identifier` (`x is T`);
  /// - `TSNamespaceExportDeclaration.id` (`export as namespace X`);
  /// - `TSIndexSignatureName` (`[key: string]: T`);
  /// - `TSThisParameter.this_span` in type signatures (`(this: T) => U`);
  /// - `TSGlobalDeclaration.global_span` (`declare global`).
  ///
  /// Anything never recorded is `SyntaxContext::empty()`, as SWC leaves it.
  #[inline]
  pub fn name(&self, span: oxc_span::Span) -> SyntaxContext {
    self
      .idents
      .get(&span.start)
      .copied()
      .unwrap_or_else(SyntaxContext::empty)
  }

  /// `BlockStmt.ctxt` for a block statement (also catch and loop bodies).
  #[inline]
  pub fn block(&self, block: &BlockStatement<'_>) -> SyntaxContext {
    self.scope(ScopeNode::Block, block.span)
  }

  /// `Function.ctxt`, or `Constructor.ctxt` when `function` is a constructor's
  /// value.
  #[inline]
  pub fn function(&self, function: &Function<'_>) -> SyntaxContext {
    self.scope(ScopeNode::Function, function.span)
  }

  /// `ArrowExpr.ctxt`.
  #[inline]
  pub fn arrow(&self, arrow: &ArrowFunctionExpression<'_>) -> SyntaxContext {
    self.scope(ScopeNode::Arrow, arrow.span)
  }

  /// `SwitchStmt.body_ctxt`.
  #[inline]
  pub fn switch_body(&self, switch: &SwitchStatement<'_>) -> SyntaxContext {
    self.scope(ScopeNode::SwitchBody, switch.span)
  }

  /// `BlockStmt.ctxt` of the IR `StaticBlock.body`.
  #[inline]
  pub fn static_block(&self, block: &StaticBlock<'_>) -> SyntaxContext {
    self.scope(ScopeNode::StaticBlock, block.span)
  }

  /// `unresolved_mark`'s context.
  #[inline]
  pub fn unresolved(&self) -> SyntaxContext {
    self.unresolved
  }

  /// `top_level_mark`'s context.
  #[inline]
  pub fn top_level(&self) -> SyntaxContext {
    self.top_level
  }

  /// True when SWC's resolver would run its TypeScript namespace pass
  /// (merged namespaces, string-named modules, exports by specifier inside a
  /// namespace, or `import x = ...` next to a namespace) and it has not run
  /// yet. Then the contexts are final only after `complete_namespaces`.
  #[inline]
  pub fn needs_namespace_lookup(&self) -> bool {
    self.namespace_lookup.is_some()
  }

  /// Runs SWC's TypeScript namespace pass on `module`, the IR lowered with
  /// this binder (`base` is its file's `start_pos`), when
  /// `needs_namespace_lookup` is true; else does nothing. The contexts it
  /// changes are changed in the binder too. Call inside the binder's
  /// `GLOBALS`.
  pub fn complete_namespaces(&mut self, module: &mut ir::Module, base: u32) {
    let Some(facts) = self.namespace_lookup.take() else {
      return;
    };
    for (lo, ctxt) in namespace::resolve(module, self.unresolved, facts) {
      self.idents.insert(lo - base, ctxt);
    }
  }

  #[inline]
  fn scope(&self, node: ScopeNode, span: oxc_span::Span) -> SyntaxContext {
    self
      .scopes
      .get(&(node, span.start))
      .copied()
      .unwrap_or_else(SyntaxContext::empty)
  }
}
