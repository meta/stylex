//! Equality of oxc subtrees as the IR emitter compares SWC nodes: same
//! content (`ContentEq`, which skips spans and `raw`), the same spans at
//! every node, and the same identifier contexts (SWC's `==` compares spans
//! and `SyntaxContext`s too). A context is read from the identifier's
//! semantic-id cell: `reference_id` of a reference, `symbol_id` of a
//! binding (see `emit::Edit`).

use oxc_ast::ast::*;
use oxc_ast_visit::Visit;
use oxc_span::{ContentEq, Span};

/// Spans of every node, the context cell of every identifier and the `raw`
/// of every literal (which `ContentEq` skips and SWC's `==` compares), in
/// visit order.
#[derive(Default, PartialEq, Eq)]
pub(crate) struct Spans(
  pub(crate) Vec<Span>,
  pub(crate) Vec<Option<u32>>,
  pub(crate) Vec<Option<String>>,
);

impl<'a> Visit<'a> for Spans {
  fn visit_span(&mut self, span: &Span) {
    self.0.push(*span);
  }

  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    self
      .1
      .push(it.reference_id.get().map(|id| id.index() as u32));
    self.0.push(it.span);
  }

  fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
    self.1.push(it.symbol_id.get().map(|id| id.index() as u32));
    self.0.push(it.span);
  }

  fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
    self.2.push(it.raw.map(|raw| raw.to_string()));
    self.0.push(it.span);
  }

  fn visit_numeric_literal(&mut self, it: &NumericLiteral<'a>) {
    self.2.push(it.raw.map(|raw| raw.to_string()));
    self.0.push(it.span);
  }

  fn visit_big_int_literal(&mut self, it: &BigIntLiteral<'a>) {
    self.2.push(it.raw.map(|raw| raw.to_string()));
    self.0.push(it.span);
  }

  fn visit_reg_exp_literal(&mut self, it: &RegExpLiteral<'a>) {
    self.2.push(it.raw.map(|raw| raw.to_string()));
    self.0.push(it.span);
  }

  fn visit_jsx_text(&mut self, it: &JSXText<'a>) {
    self.2.push(it.raw.map(|raw| raw.to_string()));
    self.0.push(it.span);
  }
}

macro_rules! spans_of {
  ($name:ident, $ty:ident, $visit:ident) => {
    pub(crate) fn $name(node: &$ty<'_>) -> Spans {
      let mut spans = Spans::default();
      spans.$visit(node);
      spans
    }
  };
}

spans_of!(expr_spans, Expression, visit_expression);
spans_of!(stmt_spans, Statement, visit_statement);
spans_of!(pat_spans, BindingPattern, visit_binding_pattern);
spans_of!(type_spans, TSType, visit_ts_type);
spans_of!(
  type_params_spans,
  TSTypeParameterDeclaration,
  visit_ts_type_parameter_declaration
);
spans_of!(jsx_attr_spans, JSXAttributeItem, visit_jsx_attribute_item);
spans_of!(annotation_spans, TSTypeAnnotation, visit_ts_type_annotation);
spans_of!(directive_spans, Directive, visit_directive);

/// Clears oxc's optimizer hints (`pure` on calls and `new`, `pure` and
/// `pife` on functions), which the IR does not have.
pub(crate) struct ClearHints;

impl<'a> oxc_ast_visit::VisitMut<'a> for ClearHints {
  fn visit_call_expression(&mut self, it: &mut CallExpression<'a>) {
    it.pure = false;
    oxc_ast_visit::walk_mut::walk_call_expression(self, it);
  }
  fn visit_new_expression(&mut self, it: &mut NewExpression<'a>) {
    it.pure = false;
    oxc_ast_visit::walk_mut::walk_new_expression(self, it);
  }
  fn visit_function(&mut self, it: &mut Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
    it.pure = false;
    it.pife = false;
    oxc_ast_visit::walk_mut::walk_function(self, it, flags);
  }
  fn visit_arrow_function_expression(&mut self, it: &mut ArrowFunctionExpression<'a>) {
    it.pure = false;
    it.pife = false;
    oxc_ast_visit::walk_mut::walk_arrow_function_expression(self, it);
  }
}

#[derive(Default)]
struct HasHints(bool);

impl<'a> Visit<'a> for HasHints {
  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    self.0 |= it.pure;
    oxc_ast_visit::walk::walk_call_expression(self, it);
  }
  fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
    self.0 |= it.pure;
    oxc_ast_visit::walk::walk_new_expression(self, it);
  }
  fn visit_function(&mut self, it: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
    self.0 |= it.pure || it.pife;
    oxc_ast_visit::walk::walk_function(self, it, flags);
  }
  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    self.0 |= it.pure || it.pife;
    oxc_ast_visit::walk::walk_arrow_function_expression(self, it);
  }
}

/// `ContentEq` without the optimizer hints (cloning only when a hint is
/// set on either side).
macro_rules! content_eq_hintless {
  ($name:ident, $ty:ident, $visit:ident) => {
    pub(crate) fn $name(a: &$ty<'_>, b: &$ty<'_>) -> bool {
      use oxc_allocator::CloneIn;
      use oxc_ast_visit::VisitMut;
      if a.content_eq(b) {
        return true;
      }
      let mut hints = HasHints::default();
      Visit::$visit(&mut hints, a);
      Visit::$visit(&mut hints, b);
      if !hints.0 {
        return false;
      }
      let scratch = oxc_allocator::Allocator::default();
      let mut a = a.clone_in(&scratch);
      let mut b = b.clone_in(&scratch);
      ClearHints.$visit(&mut a);
      ClearHints.$visit(&mut b);
      a.content_eq(&b)
    }
  };
}

content_eq_hintless!(expr_eq, Expression, visit_expression);
content_eq_hintless!(stmt_eq, Statement, visit_statement);
content_eq_hintless!(jsx_attr_eq, JSXAttributeItem, visit_jsx_attribute_item);
content_eq_hintless!(jsx_child_eq, JSXChild, visit_jsx_child);
content_eq_hintless!(pat_eq, BindingPattern, visit_binding_pattern);
content_eq_hintless!(member_eq, ObjectPropertyKind, visit_object_property_kind);

pub(crate) fn same_expr(a: &Expression<'_>, b: &Expression<'_>) -> bool {
  expr_spans(a) == expr_spans(b) && expr_eq(a, b)
}

pub(crate) fn same_stmt(a: &Statement<'_>, b: &Statement<'_>) -> bool {
  stmt_spans(a) == stmt_spans(b) && stmt_eq(a, b)
}

pub(crate) fn same_member(a: &ObjectPropertyKind<'_>, b: &ObjectPropertyKind<'_>) -> bool {
  object_member_spans(a) == object_member_spans(b) && member_eq(a, b)
}

pub(crate) fn same_type(a: &TSType<'_>, b: &TSType<'_>) -> bool {
  a.content_eq(b) && type_spans(a) == type_spans(b)
}

pub(crate) fn same_type_params(
  a: &TSTypeParameterDeclaration<'_>,
  b: &TSTypeParameterDeclaration<'_>,
) -> bool {
  a.content_eq(b) && type_params_spans(a) == type_params_spans(b)
}

pub(crate) fn same_jsx_attr(a: &JSXAttributeItem<'_>, b: &JSXAttributeItem<'_>) -> bool {
  jsx_attr_spans(a) == jsx_attr_spans(b) && jsx_attr_eq(a, b)
}

pub(crate) fn same_opt<T>(a: Option<&T>, b: Option<&T>, same: impl Fn(&T, &T) -> bool) -> bool {
  match (a, b) {
    (None, None) => true,
    (Some(a), Some(b)) => same(a, b),
    _ => false,
  }
}

pub(crate) fn same_annotation(
  a: Option<&TSTypeAnnotation<'_>>,
  b: Option<&TSTypeAnnotation<'_>>,
) -> bool {
  same_opt(a, b, |a, b| {
    a.content_eq(b) && annotation_spans(a) == annotation_spans(b)
  })
}

/// A binding pattern with its annotation and optional mark (an IR `Pat`).
pub(crate) fn same_pat(
  a: (&BindingPattern<'_>, Option<&TSTypeAnnotation<'_>>, bool),
  b: (&BindingPattern<'_>, Option<&TSTypeAnnotation<'_>>, bool),
) -> bool {
  a.2 == b.2 && pat_spans(a.0) == pat_spans(b.0) && pat_eq(a.0, b.0) && same_annotation(a.1, b.1)
}

spans_of!(
  object_member_spans,
  ObjectPropertyKind,
  visit_object_property_kind
);
spans_of!(jsx_child_spans, JSXChild, visit_jsx_child);
spans_of!(params_spans, FormalParameters, visit_formal_parameters);
spans_of!(element_name_spans, JSXElementName, visit_jsx_element_name);
spans_of!(attr_name_spans, JSXAttributeName, visit_jsx_attribute_name);
spans_of!(
  type_args_spans,
  TSTypeParameterInstantiation,
  visit_ts_type_parameter_instantiation
);

pub(crate) fn jsx_attr_name_eq(a: &JSXAttributeName<'_>, b: &JSXAttributeName<'_>) -> bool {
  a.content_eq(b) && attr_name_spans(a) == attr_name_spans(b)
}

pub(crate) fn same_jsx_child(a: &JSXChild<'_>, b: &JSXChild<'_>) -> bool {
  jsx_child_spans(a) == jsx_child_spans(b) && jsx_child_eq(a, b)
}

fn same_element_name(a: &JSXElementName<'_>, b: &JSXElementName<'_>) -> bool {
  a.content_eq(b) && element_name_spans(a) == element_name_spans(b)
}

fn same_type_args(
  a: Option<&TSTypeParameterInstantiation<'_>>,
  b: Option<&TSTypeParameterInstantiation<'_>>,
) -> bool {
  same_opt(a, b, |a, b| {
    a.content_eq(b) && type_args_spans(a) == type_args_spans(b)
  })
}

/// The IR's checks before planning a JSX element's attributes: same name
/// and type arguments (self-closing is compared through the closing tag).
pub(crate) fn same_opening_header(a: &JSXOpeningElement<'_>, b: &JSXOpeningElement<'_>) -> bool {
  same_element_name(&a.name, &b.name)
    && same_type_args(a.type_arguments.as_deref(), b.type_arguments.as_deref())
}

pub(crate) fn same_closing(
  a: Option<&JSXClosingElement<'_>>,
  b: Option<&JSXClosingElement<'_>>,
) -> bool {
  same_opt(a, b, |a, b| {
    a.span == b.span && same_element_name(&a.name, &b.name)
  })
}

/// `arrow_header(a) == arrow_header(b)`: everything but the body.
pub(crate) fn same_arrow_header(
  a: &ArrowFunctionExpression<'_>,
  b: &ArrowFunctionExpression<'_>,
) -> bool {
  a.span == b.span
    && a.r#async == b.r#async
    && a.params.content_eq(&b.params)
    && params_spans(&a.params) == params_spans(&b.params)
    && same_opt(
      a.type_parameters.as_deref(),
      b.type_parameters.as_deref(),
      same_type_params,
    )
    && same_annotation(a.return_type.as_deref(), b.return_type.as_deref())
}

/// `function_headers_equal`: everything of a function but its body.
pub(crate) fn same_function_header(a: &Function<'_>, b: &Function<'_>) -> bool {
  a.span == b.span
    && a.r#async == b.r#async
    && a.generator == b.generator
    && a.params.content_eq(&b.params)
    && params_spans(&a.params) == params_spans(&b.params)
    && same_opt(a.this_param.as_deref(), b.this_param.as_deref(), |x, y| {
      x.content_eq(y)
        && x.span == y.span
        && same_annotation(x.type_annotation.as_deref(), y.type_annotation.as_deref())
    })
    && same_opt(
      a.type_parameters.as_deref(),
      b.type_parameters.as_deref(),
      same_type_params,
    )
    && same_annotation(a.return_type.as_deref(), b.return_type.as_deref())
}
spans_of!(key_spans, PropertyKey, visit_property_key);
