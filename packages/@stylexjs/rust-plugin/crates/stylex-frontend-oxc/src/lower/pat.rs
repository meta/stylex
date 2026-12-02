//! Lowering: binding patterns.

use oxc_ast::ast;
use swc_core::ecma::ast as ir;

use super::{LResult, Lowerer};

/// Where a binding pattern appears, for SWC's span rules.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatCtx {
  Plain,
  /// Function, method, constructor or signature parameter.
  Param,
  /// Arrow function parameter.
  Arrow,
}

impl Lowerer<'_> {
  /// Lowers a binding pattern. `type_ann` and `optional` belong to the
  /// pattern in the IR (`a?: T`), while oxc keeps them on the declarator or
  /// parameter.
  pub(crate) fn lower_binding_pattern(
    &mut self,
    pattern: &ast::BindingPattern<'_>,
    type_ann: Option<&ast::TSTypeAnnotation<'_>>,
    optional: bool,
  ) -> LResult<ir::Pat> {
    self.lower_binding_pattern_in(pattern, type_ann, optional, PatCtx::Plain)
  }

  /// Lowers a binding pattern in a parameter list. SWC spans annotated
  /// object and array patterns over their annotation, and in arrow
  /// parameters identifiers too (including `?`).
  pub(crate) fn lower_binding_pattern_in(
    &mut self,
    pattern: &ast::BindingPattern<'_>,
    type_ann_oxc: Option<&ast::TSTypeAnnotation<'_>>,
    optional: bool,
    ctx: PatCtx,
  ) -> LResult<ir::Pat> {
    let mut type_ann = match type_ann_oxc {
      Some(ann) => Some(Box::new(self.lower_type_ann(ann)?)),
      None => None,
    };
    let mut optional = optional;
    // Flow: the blanked annotation and `?`, as the SWC Flow parser keeps them.
    if type_ann_oxc.is_none()
      && !matches!(pattern, ast::BindingPattern::AssignmentPattern(_))
      && let Some((annotation, flow_optional)) =
        self.flow_annotation(oxc_span::GetSpan::span(pattern))
    {
      type_ann = annotation;
      optional |= flow_optional;
    }
    let start = oxc_span::GetSpan::span(pattern).start;
    let extended = type_ann_oxc
      .filter(|_| ctx != PatCtx::Plain)
      .map(|ann| self.span_of(start, ann.span.end));
    Ok(match pattern {
      ast::BindingPattern::BindingIdentifier(id) => {
        let mut ident = self.ident_binding(id);
        ident.optional = optional;
        if ctx == PatCtx::Arrow {
          if let Some(ann) = type_ann_oxc {
            ident.span = self.span_of(id.span.start, ann.span.end);
          } else if optional
            && let Some(q) = self
              .token_after(id.span.end)
              .filter(|t| self.token_text(t) == "?")
          {
            ident.span = self.span_of(id.span.start, q.end());
          }
        }
        ir::Pat::Ident(ir::BindingIdent {
          id: ident,
          type_ann,
        })
      },
      ast::BindingPattern::ObjectPattern(object) => {
        let mut pat = self.lower_object_pattern(object)?;
        pat.optional = optional;
        pat.type_ann = type_ann;
        if let Some(span) = extended {
          pat.span = span;
        }
        ir::Pat::Object(pat)
      },
      ast::BindingPattern::ArrayPattern(array) => {
        let mut pat = self.lower_array_pattern(array)?;
        pat.optional = optional;
        pat.type_ann = type_ann;
        if let Some(span) = extended {
          pat.span = span;
        }
        ir::Pat::Array(pat)
      },
      ast::BindingPattern::AssignmentPattern(assign) => ir::Pat::Assign(ir::AssignPat {
        span: self.span(assign.span),
        left: Box::new(self.lower_binding_pattern(&assign.left, None, false)?),
        right: self.lower_box_expr(&assign.right)?,
      }),
    })
  }

  /// A rest parameter. SWC spans it from `...` over its annotation; an
  /// unannotated arrow rest parameter is spanned like its binding.
  pub(crate) fn lower_rest_param_pat(
    &mut self,
    rest: &ast::FormalParameterRest<'_>,
    ctx: PatCtx,
  ) -> LResult<ir::RestPat> {
    let mut pat = self.lower_binding_rest(&rest.rest, rest.type_annotation.as_deref())?;
    if let Some(ann) = &rest.type_annotation {
      pat.span = self.span_of(rest.rest.span.start, ann.span.end);
    } else if ctx == PatCtx::Arrow {
      pat.span = self.span(oxc_span::GetSpan::span(&rest.rest.argument));
    }
    Ok(pat)
  }

  pub(crate) fn lower_binding_rest(
    &mut self,
    rest: &ast::BindingRestElement<'_>,
    type_ann: Option<&ast::TSTypeAnnotation<'_>>,
  ) -> LResult<ir::RestPat> {
    let mut arg = self.lower_binding_pattern(&rest.argument, None, false)?;
    let mut type_ann = match type_ann {
      Some(ann) => Some(Box::new(self.lower_type_ann(ann)?)),
      None => None,
    };
    // Flow `...x: T`: the SWC Flow parser puts the annotation on the rest
    // element, not on its argument.
    if type_ann.is_none() && self.flow.is_some() {
      type_ann = match &mut arg {
        ir::Pat::Ident(ident) => ident.type_ann.take(),
        ir::Pat::Object(object) => object.type_ann.take(),
        ir::Pat::Array(array) => array.type_ann.take(),
        _ => None,
      };
    }
    Ok(ir::RestPat {
      span: self.span(rest.span),
      dot3_token: self.span_of(rest.span.start, rest.span.start + 3),
      arg: Box::new(arg),
      type_ann,
    })
  }

  fn lower_object_pattern(&mut self, object: &ast::ObjectPattern<'_>) -> LResult<ir::ObjectPat> {
    let mut props = Vec::with_capacity(object.properties.len() + 1);
    for prop in &object.properties {
      props.push(self.lower_binding_property(prop)?);
    }
    if let Some(rest) = &object.rest {
      props.push(ir::ObjectPatProp::Rest(
        self.lower_binding_rest(rest, None)?,
      ));
    }
    Ok(ir::ObjectPat {
      span: self.span(object.span),
      props,
      optional: false,
      type_ann: None,
    })
  }

  fn lower_binding_property(
    &mut self,
    prop: &ast::BindingProperty<'_>,
  ) -> LResult<ir::ObjectPatProp> {
    if prop.shorthand {
      let (id, value) = match &prop.value {
        ast::BindingPattern::BindingIdentifier(id) => (id, None),
        ast::BindingPattern::AssignmentPattern(assign) => match &assign.left {
          ast::BindingPattern::BindingIdentifier(id) => {
            (id, Some(self.lower_box_expr(&assign.right)?))
          },
          _ => return Err(self.unsupported("shorthand pattern", prop.span)),
        },
        _ => return Err(self.unsupported("shorthand pattern", prop.span)),
      };
      return Ok(ir::ObjectPatProp::Assign(ir::AssignPatProp {
        span: self.span(prop.span),
        key: ir::BindingIdent {
          id: self.ident_binding(id),
          type_ann: None,
        },
        value,
      }));
    }
    Ok(ir::ObjectPatProp::KeyValue(ir::KeyValuePatProp {
      key: self.lower_prop_key(&prop.key, prop.computed)?,
      value: Box::new(self.lower_binding_pattern(&prop.value, None, false)?),
    }))
  }

  fn lower_array_pattern(&mut self, array: &ast::ArrayPattern<'_>) -> LResult<ir::ArrayPat> {
    let mut elems = Vec::with_capacity(array.elements.len() + 1);
    for element in &array.elements {
      elems.push(match element {
        Some(element) => Some(self.lower_binding_pattern(element, None, false)?),
        None => None,
      });
    }
    if let Some(rest) = &array.rest {
      elems.push(Some(ir::Pat::Rest(self.lower_binding_rest(rest, None)?)));
    }
    Ok(ir::ArrayPat {
      span: self.span(array.span),
      elems,
      optional: false,
      type_ann: None,
    })
  }
}
