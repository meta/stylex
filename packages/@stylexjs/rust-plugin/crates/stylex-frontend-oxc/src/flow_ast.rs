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

/// `text` after leading whitespace and comments.
fn skip_trivia(mut text: &str) -> &str {
  loop {
    let trimmed = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
    if let Some(rest) = trimmed.strip_prefix("/*") {
      match rest.find("*/") {
        Some(end) => text = &rest[end + 2..],
        None => return trimmed,
      }
    } else if let Some(rest) = trimmed.strip_prefix("//") {
      match rest.find(['\n', '\r', '\u{2028}', '\u{2029}']) {
        Some(end) => text = &rest[end..],
        None => return "",
      }
    } else {
      return trimmed;
    }
  }
}

/// Applies `flow` (the rewrite `program` was parsed from) to `program`.
/// `original`: the file's text.
///
/// Returns the original ranges whose blanked Flow syntax the AST now carries
/// (for `FlowSource::unrestorable`).
pub fn apply<'a>(
  program: &mut Program<'a>,
  allocator: &'a Allocator,
  original: &'a str,
  flow: &FlowSource,
) -> Vec<Range<u32>> {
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
    // The spans are the original's now: so is the text they index.
    program.source_text = original;
  }
  let mut types = Types {
    b: AstBuilder::new(allocator),
    allocator,
    original,
    facts: &flow.facts,
    casts_done: vec![false; flow.facts.casts.len()],
    restored: Default::default(),
  };
  types.visit_program(program);
  let mut restored = types.restored.into_inner();
  // A hook's `function` keyword is how Babel prints it too.
  restored.extend(flow.facts.hook_keywords.iter().cloned());
  Adjust::new(&flow.facts, original.len()).visit_program(program);
  // Comments the rewrite blanked with an arrow signature they would break.
  if !flow.facts.hidden_comments.is_empty() {
    for &(start, end, block) in &flow.facts.hidden_comments {
      let kind = match (
        block,
        original[start as usize..end as usize].contains(['\n', '\r']),
      ) {
        (false, _) => CommentKind::Line,
        (true, false) => CommentKind::SingleLineBlock,
        (true, true) => CommentKind::MultiLineBlock,
      };
      program.comments.push(Comment::new(start, end, kind));
    }
    program
      .comments
      .sort_by_key(|comment| (comment.span.start, comment.span.end));
  }
  restored
}

/// SWC's spans for the nodes JavaScript spans differently (see `FlowFacts`).
/// Opaque types already have their original spans.
struct Adjust<'f> {
  facts: &'f FlowFacts,
  /// Offsets `FlowFacts::adjust` reads a span by: one bit per offset that
  /// some fact starts a span at (`starts`) or ends one at (`ends`). A span
  /// whose start and end are both clear keeps its offsets, so most spans
  /// skip the searches.
  starts: Vec<u64>,
  ends: Vec<u64>,
}

impl<'f> Adjust<'f> {
  fn new(facts: &'f FlowFacts, len: usize) -> Self {
    let words = len / 64 + 1;
    let (mut starts, mut ends) = (vec![0u64; words], vec![0u64; words]);
    let set = |bits: &mut Vec<u64>, at: u32| {
      let at = at as usize;
      if at / 64 < bits.len() {
        bits[at / 64] |= 1 << (at % 64);
      }
    };
    for &(start, _) in &facts.prefixes {
      set(&mut starts, start);
    }
    for &(semicolon, _) in &facts.semicolons {
      set(&mut ends, semicolon + 1);
    }
    for suffix in facts
      .binding_suffixes
      .iter()
      .chain(&facts.other_binding_suffixes)
      .chain(&facts.cast_suffixes)
    {
      set(&mut ends, suffix.end);
    }
    Adjust { facts, starts, ends }
  }

  /// Whether `at` may matter; offsets past the table always may.
  fn marked(bits: &[u64], at: u32) -> bool {
    let at = at as usize;
    bits
      .get(at / 64)
      .is_none_or(|word| word & (1 << (at % 64)) != 0)
  }
}

impl<'a> VisitMut<'a> for Adjust<'_> {
  fn visit_span(&mut self, it: &mut Span) {
    if !Self::marked(&self.starts, it.start) && !Self::marked(&self.ends, it.end) {
      return;
    }
    let (start, end) = self.facts.adjust(it.start, it.end);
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
  /// The original ranges whose blanked text the AST now carries (see
  /// `FlowSource::unrestorable`).
  restored: std::cell::RefCell<Vec<Range<u32>>>,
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
    self.restored.borrow_mut().push(range.clone());
    let text = self.text(range);
    // From the type's first token: comments before it stay comments.
    let after_colon = text
      .strip_prefix(':')
      .map_or(0, |rest| text.len() - skip_trivia(rest).len()) as u32;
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
    self.restored.borrow_mut().push(range.clone());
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
    self.restored.borrow_mut().push(range.clone());
    let inner = self.angle_inner(range);
    let mut params = ArenaVec::new_in(&self.b);
    params.push(self.opaque(&inner));
    ArenaBox::new_in(
      TSTypeParameterInstantiation::new(Self::span(range), params, &self.b),
      &self.b,
    )
  }

  /// The blanked type arguments right after `end` (the end of a callee, a tag
  /// or a JSX element name), past whitespace, comments and `?.`.
  fn type_args_after(&self, end: u32) -> Option<ArenaBox<'a, TSTypeParameterInstantiation<'a>>> {
    if self.facts.type_args.is_empty() {
      return None;
    }
    let mut rest = skip_trivia(&self.original[end as usize..]);
    if let Some(after) = rest.strip_prefix("?.") {
      rest = skip_trivia(after);
    }
    let at = (self.original.len() - rest.len()) as u32;
    let args = &self.facts.type_args;
    let index = args.binary_search_by_key(&at, |r| r.start).ok()?;
    Some(self.type_args(&args[index]))
  }

  /// A call of the unbound name `%match` (a Flow `match`, see `FlowFacts`).
  fn match_call(
    &self,
    span: Span,
    arguments: impl Iterator<Item = Argument<'a>>,
  ) -> Expression<'a> {
    let callee = Expression::Identifier(ArenaBox::new_in(
      IdentifierReference::new(
        Span::new(span.start, span.start),
        Ident::from_str_in("%match", &self.b),
        &self.b,
      ),
      &self.b,
    ));
    let mut args = ArenaVec::new_in(&self.b);
    args.extend(arguments);
    Expression::CallExpression(ArenaBox::new_in(
      CallExpression::new(span, callee, None, args, false, &self.b),
      &self.b,
    ))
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
    if fact.optional {
      // The `?` after the binding, up to the annotation.
      let end = fact
        .annotation
        .as_ref()
        .map_or(fact.end + 1, |range| range.start);
      self.restored.borrow_mut().push(fact.end..end);
    }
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
    // `enum E` and the body; a representation type (`of T`) is not kept.
    let body_start = self.original[fact.id.end as usize..fact.span.end as usize]
      .find('{')
      .map_or(fact.span.end, |at| {
        let before = &self.original[fact.id.end as usize..fact.id.end as usize + at];
        fact.id.end + before.trim_end().len() as u32
      });
    self
      .restored
      .borrow_mut()
      .push(fact.span.start..fact.id.end);
    // Unknown members (`...`, after the last member) are not kept either.
    let open = self.original[body_start as usize..fact.span.end as usize]
      .find('{')
      .map_or(body_start, |at| body_start + at as u32 + 1);
    let members_end = fact.members.last().map_or(open, |member| member.span.end);
    let mut tail = skip_trivia(&self.original[members_end as usize..fact.span.end as usize]);
    if let Some(rest) = tail.strip_prefix(',') {
      tail = skip_trivia(rest);
    }
    if !tail.starts_with("...") {
      self.restored.borrow_mut().push(body_start..fact.span.end);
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
    // A `match` statement, rewritten as a block of the argument's statement
    // and one block per case: the argument becomes a call of the unbound
    // `%match`, so a printed copy fails to parse instead of running the
    // blocks (copies are refused before emission).
    if let Statement::BlockStatement(block) = it
      && self
        .facts
        .match_statements
        .binary_search(&(block.span.start, block.span.end))
        .is_ok()
      && let Some(Statement::ExpressionStatement(statement)) = block.body.first_mut()
    {
      let argument = statement.expression.take_in(&self.b);
      statement.expression = self.match_call(statement.span, std::iter::once(argument.into()));
    }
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
      // `type` or `typeof` after `import`.
      self
        .restored
        .borrow_mut()
        .push(it.span.start..it.span.start + "import typeof ".len() as u32);
    }
    if let Some(specifiers) = &mut it.specifiers {
      for specifier in specifiers.iter_mut() {
        if let ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier {
          let start = specifier.span.start;
          if let Ok(index) = self
            .facts
            .type_only_specifiers
            .binary_search_by_key(&start, |s| s.start)
          {
            specifier.import_kind = ImportOrExportKind::Type;
            let fact = &self.facts.type_only_specifiers[index];
            self.restored.borrow_mut().push(fact.keyword..fact.start);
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
    if it.this_param.is_none()
      && let Ok(index) = self
        .facts
        .this_params
        .binary_search_by_key(&it.params.span.start, |fact| fact.0)
    {
      let (_, blanked, annot) = self.facts.this_params[index].clone();
      self.restored.borrow_mut().push(blanked.clone());
      let annotation = self.annotation(&annot);
      it.this_param = Some(TSThisParameter::boxed(
        Span::new(blanked.start, annot.end),
        Span::new(blanked.start, blanked.start + 4),
        Some(annotation),
        &self.b,
      ));
    }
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
    // `extends B<T>`: the superclass's type arguments.
    if let Some(heritage) = it.heritage.as_mut()
      && heritage.type_arguments.is_none()
    {
      heritage.type_arguments = self.type_args_after(heritage.expression.span().end);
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
    // A `match` expression, rewritten as an array of the argument and the
    // cases' arrows: a call of the unbound `%match` with those elements, so
    // the core cannot evaluate it as an array.
    if let Expression::ArrayExpression(array) = it
      && self
        .facts
        .match_expressions
        .binary_search(&(array.span.start, array.span.end))
        .is_ok()
    {
      let span = array.span;
      let elements = std::mem::replace(&mut array.elements, ArenaVec::new_in(&self.b));
      let arguments = elements.into_iter().filter_map(|element| match element {
        ArrayExpressionElement::SpreadElement(spread) => Some(Argument::SpreadElement(spread)),
        ArrayExpressionElement::Elision(_) => None,
        element => Some(Argument::from(element.into_expression())),
      });
      *it = self.match_call(span, arguments);
    }
    for index in pending {
      let cast = &self.facts.casts[index];
      // The cast's syntax after the operand (` as T`, `: T)`).
      self.restored.borrow_mut().push(cast.end..cast.cast_end);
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
    let allocator = oxc_allocator::Allocator::default();
    let rewritten = flow::to_javascript(source).unwrap();
    let text = allocator.alloc_str(&rewritten.text);
    let mut program =
      oxc_parser::Parser::new(&allocator, text, oxc_span::SourceType::mjs().with_jsx(true))
        .parse()
        .program;
    let restored = super::apply(&mut program, &allocator, source, &rewritten);
    rewritten
      .unrestorable(source, &restored)
      .into_iter()
      .map(|range| source[range.start as usize..range.end as usize].to_owned())
      .collect()
  }

  /// The definition `unrestorable` implements: each run of changed bytes
  /// that no merged restored range covers.
  fn reference(flow: &flow::FlowSource, original: &str, restored: &[std::ops::Range<u32>]) -> Vec<std::ops::Range<u32>> {
    let (orig, text) = (original.as_bytes(), flow.text.as_bytes());
    let mut changed = vec![false; original.len()];
    let (mut shift, mut from) = (0i64, 0usize);
    let edits = flow.map.as_ref().map_or(&[][..], |map| &map.edits[..]);
    for &(new_start, new_len, old_start, old_len) in
      edits.iter().chain(std::iter::once(&(u32::MAX, 0, original.len() as u32, 0)))
    {
      let until = (old_start as usize).min(original.len());
      for at in from..until {
        let t = at as i64 + shift;
        changed[at] = t < 0 || t as usize >= text.len() || text[t as usize] != orig[at];
      }
      if new_start == u32::MAX {
        break;
      }
      let end = ((old_start + old_len) as usize).min(original.len());
      changed[until..end].fill(true);
      from = end;
      shift = i64::from(new_start + new_len) - i64::from(old_start + old_len);
    }
    let mut sorted = restored.to_vec();
    sorted.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<std::ops::Range<u32>> = Vec::new();
    for range in sorted {
      match merged.last_mut() {
        Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
        _ => merged.push(range),
      }
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < changed.len() {
      if !changed[at] {
        at += 1;
        continue;
      }
      let start = at;
      while at < changed.len() && changed[at] {
        at += 1;
      }
      let run = start as u32..at as u32;
      if !merged.iter().any(|r| r.start <= run.start && run.end <= r.end) {
        out.push(run);
      }
    }
    out
  }

  #[test]
  fn matches_the_reference() {
    for source in [
      "const x: ?number = 1; function f<T>(a?: T): T { return (a: any); }",
      "type T = number; const x: T = 1; type U = T; export type V = U;",
      "hook useV(x: number): number { return x; } hook useW<T>(y: T): T { return y; }",
      "const m = match (x) { 1 => 'a', _ => 'b' }; type T = string; hook useX() {}",
      "class K<T> extends B<T> implements I { p: number = 1; static q: T; }",
      "enum E of string { A = 'a', B = 'b' } component C(a: number, 'b' as b: string) {}",
      "function g(this: Window, x: number) {} declare var d: number; opaque type O = 1;",
      "",
      "/* only */ // comments",
    ] {
      let allocator = oxc_allocator::Allocator::default();
      let rewritten = flow::to_javascript(source).unwrap();
      let text = allocator.alloc_str(&rewritten.text);
      let mut program =
        oxc_parser::Parser::new(&allocator, text, oxc_span::SourceType::mjs().with_jsx(true))
          .parse()
          .program;
      let restored = super::apply(&mut program, &allocator, source, &rewritten);
      for restored in [restored.clone(), Vec::new(), restored.iter().rev().cloned().collect()] {
        assert_eq!(
          rewritten.unrestorable(source, &restored),
          reference(&rewritten, source, &restored),
          "{source}"
        );
      }
    }
  }

  /// The span table only skips spans `FlowFacts::adjust` leaves as they are:
  /// with it and without it (empty tables mark every offset), the adjusted
  /// programs are equal.
  #[test]
  fn adjusting_with_the_span_table_changes_nothing() {
    use oxc_ast_visit::VisitMut;
    for source in [
      "const x: ?number = 1; let y: T; function f<T>(a?: T, {b}: U = {}): T { return (a: any); }",
      "type T = number;\nconst x = 1\ntype U = T\n;[1].map(<T>(v: T): T => v);",
      "class K<T> { +p: number = 1; -q: T; static r?: T; } const c = (x as T) satisfies U;",
      "hook useV(x: number): number { return x; } const m = match (x) { 1 => 'a', _ => 'b' };",
      "for (const x: T of y) {} try {} catch (e: mixed) {} const [a]: T = b, {c}: U = d;",
      "export default component C(a: number, 'b' as b: T) renders R { return <div />; }",
    ] {
      let allocator = oxc_allocator::Allocator::default();
      let rewritten = flow::to_javascript(source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
      let text = allocator.alloc_str(&rewritten.text);
      let parse = || {
        oxc_parser::Parser::new(&allocator, text, oxc_span::SourceType::mjs().with_jsx(true))
          .parse()
          .program
      };
      let (mut table, mut full) = (parse(), parse());
      super::Adjust::new(&rewritten.facts, source.len()).visit_program(&mut table);
      super::Adjust {
        facts: &rewritten.facts,
        starts: Vec::new(),
        ends: Vec::new(),
      }
      .visit_program(&mut full);
      assert_eq!(format!("{table:?}"), format!("{full:?}"), "{source}");
    }
  }

  #[test]
  fn types_the_ast_carries_are_restorable() {
    assert_eq!(
      ranges("const x: ?number = 1; function f<T>(a?: T): T { return (a: any); }"),
      Vec::<String>::new()
    );
    assert_eq!(
      ranges("import type {A} from 'a'; import {type B} from 'b';"),
      Vec::<String>::new()
    );
    // A superclass's type arguments are the heritage's.
    assert_eq!(ranges("class K extends B<T> {}"), Vec::<String>::new());
    // A `this` parameter is the function's `this_param`, with its comma.
    assert_eq!(ranges("function g(this: Window) {}"), Vec::<String>::new());
    assert_eq!(ranges("function g(this: Window, a) {}"), Vec::<String>::new());
  }

  #[test]
  fn types_the_ast_drops_are_not() {
    assert!(!ranges("type T = number; const x = 1;").is_empty());
    assert!(!ranges("class K extends B<T> implements I {}").is_empty());
    assert!(!ranges("enum E of symbol { A, B }").is_empty());
    assert!(!ranges("enum E { A, ... }").is_empty());
    assert!(!ranges("enum E { ... }").is_empty());
    assert_eq!(
      ranges("enum E { A = '...' /* ... */ }"),
      Vec::<String>::new()
    );
    // A hook is a function declaration, as Babel prints it: its keyword is
    // restorable.
    assert_eq!(
      ranges("hook useV(x: number): number { return x; }"),
      Vec::<String>::new()
    );
    assert_eq!(ranges("enum E { A, B }"), Vec::<String>::new());
    assert!(!ranges("const f = (function () { type T = number; return 1; }: any);").is_empty());
  }
}
