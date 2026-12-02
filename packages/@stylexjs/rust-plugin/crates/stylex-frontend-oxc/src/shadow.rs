//! A shadow run of the oxc emitter on the changes today's IR emitter made
//! (the root crate records them when `STYLEX_SHADOW_OXC_EMIT` is set): the
//! authored nodes are found by span in an oxc parse of the source, the new
//! nodes are raised from the IR (`raise_ir`), and `emit::emit` produces the
//! code and map to compare with today's. Not part of the API.

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast::builder::AstBuilder;
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use swc_core::ecma::ast as ir;

use crate::emit::{self, Edit, EmitOptions};
use crate::raise_ir::Raise;
use crate::{Dialect, SourceType};

/// One rewrite today's guided emitter planned.
pub enum ShadowRewrite {
  Expr {
    old: (u32, u32),
    new: ir::Expr,
  },
  Opening {
    old: (u32, u32),
    new: ir::JSXOpeningElement,
  },
}

/// The changes of one emission, with offsets into the file.
#[derive(Default)]
pub struct ShadowOps {
  /// The authored identifiers' contexts: (start offset, IR context).
  pub contexts: Vec<(u32, u32)>,
  pub rewrites: Vec<ShadowRewrite>,
  pub inserts: Vec<(u32, Vec<ir::ModuleItem>)>,
  pub removes: Vec<(u32, u32)>,
}

pub enum ShadowOutcome {
  Emitted {
    code: String,
    map_json: Option<String>,
  },
  /// A new node has a shape the raise does not cover.
  NotRaised(String),
  /// The oxc emitter refused the edits.
  Failed(String),
}

fn find_expr<'b, 'a>(program: &'b Program<'a>, span: Span) -> Option<&'b Expression<'a>> {
  let mut finder = FindExprVisit { span, found: None };
  finder.visit_program(program);
  // SAFETY: the pointer comes from `program`, alive for `'b`.
  finder.found.map(|p| unsafe { &*p })
}

struct FindExprVisit<'a> {
  span: Span,
  found: Option<*const Expression<'a>>,
}

impl<'a> Visit<'a> for FindExprVisit<'a> {
  fn visit_expression(&mut self, it: &Expression<'a>) {
    if self.found.is_some() {
      return;
    }
    let span = it.span();
    if span == self.span {
      self.found = Some(std::ptr::from_ref(it));
      return;
    }
    if span.start <= self.span.start && self.span.end <= span.end {
      walk::walk_expression(self, it);
    }
  }
}

struct FindOpening<'a> {
  span: Span,
  found: Option<*const JSXOpeningElement<'a>>,
}

impl<'a> Visit<'a> for FindOpening<'a> {
  fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
    if self.found.is_none() && it.span == self.span {
      self.found = Some(std::ptr::from_ref(it));
    }
    walk::walk_jsx_opening_element(self, it);
  }
}

#[allow(clippy::too_many_arguments)]
pub fn shadow_emit(
  source: &str,
  file_name: &str,
  dialect: Dialect,
  source_type: SourceType,
  base: u32,
  ops: &ShadowOps,
  source_map: bool,
) -> ShadowOutcome {
  let allocator = Allocator::default();
  let ret = oxc_parser::Parser::new(
    &allocator,
    source,
    crate::oxc_source_type(dialect, source_type),
  )
  .with_options(oxc_parser::ParseOptions {
    enable_ident_hashes: true,
    ..crate::testing::parse_options()
  })
  .parse();
  if let Some(error) = ret.diagnostics.first() {
    return ShadowOutcome::Failed(format!("oxc parse: {}", error.message));
  }
  let program = &ret.program;
  // Contexts: the IR's own, by start offset, on the authored identifiers
  // and on the raised ones, so identifiers compare as the IR's do.
  let by_start: rustc_hash::FxHashMap<u32, u32> = ops.contexts.iter().copied().collect();
  struct SetCells<'b>(&'b rustc_hash::FxHashMap<u32, u32>);
  impl SetCells<'_> {
    fn at(&self, span: Span) -> usize {
      self.0.get(&span.start).copied().unwrap_or(0) as usize
    }
  }
  impl<'a> Visit<'a> for SetCells<'_> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
      it.reference_id
        .set(Some(oxc_syntax::reference::ReferenceId::from_usize(
          self.at(it.span),
        )));
    }
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
      it.symbol_id
        .set(Some(oxc_syntax::symbol::SymbolId::from_usize(
          self.at(it.span),
        )));
    }
  }
  SetCells(&by_start).visit_program(program);
  let raise = Raise {
    ast: AstBuilder::new(&allocator),
    alloc: &allocator,
    base,
    contexts: Some(std::rc::Rc::new(|ir: u32| ir)),
  };
  let mut edits = Vec::new();
  for rewrite in &ops.rewrites {
    match rewrite {
      ShadowRewrite::Expr { old, new } => {
        let span = Span::new(old.0, old.1);
        let Some(old) = find_expr(program, span) else {
          return ShadowOutcome::Failed(format!("no oxc expression at {span:?}"));
        };
        let Some(new) = raise.expr(new) else {
          return ShadowOutcome::NotRaised("expression".into());
        };
        edits.push(Edit::ReplaceExpr { old, new });
      },
      ShadowRewrite::Opening { old, new } => {
        let span = Span::new(old.0, old.1);
        let mut finder = FindOpening { span, found: None };
        finder.visit_program(program);
        // SAFETY: the pointer comes from `program`, alive here.
        let Some(old) = finder.found.map(|p| unsafe { &*p }) else {
          return ShadowOutcome::Failed(format!("no oxc opening element at {span:?}"));
        };
        let Some(new) = raise.jsx_opening(new) else {
          return ShadowOutcome::NotRaised("JSX opening element".into());
        };
        edits.push(Edit::ReplaceJsxOpening { old, new });
      },
    }
  }
  for (at, items) in &ops.inserts {
    let mut stmts = Vec::new();
    for item in items {
      let stmt = match item {
        ir::ModuleItem::Stmt(s) => raise.stmt(s),
        ir::ModuleItem::ModuleDecl(d) => raise.module_decl(d),
      };
      let Some(stmt) = stmt else {
        return ShadowOutcome::NotRaised("inserted item".into());
      };
      stmts.push(stmt);
    }
    edits.push(Edit::InsertItems {
      at: *at,
      items: stmts,
    });
  }
  for (start, end) in &ops.removes {
    edits.push(Edit::RemoveItem {
      span: Span::new(*start, *end),
    });
  }
  match emit::emit(
    &allocator,
    source,
    program,
    edits,
    EmitOptions {
      source_map,
      file_name,
    },
  ) {
    Ok(output) => ShadowOutcome::Emitted {
      code: output.code,
      map_json: output.map.map(|m| m.to_json()),
    },
    Err(error) => ShadowOutcome::Failed(error.to_string()),
  }
}
