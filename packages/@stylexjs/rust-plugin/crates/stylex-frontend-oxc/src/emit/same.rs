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

pub(crate) fn same_expr(a: &Expression<'_>, b: &Expression<'_>) -> bool {
  a.content_eq(b) && expr_spans(a) == expr_spans(b)
}

pub(crate) fn same_stmt(a: &Statement<'_>, b: &Statement<'_>) -> bool {
  a.content_eq(b) && stmt_spans(a) == stmt_spans(b)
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
  a.content_eq(b) && jsx_attr_spans(a) == jsx_attr_spans(b)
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
  a.2 == b.2 && a.0.content_eq(b.0) && pat_spans(a.0) == pat_spans(b.0) && same_annotation(a.1, b.1)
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
  a.content_eq(b) && jsx_child_spans(a) == jsx_child_spans(b)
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
