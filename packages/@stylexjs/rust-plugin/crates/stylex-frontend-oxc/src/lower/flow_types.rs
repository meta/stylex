//! Flow type syntax in the IR. The oxc front end blanks Flow types before
//! oxc parses the file (`crate::flow`), but the SWC Flow parser keeps them
//! in the IR, and the emitter relies on them: an authored node it reprints
//! keeps its annotation by reusing its source text over the annotation's
//! span. So where the SWC Flow parser keeps a type, the lowering puts an
//! opaque one: a type reference whose name is the type's original text,
//! spanning it. It prints as the original text, and the core reads types
//! only to skip them.

use std::ops::Range;

use swc_core::common::{BytePos, Span};
use swc_core::ecma::ast as ir;

use super::Lowerer;

impl Lowerer<'_> {
  fn flow_original(&self) -> &str {
    self.flow.map_or("", |flow| flow.original)
  }

  /// An opaque type for the original text in `range`.
  pub(crate) fn flow_opaque_type(&self, range: &Range<u32>) -> Box<ir::TsType> {
    let span = self.original_span(range);
    let text = &self.flow_original()[range.start as usize..range.end as usize];
    Box::new(ir::TsType::TsTypeRef(ir::TsTypeRef {
      span,
      type_name: ir::TsEntityName::Ident(ir::Ident {
        span,
        ctxt: Default::default(),
        sym: self.atom(text),
        optional: false,
      }),
      type_params: None,
    }))
  }

  /// An annotation from its colon: the colon, then an opaque type for the
  /// rest.
  pub(crate) fn flow_type_ann(&self, annotation: &Range<u32>) -> Box<ir::TsTypeAnn> {
    let text = &self.flow_original()[annotation.start as usize..annotation.end as usize];
    let after_colon = text
      .strip_prefix(':')
      .map_or(0, |rest| text.len() - rest.trim_start().len()) as u32;
    Box::new(ir::TsTypeAnn {
      span: self.original_span(annotation),
      type_ann: self.flow_opaque_type(&(annotation.start + after_colon..annotation.end)),
    })
  }

  /// The inside of `<...>`, trimmed.
  fn flow_angle_inner(&self, range: &Range<u32>) -> Range<u32> {
    let text = &self.flow_original()[range.start as usize..range.end as usize];
    let inner = text
      .strip_prefix('<')
      .and_then(|t| t.strip_suffix('>'))
      .unwrap_or(text);
    let leading = inner.len() - inner.trim_start().len();
    let start = range.start + 1 + leading as u32;
    let end = (start + inner.trim().len() as u32).max(start);
    start..end
  }

  /// Opaque type parameters for `<...>` in `range`.
  pub(crate) fn flow_type_params(&self, range: &Range<u32>) -> Box<ir::TsTypeParamDecl> {
    let inner = self.flow_angle_inner(range);
    let span = self.original_span(&inner);
    let text = &self.flow_original()[inner.start as usize..inner.end as usize];
    Box::new(ir::TsTypeParamDecl {
      span: self.original_span(range),
      params: vec![ir::TsTypeParam {
        span,
        name: ir::Ident {
          span,
          ctxt: Default::default(),
          sym: self.atom(text),
          optional: false,
        },
        is_in: false,
        is_out: false,
        is_const: false,
        constraint: None,
        default: None,
      }],
    })
  }

  /// Opaque type arguments for `<...>` in `range`.
  pub(crate) fn flow_type_args(&self, range: &Range<u32>) -> Box<ir::TsTypeParamInstantiation> {
    let inner = self.flow_angle_inner(range);
    Box::new(ir::TsTypeParamInstantiation {
      span: self.original_span(range),
      params: vec![self.flow_opaque_type(&inner)],
    })
  }

  /// The blanked type arguments right after `end` (an oxc offset: the end
  /// of a callee, a tag or a JSX element name), past whitespace and `?.`.
  pub(crate) fn flow_type_args_after(&self, end: u32) -> Option<Box<ir::TsTypeParamInstantiation>> {
    let flow = self.flow?;
    if flow.facts.type_args.is_empty() {
      return None;
    }
    let end = self.original_offset(end);
    let bytes = flow.original.as_bytes();
    let mut at = end as usize;
    while at < bytes.len()
      && (bytes[at].is_ascii_whitespace() || bytes[at] == b'?' || bytes[at] == b'.')
    {
      at += 1;
    }
    let args = &flow.facts.type_args;
    let index = args.binary_search_by_key(&(at as u32), |r| r.start).ok()?;
    Some(self.flow_type_args(&args[index]))
  }

  /// The annotation fact of a binding spanning `span` (oxc offsets).
  pub(crate) fn flow_annotation(
    &self,
    span: oxc_span::Span,
  ) -> Option<(Option<Box<ir::TsTypeAnn>>, bool)> {
    let flow = self.flow?;
    let fact = flow.facts.annotation(
      self.original_offset(span.start),
      self.original_offset(span.end),
    )?;
    Some((
      fact
        .annotation
        .as_ref()
        .map(|range| self.flow_type_ann(range)),
      fact.optional,
    ))
  }

  /// Wraps `expr` (lowered from oxc `span`) in the Flow casts written after
  /// it, as the SWC Flow parser reads them: `TsAs` for `as T` and `(x: T)`,
  /// `TsConstAssertion`, `TsSatisfies`. Each cast wraps once, around the
  /// outermost node with the operand's span.
  pub(crate) fn flow_casts(&mut self, span: oxc_span::Span, mut expr: ir::Expr) -> ir::Expr {
    let Some(flow) = self.flow else {
      return expr;
    };
    let (start, end) = (
      self.original_offset(span.start),
      self.original_offset(span.end),
    );
    let casts = &flow.facts.casts;
    let from = casts.partition_point(|c| (c.start, c.end) < (start, end));
    for index in from..casts.len() {
      let cast = &casts[index];
      if (cast.start, cast.end) != (start, end) {
        break;
      }
      if self.flow_casts_done.len() <= index {
        self.flow_casts_done.resize(casts.len(), false);
      }
      if self.flow_casts_done[index] {
        continue;
      }
      self.flow_casts_done[index] = true;
      let span = Span::new(
        BytePos(self.base + start),
        BytePos(self.base + cast.cast_end),
      );
      expr = match cast.kind {
        crate::flow::CastKind::As => ir::Expr::TsAs(ir::TsAsExpr {
          span,
          expr: Box::new(expr),
          type_ann: self.flow_opaque_type(&cast.ty),
        }),
        crate::flow::CastKind::AsConst => ir::Expr::TsConstAssertion(ir::TsConstAssertion {
          span,
          expr: Box::new(expr),
        }),
        crate::flow::CastKind::Satisfies => ir::Expr::TsSatisfies(ir::TsSatisfiesExpr {
          span,
          expr: Box::new(expr),
          type_ann: self.flow_opaque_type(&cast.ty),
        }),
      };
    }
    expr
  }

  /// Whether a cast still has to wrap the node spanning `span`: the caller
  /// marks it before lowering the node's children, so a child with the same
  /// span (an optional chain's member) is not wrapped.
  pub(crate) fn flow_has_cast(&self, span: oxc_span::Span) -> bool {
    let Some(flow) = self.flow else {
      return false;
    };
    if flow.facts.casts.is_empty() {
      return false;
    }
    let (start, end) = (
      self.original_offset(span.start),
      self.original_offset(span.end),
    );
    let casts = &flow.facts.casts;
    let from = casts.partition_point(|c| (c.start, c.end) < (start, end));
    casts[from..]
      .iter()
      .enumerate()
      .take_while(|(_, c)| (c.start, c.end) == (start, end))
      .any(|(i, _)| !self.flow_casts_done.get(from + i).copied().unwrap_or(false))
  }
}
