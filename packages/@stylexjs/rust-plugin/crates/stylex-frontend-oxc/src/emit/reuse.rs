//! Reuse of authored source inside printed nodes (the root crate's
//! `source_regions.rs`, `TypedSourceReuse`): a subtree of the new node that
//! keeps a real span and equals the authored subtree at that span (same
//! content, same spans) is copied from the source instead of printed.
//!
//! Expressions copied into a slot that takes any assignment expression (an
//! argument, array element, property value, initializer or JSX container)
//! are copied bare; elsewhere they are parenthesized, as today. A link of an
//! optional chain in callee or object position is never copied (it would no
//! longer short-circuit); its parts are.

use std::ops::Range;

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

use super::same;
use oxc_allocator::GetAddress;

use crate::print_oxc::{Reuse, ReuseKind, address_of, is_dummy};

/// The authored node a printed node replaces (where reused subtrees are
/// looked up).
#[derive(Clone, Copy)]
pub(crate) enum Old<'b, 'a> {
  Expr(&'b Expression<'a>),
  Opening(&'b JSXOpeningElement<'a>),
  Attr(&'b JSXAttributeItem<'a>),
}

/// The new node printed.
#[derive(Clone, Copy)]
pub(crate) enum New<'b, 'a> {
  Expr(&'b Expression<'a>),
  Attr(&'b JSXAttributeItem<'a>),
}

pub(crate) struct Planned {
  /// The chosen copies. What the printer really wrote of them is
  /// [`Reuse::written`].
  pub(crate) reuse: Reuse,
}

/// Chooses the subtrees of `new` to copy from `source`.
pub(crate) fn plan(
  source: &str,
  comments: &[Range<usize>],
  old: Old<'_, '_>,
  new: New<'_, '_>,
) -> Planned {
  let mut walker = Walker {
    source,
    comments,
    old,
    reuse: Reuse::default(),
    reused: Vec::new(),
    any_slot: false,
    chain_position: false,
  };
  match new {
    New::Expr(e) => walker.visit_expression(e),
    New::Attr(a) => walker.visit_jsx_attribute_item(a),
  }
  Planned {
    reuse: walker.reuse,
  }
}

fn cannot_hold(span: Span, needle: Span) -> bool {
  !is_dummy(span) && (span.start > needle.start || span.end < needle.end)
}

fn range(span: Span) -> Range<usize> {
  span.start as usize..span.end as usize
}

/// Whether `e` is part of an optional chain that continues past it: a
/// chain, or a link at or past a `?.` (the IR's `OptChain`).
fn continues_optional_chain(e: &Expression<'_>) -> bool {
  match e {
    Expression::ChainExpression(_) => true,
    Expression::StaticMemberExpression(m) => m.optional || continues_optional_chain(&m.object),
    Expression::ComputedMemberExpression(m) => m.optional || continues_optional_chain(&m.object),
    Expression::PrivateFieldExpression(m) => m.optional || continues_optional_chain(&m.object),
    Expression::TSNonNullExpression(n) => continues_optional_chain(&n.expression),
    Expression::CallExpression(c) => c.optional || continues_optional_chain(&c.callee),
    _ => false,
  }
}

/// A pattern as the IR keeps it: the pattern, its annotation, the optional
/// mark, and the default of a parameter (an IR `AssignPat`).
#[derive(Clone, Copy)]
struct PatRef<'b, 'a> {
  pat: &'b BindingPattern<'a>,
  ann: Option<&'b TSTypeAnnotation<'a>>,
  optional: bool,
}

impl PatRef<'_, '_> {
  fn span(&self) -> Span {
    self.pat.span()
  }

  /// The source range the IR finder copies: the pattern through its
  /// annotation, and through the `?` of an unannotated optional arrow
  /// parameter (whose span covers it in the oxc front end's lowering;
  /// other parameters' do not, and SWC's parser leaves the `?` out).
  fn range(&self, source: &str, comments: &[Range<usize>], arrow: bool) -> Range<usize> {
    let span = self.pat.span();
    let mut end = self.ann.map_or(span.end, |ann| ann.span.end.max(span.end)) as usize;
    if arrow && self.optional && self.ann.is_none() && self.pat.is_binding_identifier() {
      // The next token, past white space and comments, as the lowering
      // reads it.
      let mut at = end;
      loop {
        if let Some(c) = source[at..].chars().next()
          && c.is_whitespace()
        {
          at += c.len_utf8();
        } else if let Some(comment) = comments.iter().find(|c| c.start == at) {
          at = comment.end;
        } else {
          break;
        }
      }
      if source[at..].starts_with('?') {
        end = at + 1;
      }
    }
    span.start as usize..end
  }
}

enum Needle<'n, 'b, 'a> {
  Expr(&'n Expression<'a>),
  Pat(PatRef<'b, 'a>),
  Param(&'n FormalParameter<'a>),
  Type(&'n TSType<'a>),
  Stmt(&'n Statement<'a>),
  Directive(&'n Directive<'a>),
  TypeParams(&'n TSTypeParameterDeclaration<'a>),
}

struct Finder<'n, 'b, 'a, 's> {
  needle: Needle<'n, 'b, 'a>,
  span: Span,
  source: &'s str,
  comments: &'s [Range<usize>],
  found: Option<Range<usize>>,
  /// Visiting an arrow's parameters.
  arrow_params: bool,
}

impl Finder<'_, '_, '_, '_> {
  fn pat(&mut self, candidate: PatRef<'_, '_>) {
    if self.found.is_some() {
      return;
    }
    if let Needle::Pat(needle) = &self.needle
      && candidate.span() == self.span
      && same::same_pat(
        (candidate.pat, candidate.ann, candidate.optional),
        (needle.pat, needle.ann, needle.optional),
      )
    {
      self.found = Some(candidate.range(self.source, self.comments, self.arrow_params));
    }
  }

  fn nested_pats(&mut self, pat: &BindingPattern<'_>) {
    match pat {
      BindingPattern::BindingIdentifier(_) => {},
      BindingPattern::ObjectPattern(o) => {
        for prop in &o.properties {
          self.pat(PatRef {
            pat: &prop.value,
            ann: None,
            optional: false,
          });
          self.nested_pats(&prop.value);
        }
        if let Some(rest) = &o.rest {
          self.pat(PatRef {
            pat: &rest.argument,
            ann: None,
            optional: false,
          });
          self.nested_pats(&rest.argument);
        }
      },
      BindingPattern::ArrayPattern(a) => {
        for el in a.elements.iter().flatten() {
          self.pat(PatRef {
            pat: el,
            ann: None,
            optional: false,
          });
          self.nested_pats(el);
        }
        if let Some(rest) = &a.rest {
          self.pat(PatRef {
            pat: &rest.argument,
            ann: None,
            optional: false,
          });
          self.nested_pats(&rest.argument);
        }
      },
      BindingPattern::AssignmentPattern(a) => {
        self.pat(PatRef {
          pat: &a.left,
          ann: None,
          optional: false,
        });
        self.nested_pats(&a.left);
      },
    }
  }
}

impl<'a> Visit<'a> for Finder<'_, '_, '_, '_> {
  // Destructuring keys are `PropName`s in the IR, not expressions.
  fn visit_binding_property(&mut self, it: &BindingProperty<'a>) {
    if it.computed {
      self.visit_property_key(&it.key);
    }
    self.visit_binding_pattern(&it.value);
  }

  fn visit_assignment_target_property_property(
    &mut self,
    it: &AssignmentTargetPropertyProperty<'a>,
  ) {
    if it.computed {
      self.visit_property_key(&it.name);
    }
    self.visit_assignment_target_maybe_default(&it.binding);
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    let saved = std::mem::replace(&mut self.arrow_params, true);
    self.visit_formal_parameters(&it.params);
    self.arrow_params = saved;
    if let Some(tp) = &it.type_parameters {
      self.visit_ts_type_parameter_declaration(tp);
    }
    if let Some(ret) = &it.return_type {
      self.visit_ts_type_annotation(ret);
    }
    match &it.body {
      ArrowFunctionBody::FunctionBody(body) => self.visit_function_body(body),
      body => self.visit_expression(body.to_expression()),
    }
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    let saved = std::mem::replace(&mut self.arrow_params, false);
    walk::walk_function(self, it, flags);
    self.arrow_params = saved;
  }

  fn visit_expression(&mut self, it: &Expression<'a>) {
    if self.found.is_some() || cannot_hold(it.span(), self.span) {
      return;
    }
    if let Needle::Expr(needle) = &self.needle
      && it.span() == self.span
      && same::same_expr(it, needle)
    {
      self.found = Some(range(it.span()));
      return;
    }
    walk::walk_expression(self, it);
  }

  fn visit_ts_type(&mut self, it: &TSType<'a>) {
    if self.found.is_some() {
      return;
    }
    if let Needle::Type(needle) = &self.needle
      && it.span() == self.span
      && same::same_type(it, needle)
    {
      self.found = Some(range(it.span()));
      return;
    }
    walk::walk_ts_type(self, it);
  }

  fn visit_ts_type_parameter_declaration(&mut self, it: &TSTypeParameterDeclaration<'a>) {
    if self.found.is_some() {
      return;
    }
    if let Needle::TypeParams(needle) = &self.needle
      && it.span == self.span
      && same::same_type_params(it, needle)
    {
      self.found = Some(range(it.span));
      return;
    }
    walk::walk_ts_type_parameter_declaration(self, it);
  }

  fn visit_statement(&mut self, it: &Statement<'a>) {
    if self.found.is_some() {
      return;
    }
    if let Needle::Stmt(needle) = &self.needle
      && it.span() == self.span
      && same::same_stmt(it, needle)
    {
      let mut found = range(it.span());
      let extends = matches!(
        it,
        Statement::ExpressionStatement(_)
          | Statement::ReturnStatement(_)
          | Statement::ThrowStatement(_)
          | Statement::BreakStatement(_)
          | Statement::ContinueStatement(_)
          | Statement::DebuggerStatement(_)
          | Statement::DoWhileStatement(_)
          | Statement::TSTypeAliasDeclaration(_)
      ) || matches!(it, Statement::VariableDeclaration(v) if !v.kind.is_using());
      if extends && self.source[found.end..].starts_with(';') {
        found.end += 1;
      }
      self.found = Some(found);
      return;
    }
    walk::walk_statement(self, it);
  }

  fn visit_directive(&mut self, it: &Directive<'a>) {
    if self.found.is_none()
      && let Needle::Directive(needle) = &self.needle
      && it.span == self.span
      && oxc_span::ContentEq::content_eq(it, *needle)
      && same::directive_spans(it) == same::directive_spans(needle)
    {
      let mut found = range(it.span);
      if self.source[found.end..].starts_with(';') {
        found.end += 1;
      }
      self.found = Some(found);
    }
  }

  fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
    self.pat(PatRef {
      pat: &it.id,
      ann: it.type_annotation.as_deref(),
      optional: false,
    });
    self.nested_pats(&it.id);
    walk::walk_variable_declarator(self, it);
  }

  fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
    // A shorthand's name and a non-computed key are not expressions in the
    // IR (`Prop::Shorthand`, `PropName`).
    if it.shorthand {
      return;
    }
    if it.computed {
      self.visit_property_key(&it.key);
    }
    self.visit_expression(&it.value);
  }

  fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
    self.visit_decorators(&it.decorators);
    if it.computed {
      self.visit_property_key(&it.key);
    }
    if let Some(value) = &it.value {
      self.visit_expression(value);
    }
  }

  fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
    self.visit_decorators(&it.decorators);
    if it.computed {
      self.visit_property_key(&it.key);
    }
    self.visit_function(&it.value, oxc_syntax::scope::ScopeFlags::empty());
  }

  fn visit_accessor_property(&mut self, it: &AccessorProperty<'a>) {
    self.visit_decorators(&it.decorators);
    if it.computed {
      self.visit_property_key(&it.key);
    }
    if let Some(value) = &it.value {
      self.visit_expression(value);
    }
  }

  fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
    if self.found.is_none()
      && let Needle::Param(needle) = &self.needle
      && let (Some(init), Some(needle_init)) = (&it.initializer, &needle.initializer)
      && Span::new(it.pattern.span().start, init.span().end) == self.span
      && same::same_pat(
        (&it.pattern, it.type_annotation.as_deref(), it.optional),
        (
          &needle.pattern,
          needle.type_annotation.as_deref(),
          needle.optional,
        ),
      )
      && same::same_expr(init, needle_init)
    {
      self.found = Some(self.span.start as usize..self.span.end as usize);
      return;
    }
    self.pat(PatRef {
      pat: &it.pattern,
      ann: it.type_annotation.as_deref(),
      optional: it.optional,
    });
    self.nested_pats(&it.pattern);
    walk::walk_formal_parameter(self, it);
  }

  fn visit_formal_parameter_rest(&mut self, it: &FormalParameterRest<'a>) {
    self.pat(PatRef {
      pat: &it.rest.argument,
      ann: None,
      optional: false,
    });
    self.nested_pats(&it.rest.argument);
    walk::walk_formal_parameter_rest(self, it);
  }

  fn visit_catch_parameter(&mut self, it: &CatchParameter<'a>) {
    self.pat(PatRef {
      pat: &it.pattern,
      ann: it.type_annotation.as_deref(),
      optional: false,
    });
    self.nested_pats(&it.pattern);
    walk::walk_catch_parameter(self, it);
  }
}

struct Walker<'b, 'a, 's> {
  source: &'s str,
  comments: &'s [Range<usize>],
  old: Old<'b, 'a>,
  reuse: Reuse,
  reused: Vec<Range<usize>>,
  any_slot: bool,
  chain_position: bool,
}

impl<'a> Walker<'_, 'a, '_> {
  fn find(&self, needle: Needle<'_, '_, 'a>, span: Span) -> Option<Range<usize>> {
    let mut finder = Finder {
      needle,
      span,
      source: self.source,
      comments: self.comments,
      found: None,
      arrow_params: false,
    };
    match self.old {
      Old::Expr(e) => finder.visit_expression(e),
      Old::Opening(o) => finder.visit_jsx_opening_element(o),
      Old::Attr(a) => finder.visit_jsx_attribute_item(a),
    }
    finder.found
  }

  fn available(&self, span: Span) -> bool {
    let r = range(span);
    r.end <= self.source.len()
      && !self
        .reused
        .iter()
        .any(|used| used.start < r.end && r.start < used.end)
  }

  fn take(
    &mut self,
    kind: ReuseKind,
    node: oxc_allocator::Address,
    found: Range<usize>,
    parenthesize: bool,
  ) {
    let raw = &self.source[found.clone()];
    let text = if parenthesize {
      format!("({raw})")
    } else {
      raw.to_owned()
    };
    self.reused.push(found.clone());
    self.reuse.insert_from(kind, node, text, found);
  }

  fn slot(&mut self, e: &Expression<'a>) {
    self.any_slot = true;
    self.visit_expression(e);
    self.any_slot = false;
  }

  /// `visit_mut_pat` for a pattern position.
  fn pat(&mut self, p: PatRef<'_, 'a>) {
    let span = p.span();
    if !is_dummy(span)
      && self.available(span)
      && let Some(found) = self.find(Needle::Pat(PatRef { ..p }), span)
    {
      self.take(ReuseKind::Pat, p.pat.address(), found, false);
      return;
    }
    self.pat_children(p.pat);
    if let Some(ann) = p.ann {
      self.visit_ts_type_annotation(ann);
    }
  }

  fn pat_children(&mut self, pat: &BindingPattern<'a>) {
    let plain = |pat| PatRef {
      pat,
      ann: None,
      optional: false,
    };
    match pat {
      BindingPattern::BindingIdentifier(_) => {},
      BindingPattern::ObjectPattern(o) => {
        for prop in &o.properties {
          if prop.shorthand {
            if let BindingPattern::AssignmentPattern(a) = &prop.value {
              self.visit_expression(&a.right);
            }
            continue;
          }
          if prop.computed
            && let Some(key) = prop.key.as_expression()
          {
            self.visit_expression(key);
          }
          self.pat(plain(&prop.value));
        }
        if let Some(rest) = &o.rest {
          self.pat(plain(&rest.argument));
        }
      },
      BindingPattern::ArrayPattern(a) => {
        for el in a.elements.iter().flatten() {
          self.pat(plain(el));
        }
        if let Some(rest) = &a.rest {
          self.pat(plain(&rest.argument));
        }
      },
      BindingPattern::AssignmentPattern(a) => {
        self.pat(plain(&a.left));
        self.visit_expression(&a.right);
      },
    }
  }

  fn param(&mut self, p: &FormalParameter<'a>) {
    self.visit_decorators(&p.decorators);
    if let Some(init) = &p.initializer {
      let span = Span::new(p.pattern.span().start, init.span().end);
      if !is_dummy(p.pattern.span())
        && self.available(span)
        && let Some(found) = self.find(Needle::Param(p), span)
      {
        self.take(ReuseKind::Pat, address_of(p), found, false);
        return;
      }
    }
    self.pat(PatRef {
      pat: &p.pattern,
      ann: p.type_annotation.as_deref(),
      optional: p.optional,
    });
    if let Some(init) = &p.initializer {
      self.visit_expression(init);
    }
  }

  fn params(&mut self, params: &FormalParameters<'a>) {
    for p in &params.items {
      self.param(p);
    }
    if let Some(rest) = &params.rest {
      self.visit_decorators(&rest.decorators);
      // The Flow front end gives the argument SWC's span, which runs through
      // the annotation (and in an arrow from the `...`). The printer writes
      // the `...` and the annotation itself, so such an argument is printed,
      // not copied.
      let argument = rest.rest.argument.span();
      let past_annotation = rest
        .type_annotation
        .as_ref()
        .is_some_and(|ann| argument.end > ann.span.start);
      if !past_annotation && argument.start >= rest.rest.span.start + 3 {
        self.pat(PatRef {
          pat: &rest.rest.argument,
          ann: None,
          optional: false,
        });
      }
      if let Some(ann) = &rest.type_annotation {
        self.visit_ts_type_annotation(ann);
      }
    }
  }
}

impl<'a> Visit<'a> for Walker<'_, 'a, '_> {
  fn visit_expression(&mut self, it: &Expression<'a>) {
    let any_slot = std::mem::take(&mut self.any_slot);
    let chain_position = std::mem::take(&mut self.chain_position);
    let chain_link = chain_position && continues_optional_chain(it);
    if chain_link && matches!(it, Expression::TSNonNullExpression(_)) {
      self.chain_position = true;
    }
    let span = it.span();
    if !chain_link
      && !is_dummy(span)
      && self.available(span)
      && let Some(found) = self.find(Needle::Expr(it), span)
    {
      let parenthesize = !any_slot || matches!(it, Expression::SequenceExpression(_));
      self.take(ReuseKind::Expr, it.address(), found, parenthesize);
      return;
    }
    walk::walk_expression(self, it);
  }

  // `walk_arguments` (a `new` expression's) does not go through
  // `visit_argument`.
  fn visit_arguments(&mut self, it: &oxc_allocator::Vec<'a, Argument<'a>>) {
    for argument in it {
      self.visit_argument(argument);
    }
  }

  fn visit_argument(&mut self, it: &Argument<'a>) {
    match it {
      Argument::SpreadElement(s) => self.slot(&s.argument),
      _ => self.slot(it.to_expression()),
    }
  }

  fn visit_array_expression_element(&mut self, it: &ArrayExpressionElement<'a>) {
    match it {
      ArrayExpressionElement::SpreadElement(s) => self.slot(&s.argument),
      ArrayExpressionElement::Elision(_) => {},
      _ => self.slot(it.to_expression()),
    }
  }

  fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
    if it.shorthand {
      return;
    }
    if it.computed
      && let Some(key) = it.key.as_expression()
    {
      self.visit_expression(key);
    }
    if it.kind == PropertyKind::Init && !it.method {
      self.slot(&it.value);
    } else if let Expression::FunctionExpression(function) = &it.value {
      // A method's or accessor's function is written after its key: its
      // text from the type parameters or parameters on, copied bare, or its
      // parts. The function's span starts at the parameters; type
      // parameters come before them.
      let span = function.span;
      let start = function
        .type_parameters
        .as_ref()
        .map_or(span.start, |tp| tp.span.start);
      let whole = start as usize..span.end as usize;
      if !is_dummy(span)
        && start <= span.start
        && self.available(Span::new(start, span.end))
        && let Some(found) = self.find(Needle::Expr(&it.value), span)
        && found == range(span)
        && self.source[whole.clone()].starts_with(['(', '<'])
      {
        self.take(ReuseKind::Expr, it.value.address(), whole, false);
      } else {
        self.visit_function(function, ScopeFlags::Function);
      }
    } else {
      self.visit_expression(&it.value);
    }
  }

  fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
    self.pat(PatRef {
      pat: &it.id,
      ann: it.type_annotation.as_deref(),
      optional: false,
    });
    if let Some(init) = &it.init {
      self.slot(init);
    }
  }

  fn visit_jsx_expression_container(&mut self, it: &JSXExpressionContainer<'a>) {
    if let Some(e) = it.expression.as_expression() {
      self.slot(e);
    }
  }

  fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
    self.chain_position = true;
    self.visit_expression(&it.object);
  }

  fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
    self.chain_position = true;
    self.visit_expression(&it.object);
    self.visit_expression(&it.expression);
  }

  fn visit_private_field_expression(&mut self, it: &PrivateFieldExpression<'a>) {
    self.chain_position = true;
    self.visit_expression(&it.object);
  }

  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    if !matches!(it.callee, Expression::Super(_)) {
      self.chain_position = true;
    }
    self.visit_expression(&it.callee);
    for arg in &it.arguments {
      self.visit_argument(arg);
    }
    if let Some(args) = &it.type_arguments {
      self.visit_ts_type_parameter_instantiation(args);
    }
  }

  fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
    self.slot(&it.source);
    if let Some(options) = &it.options {
      self.slot(options);
    }
  }

  fn visit_function(&mut self, it: &Function<'a>, _: ScopeFlags) {
    self.params(&it.params);
    if let Some(body) = &it.body {
      self.visit_function_body(body);
    }
    if let Some(tp) = &it.type_parameters {
      self.visit_ts_type_parameter_declaration(tp);
    }
    if let Some(ret) = &it.return_type {
      self.visit_ts_type_annotation(ret);
    }
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    self.params(&it.params);
    match &it.body {
      ArrowFunctionBody::FunctionBody(body) => self.visit_function_body(body),
      body => self.visit_expression(body.to_expression()),
    }
    if let Some(tp) = &it.type_parameters {
      self.visit_ts_type_parameter_declaration(tp);
    }
    if let Some(ret) = &it.return_type {
      self.visit_ts_type_annotation(ret);
    }
  }

  fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
    if let Some(param) = &it.param {
      self.pat(PatRef {
        pat: &param.pattern,
        ann: param.type_annotation.as_deref(),
        optional: false,
      });
    }
    self.visit_block_statement(&it.body);
  }

  fn visit_ts_type(&mut self, it: &TSType<'a>) {
    let span = it.span();
    if !is_dummy(span)
      && self.available(span)
      && let Some(found) = self.find(Needle::Type(it), span)
    {
      self.take(ReuseKind::Type, it.address(), found, false);
      return;
    }
    walk::walk_ts_type(self, it);
  }

  fn visit_ts_type_parameter_declaration(&mut self, it: &TSTypeParameterDeclaration<'a>) {
    if !is_dummy(it.span)
      && self.available(it.span)
      && let Some(found) = self.find(Needle::TypeParams(it), it.span)
    {
      self.take(ReuseKind::TypeParams, address_of(it), found, false);
      return;
    }
    walk::walk_ts_type_parameter_declaration(self, it);
  }

  fn visit_statement(&mut self, it: &Statement<'a>) {
    let span = it.span();
    // The Flow front end's `;` guards stand on blanked text: their source is
    // not a `;`, so it is never copied for them.
    let synthetic = matches!(it, Statement::EmptyStatement(_))
      && self.source.as_bytes().get(span.start as usize) != Some(&b';');
    if !is_dummy(span)
      && !synthetic
      && self.available(span)
      && let Some(found) = self.find(Needle::Stmt(it), span)
    {
      self.take(ReuseKind::Stmt, it.address(), found, false);
      return;
    }
    walk::walk_statement(self, it);
  }

  fn visit_directive(&mut self, it: &Directive<'a>) {
    if !is_dummy(it.span)
      && self.available(it.span)
      && let Some(found) = self.find(Needle::Directive(it), it.span)
    {
      self.take(ReuseKind::Stmt, address_of(it), found, false);
    }
  }
}
