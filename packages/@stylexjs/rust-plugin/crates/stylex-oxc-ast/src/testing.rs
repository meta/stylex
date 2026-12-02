//! Test helpers: a leaked arena, fixtures parsed with oxc, and a binder.
//!
//! Tests leak one arena each so parsed nodes are `'static` and can be handed
//! around like the owned SWC nodes the tests were written against.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
  ArrowFunctionExpression, BindingIdentifier, Expression, Function, IdentifierReference, Program,
  Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::{ParseOptions, Parser};
use oxc_semantic::{Scoping, SemanticBuilder};
use oxc_span::SourceType;
use oxc_syntax::scope::{ScopeFlags, ScopeId};

use crate::ctxt::{Ctxt, CtxtCarrier};

/// A fresh arena that lives for the rest of the process.
pub fn test_allocator() -> &'static Allocator {
  Box::leak(Box::default())
}

/// The grammar the compiler reads by default: a module with JSX.
pub fn es_jsx() -> SourceType {
  SourceType::mjs().with_jsx(true)
}

/// TypeScript with JSX.
pub fn tsx() -> SourceType {
  SourceType::tsx()
}

/// TypeScript without JSX.
pub fn ts() -> SourceType {
  SourceType::ts()
}

/// Parses `source` as a program in a fresh leaked arena. Panics on errors.
/// Identifiers carry no contexts; see [`bind`].
pub fn parse_program(source: &str, source_type: SourceType) -> Program<'static> {
  parse_program_in(test_allocator(), source, source_type)
}

/// [`parse_program`] in a given arena.
pub fn parse_program_in<'a>(
  allocator: &'a Allocator,
  source: &str,
  source_type: SourceType,
) -> Program<'a> {
  let text = allocator.alloc_str(source);
  let parsed = Parser::new(allocator, text, source_type)
    .with_options(ParseOptions::default())
    .parse();
  assert!(
    parsed.diagnostics.is_empty(),
    "failed to parse `{source}`: {:?}",
    parsed.diagnostics
  );
  parsed.program
}

/// Parses one expression of a module with JSX, keeping parentheses. Panics
/// when the parser rejects or only partly reads it.
pub fn parse_expr(source: &str) -> Expression<'static> {
  parse_expr_under(source, es_jsx())
}

/// Parses one TypeScript expression.
pub fn parse_ts_expr(source: &str) -> Expression<'static> {
  parse_expr_under(source, ts())
}

/// Parses one expression under `source_type`.
pub fn parse_expr_under(source: &str, source_type: SourceType) -> Expression<'static> {
  parse_expr_in(test_allocator(), source, source_type)
}

/// [`parse_expr_under`] in a given arena.
pub fn parse_expr_in<'a>(
  allocator: &'a Allocator,
  source: &str,
  source_type: SourceType,
) -> Expression<'a> {
  let text = allocator.alloc_str(source);
  match Parser::new(allocator, text, source_type).parse_expression() {
    Ok(expr) => expr,
    Err(errors) => panic!("failed to parse `{source}`: {errors:?}"),
  }
}

/// The expression of a program's first statement, when it is an expression
/// statement.
pub fn first_expression<'a, 'p>(program: &'p Program<'a>) -> &'p Expression<'a> {
  match program.body.first() {
    Some(Statement::ExpressionStatement(statement)) => &statement.expression,
    other => panic!("the program does not start with an expression: {other:?}"),
  }
}

/// Writes a context into every identifier and function scope of `program`,
/// from `oxc_semantic`'s scopes: references to one binding share its
/// context, top-level bindings get [`Ctxt::TOP_LEVEL`] and unresolved
/// references [`Ctxt::UNRESOLVED`]. Close to SWC's resolver for the code
/// tests use; production contexts come from the front end's binder.
pub fn bind(program: &Program<'_>) {
  let scoping = SemanticBuilder::new().build(program).semantic.into_scoping();
  let mut writer = ContextWriter { scoping };
  writer.visit_program(program);
}

struct ContextWriter {
  scoping: Scoping,
}

impl ContextWriter {
  fn scope_ctxt(&self, scope: ScopeId) -> Ctxt {
    match scope == self.scoping.root_scope_id() {
      true => Ctxt::TOP_LEVEL,
      false => Ctxt(Ctxt::FIRST_FRESH + scope.index() as u32),
    }
  }
}

impl<'a> Visit<'a> for ContextWriter {
  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    let ctxt = it
      .reference_id
      .get()
      .and_then(|reference| self.scoping.get_reference(reference).symbol_id())
      .map_or(Ctxt::UNRESOLVED, |symbol| {
        self.scope_ctxt(self.scoping.symbol_scope_id(symbol))
      });
    it.set_ctxt(ctxt);
  }

  fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
    let ctxt = it
      .symbol_id
      .get()
      .map_or(Ctxt::EMPTY, |symbol| {
        self.scope_ctxt(self.scoping.symbol_scope_id(symbol))
      });
    it.set_ctxt(ctxt);
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    walk::walk_arrow_function_expression(self, it);
    if let Some(scope) = it.scope_id.get() {
      it.set_ctxt(Ctxt(Ctxt::FIRST_FRESH + scope.index() as u32));
    }
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    walk::walk_function(self, it, flags);
    if let Some(scope) = it.scope_id.get() {
      it.set_ctxt(Ctxt(Ctxt::FIRST_FRESH + scope.index() as u32));
    }
  }
}
