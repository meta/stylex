//! Flow facts applied to the oxc AST of Flow input read through Flow's parser
//! (`crate::flow`).
//!
//! oxc parses the JavaScript left after Flow's type syntax is blanked, so the
//! AST has no Flow types and its spans are JavaScript's. The compiler core
//! works on that AST, and the emitter reprints some of its nodes, so this pass
//! puts back what the earlier SWC Flow front end kept:
//!
//! - spans in original offsets (`OffsetMap`), adjusted as SWC spanned them
//!   (`FlowFacts::adjust`);
//! - `import type`, `import typeof` and `type x` specifiers as type-only;
//! - enums (rewritten as `let E = [inits]`) as TypeScript enum declarations;
//! - each blanked type as an opaque one: a type reference whose name is the
//!   type's original text, spanning it, on the binding, function, class, call
//!   or cast that had it. It prints as the original text, and the core reads
//!   types only to skip them.
//!
//! Run it after binding (the binder sees the JavaScript), on the compiled
//! program and on the authored one alike, so their spans stay equal.

use std::ops::Range;

use oxc_allocator::{Allocator, Box as ArenaBox, CloneIn, TakeIn, Vec as ArenaVec};
use oxc_ast::{ast::*, builder::AstBuilder};
use oxc_ast_visit::{VisitMut, walk_mut};
use oxc_span::{GetSpan, Span};
use oxc_str::Ident;

use crate::flow::{CastKind, FlowFacts, FlowSource};

/// Applies `flow` (the rewrite `program` was parsed from) to `program`.
/// `original`: the file's text.
pub fn apply<'a>(
  program: &mut Program<'a>,
  allocator: &'a Allocator,
  original: &'a str,
  flow: &FlowSource,
) {
  if let Some(map) = &flow.map {
    struct Remap<'m>(&'m crate::flow::OffsetMap);
    impl<'a> VisitMut<'a> for Remap<'_> {
      fn visit_span(&mut self, it: &mut Span) {
        *it = Span::new(self.0.original(it.start), self.0.original(it.end));
      }
    }
    Remap(map).visit_program(program);
    for comment in program.comments.iter_mut() {
      comment.span = Span::new(
        map.original(comment.span.start),
        map.original(comment.span.end),
      );
    }
  }
  let mut types = Types {
    b: AstBuilder::new(allocator),
    allocator,
    original,
    facts: &flow.facts,
    casts_done: vec![false; flow.facts.casts.len()],
  };
  types.visit_program(program);
  Adjust(&flow.facts).visit_program(program);
}

/// SWC's spans for the nodes JavaScript spans differently (see `FlowFacts`).
/// Opaque types already have their original spans.
struct Adjust<'f>(&'f FlowFacts);

impl<'a> VisitMut<'a> for Adjust<'_> {
  fn visit_span(&mut self, it: &mut Span) {
    let (start, end) = self.0.adjust(it.start, it.end);
    *it = Span::new(start, end);
  }

  fn visit_ts_type_annotation(&mut self, _it: &mut TSTypeAnnotation<'a>) {}

  fn visit_ts_type_parameter_declaration(&mut self, _it: &mut TSTypeParameterDeclaration<'a>) {}

  fn visit_ts_type_parameter_instantiation(&mut self, _it: &mut TSTypeParameterInstantiation<'a>) {}

  fn visit_ts_type(&mut self, _it: &mut TSType<'a>) {}

  fn visit_ts_enum_declaration(&mut self, _it: &mut TSEnumDeclaration<'a>) {}
}

struct Types<'a, 'f> {
  b: AstBuilder<'a>,
  allocator: &'a Allocator,
  original: &'a str,
  facts: &'f FlowFacts,
  casts_done: Vec<bool>,
}

impl<'a> Types<'a, '_> {
  fn text(&self, range: &Range<u32>) -> &'a str {
    &self.original[range.start as usize..range.end as usize]
  }

  fn span(range: &Range<u32>) -> Span {
    Span::new(range.start, range.end)
  }

  /// An opaque type for the original text in `range`.
  fn opaque(&self, range: &Range<u32>) -> TSType<'a> {
    let span = Self::span(range);
    let name =
      IdentifierReference::new(span, Ident::from_str_in(self.text(range), &self.b), &self.b);
    TSType::TSTypeReference(ArenaBox::new_in(
      TSTypeReference::new(
        span,
        TSTypeName::IdentifierReference(ArenaBox::new_in(name, &self.b)),
        None,
        &self.b,
      ),
      &self.b,
    ))
  }

  /// An annotation from its colon: the colon, then an opaque type for the rest.
  fn annotation(&self, range: &Range<u32>) -> ArenaBox<'a, TSTypeAnnotation<'a>> {
    let text = self.text(range);
    let after_colon = text
      .strip_prefix(':')
      .map_or(0, |rest| text.len() - rest.trim_start().len()) as u32;
    let ty = self.opaque(&(range.start + after_colon..range.end));
    ArenaBox::new_in(
      TSTypeAnnotation::new(Self::span(range), ty, &self.b),
      &self.b,
    )
  }

  /// The inside of `<...>`, trimmed.
  fn angle_inner(&self, range: &Range<u32>) -> Range<u32> {
    let text = self.text(range);
    let inner = text
      .strip_prefix('<')
      .and_then(|t| t.strip_suffix('>'))
      .unwrap_or(text);
    let leading = inner.len() - inner.trim_start().len();
    let start = range.start + 1 + leading as u32;
    let end = (start + inner.trim().len() as u32).max(start);
    start..end
  }

  fn type_params(&self, range: &Range<u32>) -> ArenaBox<'a, TSTypeParameterDeclaration<'a>> {
    let inner = self.angle_inner(range);
    let span = Self::span(&inner);
    let name = BindingIdentifier::new(
      span,
      Ident::from_str_in(self.text(&inner), &self.b),
      &self.b,
    );
    let param = TSTypeParameter::new(span, name, None, None, false, false, false, &self.b);
    let mut params = ArenaVec::new_in(&self.b);
    params.push(param);
    ArenaBox::new_in(
      TSTypeParameterDeclaration::new(Self::span(range), params, &self.b),
      &self.b,
    )
  }

  fn type_args(&self, range: &Range<u32>) -> ArenaBox<'a, TSTypeParameterInstantiation<'a>> {
    let inner = self.angle_inner(range);
    let mut params = ArenaVec::new_in(&self.b);
    params.push(self.opaque(&inner));
    ArenaBox::new_in(
      TSTypeParameterInstantiation::new(Self::span(range), params, &self.b),
      &self.b,
    )
  }

  /// The blanked type arguments right after `end` (the end of a callee, a tag
  /// or a JSX element name), past whitespace and `?.`.
  fn type_args_after(&self, end: u32) -> Option<ArenaBox<'a, TSTypeParameterInstantiation<'a>>> {
    if self.facts.type_args.is_empty() {
      return None;
    }
    let bytes = self.original.as_bytes();
    let mut at = end as usize;
    while at < bytes.len()
      && (bytes[at].is_ascii_whitespace() || bytes[at] == b'?' || bytes[at] == b'.')
    {
      at += 1;
    }
    let args = &self.facts.type_args;
    let index = args.binary_search_by_key(&(at as u32), |r| r.start).ok()?;
    Some(self.type_args(&args[index]))
  }

  /// The annotation and `?` of the binding `pattern`.
  fn binding_annotation(
    &self,
    pattern: &BindingPattern<'a>,
  ) -> Option<(Option<ArenaBox<'a, TSTypeAnnotation<'a>>>, bool)> {
    if matches!(pattern, BindingPattern::AssignmentPattern(_)) {
      return None;
    }
    let span = pattern.span();
    let fact = self.facts.annotation(span.start, span.end)?;
    Some((
      fact.annotation.as_ref().map(|range| self.annotation(range)),
      fact.optional,
    ))
  }

  /// The Flow enum a `let` declaration was rewritten from, as a TypeScript enum.
  fn flow_enum(
    &self,
    decl: &mut VariableDeclaration<'a>,
  ) -> Option<ArenaBox<'a, TSEnumDeclaration<'a>>> {
    if decl.kind != VariableDeclarationKind::Let {
      return None;
    }
    let enums = &self.facts.enums;
    let index = enums
      .binary_search_by_key(&decl.span.start, |e| e.span.start)
      .ok()?;
    let fact = &enums[index];
    let [declarator] = decl.declarations.as_mut_slice() else {
      return None;
    };
    let BindingPattern::BindingIdentifier(id) = &declarator.id else {
      return None;
    };
    let id = id.as_ref().clone_in_with_semantic_ids(self.allocator);
    let mut inits: Vec<Expression<'a>> = Vec::new();
    match &mut declarator.init {
      Some(Expression::ArrayExpression(array)) => {
        for element in array.elements.iter_mut() {
          if let Some(expr) = element.as_expression_mut() {
            inits.push(expr.take_in(&self.b));
          }
        }
      },
      Some(Expression::NumericLiteral(_)) => {},
      _ => return None,
    }
    let mut members = ArenaVec::new_in(&self.b);
    for member in &fact.members {
      let initializer = match &member.init {
        Some(range) => {
          let position = inits
            .iter()
            .position(|expr| expr.span().start == range.start)?;
          Some(inits.remove(position))
        },
        None => None,
      };
      let name = IdentifierName::new(
        Self::span(&member.id),
        Ident::from_str_in(self.text(&member.id), &self.b),
        &self.b,
      );
      members.push(TSEnumMember::new(
        Self::span(&member.span),
        TSEnumMemberName::Identifier(ArenaBox::new_in(name, &self.b)),
        initializer,
        &self.b,
      ));
    }
    let body = TSEnumBody::new(Self::span(&fact.span), members, &self.b);
    Some(ArenaBox::new_in(
      TSEnumDeclaration::new(Self::span(&fact.span), id, body, false, false, &self.b),
      &self.b,
    ))
  }
}

impl<'a> VisitMut<'a> for Types<'a, '_> {
  fn visit_statement(&mut self, it: &mut Statement<'a>) {
    if let Statement::VariableDeclaration(decl) = it
      && let Some(enumeration) = self.flow_enum(decl)
    {
      *it = Statement::TSEnumDeclaration(enumeration);
      return;
    }
    walk_mut::walk_statement(self, it);
  }

  fn visit_declaration(&mut self, it: &mut Declaration<'a>) {
    if let Declaration::VariableDeclaration(decl) = it
      && let Some(enumeration) = self.flow_enum(decl)
    {
      *it = Declaration::TSEnumDeclaration(enumeration);
      return;
    }
    walk_mut::walk_declaration(self, it);
  }

  fn visit_import_declaration(&mut self, it: &mut ImportDeclaration<'a>) {
    if self
      .facts
      .type_only_imports
      .binary_search(&it.span.start)
      .is_ok()
    {
      it.import_kind = ImportOrExportKind::Type;
    }
    if let Some(specifiers) = &mut it.specifiers {
      for specifier in specifiers.iter_mut() {
        if let ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier {
          let start = specifier.span.start;
          if self
            .facts
            .type_only_specifiers
            .binary_search_by_key(&start, |s| s.start)
            .is_ok()
          {
            specifier.import_kind = ImportOrExportKind::Type;
          }
        }
      }
    }
    walk_mut::walk_import_declaration(self, it);
  }

  fn visit_variable_declarator(&mut self, it: &mut VariableDeclarator<'a>) {
    if it.type_annotation.is_none()
      && let Some((annotation, _)) = self.binding_annotation(&it.id)
    {
      it.type_annotation = annotation;
    }
    walk_mut::walk_variable_declarator(self, it);
  }

  fn visit_formal_parameter(&mut self, it: &mut FormalParameter<'a>) {
    if it.type_annotation.is_none()
      && let Some((annotation, optional)) = self.binding_annotation(&it.pattern)
    {
      it.type_annotation = annotation;
      it.optional |= optional;
    }
    walk_mut::walk_formal_parameter(self, it);
  }

  fn visit_formal_parameter_rest(&mut self, it: &mut FormalParameterRest<'a>) {
    if it.type_annotation.is_none()
      && let Some((annotation, _)) = self.binding_annotation(&it.rest.argument)
    {
      it.type_annotation = annotation;
    }
    walk_mut::walk_formal_parameter_rest(self, it);
  }

  fn visit_catch_parameter(&mut self, it: &mut CatchParameter<'a>) {
    if it.type_annotation.is_none()
      && let Some((annotation, _)) = self.binding_annotation(&it.pattern)
    {
      it.type_annotation = annotation;
    }
    walk_mut::walk_catch_parameter(self, it);
  }

  fn visit_function(&mut self, it: &mut Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
    if it.type_parameters.is_none() {
      it.type_parameters = FlowFacts::keyed(&self.facts.type_params, it.params.span.start)
        .map(|range| self.type_params(&range));
    }
    if it.return_type.is_none() {
      it.return_type = FlowFacts::keyed(&self.facts.returns, it.params.span.end)
        .map(|range| self.annotation(&range));
    }
    walk_mut::walk_function(self, it, flags);
  }

  fn visit_arrow_function_expression(&mut self, it: &mut ArrowFunctionExpression<'a>) {
    if it.type_parameters.is_none() {
      it.type_parameters = FlowFacts::keyed(&self.facts.type_params, it.params.span.start)
        .map(|range| self.type_params(&range));
    }
    if it.return_type.is_none() {
      it.return_type = FlowFacts::keyed(&self.facts.returns, it.params.span.end)
        .map(|range| self.annotation(&range));
    }
    walk_mut::walk_arrow_function_expression(self, it);
  }

  fn visit_class(&mut self, it: &mut Class<'a>) {
    if it.type_parameters.is_none() {
      it.type_parameters = FlowFacts::keyed(&self.facts.type_params, it.span.start)
        .map(|range| self.type_params(&range));
    }
    walk_mut::walk_class(self, it);
  }

  fn visit_property_definition(&mut self, it: &mut PropertyDefinition<'a>) {
    if it.type_annotation.is_none() {
      it.type_annotation = FlowFacts::keyed(&self.facts.property_annotations, it.key.span().start)
        .map(|range| self.annotation(&range));
    }
    walk_mut::walk_property_definition(self, it);
  }

  fn visit_call_expression(&mut self, it: &mut CallExpression<'a>) {
    if it.type_arguments.is_none() {
      it.type_arguments = self.type_args_after(it.callee.span().end);
    }
    walk_mut::walk_call_expression(self, it);
  }

  fn visit_new_expression(&mut self, it: &mut NewExpression<'a>) {
    if it.type_arguments.is_none() {
      it.type_arguments = self.type_args_after(it.callee.span().end);
    }
    walk_mut::walk_new_expression(self, it);
  }

  fn visit_tagged_template_expression(&mut self, it: &mut TaggedTemplateExpression<'a>) {
    if it.type_arguments.is_none() {
      it.type_arguments = self.type_args_after(it.tag.span().end);
    }
    walk_mut::walk_tagged_template_expression(self, it);
  }

  fn visit_jsx_opening_element(&mut self, it: &mut JSXOpeningElement<'a>) {
    if it.type_arguments.is_none() {
      it.type_arguments = self.type_args_after(it.name.span().end);
    }
    walk_mut::walk_jsx_opening_element(self, it);
  }

  /// Wraps an expression in the Flow casts written after it, as the SWC Flow
  /// parser read them (`as` for `as T` and `(x: T)`, `as const`,
  /// `satisfies`). Each cast wraps once, around the outermost node with the
  /// operand's span.
  fn visit_expression(&mut self, it: &mut Expression<'a>) {
    let span = it.span();
    let casts = &self.facts.casts;
    let from = casts.partition_point(|c| (c.start, c.end) < (span.start, span.end));
    let mut pending = Vec::new();
    for (index, cast) in casts.iter().enumerate().skip(from) {
      if (cast.start, cast.end) != (span.start, span.end) {
        break;
      }
      if !self.casts_done[index] {
        self.casts_done[index] = true;
        pending.push(index);
      }
    }
    walk_mut::walk_expression(self, it);
    for index in pending {
      let cast = &self.facts.casts[index];
      let cast_span = Span::new(cast.start, cast.cast_end);
      let expression = it.take_in(&self.b);
      *it = match cast.kind {
        CastKind::As => Expression::TSAsExpression(ArenaBox::new_in(
          TSAsExpression::new(cast_span, expression, self.opaque(&cast.ty), &self.b),
          &self.b,
        )),
        CastKind::AsConst => {
          let ty = self.opaque(&cast.ty);
          Expression::TSAsExpression(ArenaBox::new_in(
            TSAsExpression::new(cast_span, expression, ty, &self.b),
            &self.b,
          ))
        },
        CastKind::Satisfies => Expression::TSSatisfiesExpression(ArenaBox::new_in(
          TSSatisfiesExpression::new(cast_span, expression, self.opaque(&cast.ty), &self.b),
          &self.b,
        )),
      };
    }
  }
}

#[cfg(test)]
mod unrestorable_tests {
  use crate::flow;

  fn ranges(source: &str) -> Vec<String> {
    let rewritten = flow::to_javascript(source).unwrap();
    rewritten
      .unrestorable(source)
      .unwrap()
      .into_iter()
      .map(|range| source[range.start as usize..range.end as usize].to_owned())
      .collect()
  }

  #[test]
  fn types_the_ast_carries_are_restorable() {
    assert!(
      ranges("const x: ?number = 1; function f<T>(a?: T): T { return (a: any); }").is_empty()
    );
    assert!(ranges("import type {A} from 'a'; import {type B} from 'b';").is_empty());
  }

  #[test]
  fn types_the_ast_drops_are_not() {
    assert!(!ranges("type T = number; const x = 1;").is_empty());
    assert!(!ranges("function g(this: Window) {}").is_empty());
    assert!(!ranges("class K extends B<T> implements I {}").is_empty());
  }
}
