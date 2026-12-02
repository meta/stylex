//! Lowering: functions, arrows and parameters.

use oxc_ast::ast;
use swc_core::ecma::ast as ir;

use super::pat::PatCtx;
use super::{LResult, Lowerer};

impl Lowerer<'_> {
  pub(crate) fn lower_function(&mut self, func: &ast::Function<'_>) -> LResult<ir::Function> {
    self.lower_function_with_span(func, func.span)
  }

  /// A method's function. SWC spans it from the start of the member (key or
  /// modifiers) to the end of the body.
  pub(crate) fn lower_method_function(
    &mut self,
    func: &ast::Function<'_>,
    member: oxc_span::Span,
  ) -> LResult<ir::Function> {
    self.lower_function_with_span(func, oxc_span::Span::new(member.start, func.span.end))
  }

  /// A Flow component's props, lowered as parameters, gathered into the one
  /// object pattern the SWC Flow parser gives a component: spanning the
  /// declaration up to `)`, one key-value property per prop (a default
  /// written after a renamed prop starts at the name), then the rest.
  fn flow_component_params(
    &self,
    params: Vec<ir::Param>,
    component: &crate::flow::ComponentFact,
  ) -> LResult<Vec<ir::Param>> {
    let original = self.flow.map_or("", |flow| flow.original);
    let mut props = Vec::with_capacity(params.len());
    let mut facts = component.props.iter();
    for param in params {
      match param.pat {
        ir::Pat::Rest(rest) => props.push(ir::ObjectPatProp::Rest(rest)),
        mut pat => {
          let Some(prop) = facts.next() else {
            return Err(crate::ParseError {
              message: "Unsupported syntax: rewritten Flow component".into(),
              start: component.start as usize,
              end: component.params_end as usize,
            });
          };
          let text = &original[prop.key.start as usize..prop.key.end as usize];
          let key = if prop.key_is_string {
            ir::PropName::Str(ir::Str {
              span: self.original_span(&prop.key),
              value: self.atom(&text[1..text.len() - 1]).into(),
              raw: Some(self.atom(text)),
            })
          } else {
            ir::PropName::Ident(ir::IdentName {
              span: self.original_span(&prop.key),
              sym: self.atom(text),
            })
          };
          if prop.renamed {
            if let ir::Pat::Assign(assign) = &mut pat {
              assign.span.lo = swc_core::common::BytePos(self.base + prop.key.start);
            }
          }
          props.push(ir::ObjectPatProp::KeyValue(ir::KeyValuePatProp {
            key,
            value: Box::new(pat),
          }));
        },
      }
    }
    let span = self.original_span(&(component.start..component.params_end));
    Ok(vec![ir::Param {
      span,
      decorators: Vec::new(),
      pat: ir::Pat::Object(ir::ObjectPat {
        span,
        props,
        optional: false,
        type_ann: None,
      }),
    }])
  }

  pub(crate) fn lower_function_with_span(
    &mut self,
    func: &ast::Function<'_>,
    span: oxc_span::Span,
  ) -> LResult<ir::Function> {
    let this_param = match &func.this_param {
      Some(this) => Some(Box::new(self.lower_this_param(this)?)),
      None => None,
    };
    let mut params = self.lower_params(&func.params)?;
    if let Some(component) = self
      .flow
      .and_then(|flow| flow.facts.component(self.original_offset(func.span.start)))
    {
      params = self.flow_component_params(params, component)?;
    }
    let mut type_params = self.lower_type_params_opt(func.type_parameters.as_deref())?;
    let mut return_type = self.lower_type_ann_opt(func.return_type.as_deref())?;
    if let Some(flow) = self.flow {
      if type_params.is_none() {
        let key = self.original_offset(func.params.span.start);
        type_params = crate::flow::FlowFacts::keyed(&flow.facts.type_params, key)
          .map(|range| self.flow_type_params(&range));
      }
      if return_type.is_none() {
        let key = self.original_offset(func.params.span.end);
        return_type = crate::flow::FlowFacts::keyed(&flow.facts.returns, key)
          .map(|range| self.flow_type_ann(&range));
      }
    }
    let body = match &func.body {
      Some(body) => Some(self.lower_function_body(body)?),
      None => None,
    };
    Ok(ir::Function {
      this_param,
      params,
      decorators: Vec::new(),
      span: self.span(span),
      ctxt: self.function_ctxt(func),
      body,
      is_generator: func.generator,
      is_async: func.r#async,
      type_params,
      return_type,
    })
  }

  pub(crate) fn lower_this_param(
    &mut self,
    this: &ast::TSThisParameter<'_>,
  ) -> LResult<ir::TsThisParam> {
    Ok(ir::TsThisParam {
      span: self.span(this.span),
      this_span: self.span(this.this_span),
      type_ann: self.lower_type_ann_opt(this.type_annotation.as_deref())?,
    })
  }

  pub(crate) fn lower_function_body(
    &mut self,
    body: &ast::FunctionBody<'_>,
  ) -> LResult<ir::FunctionBody> {
    let mut stmts = Vec::with_capacity(body.directives.len() + body.statements.len());
    for directive in &body.directives {
      stmts.push(self.lower_directive(directive));
    }
    for stmt in &body.statements {
      if self.is_flow_prologue_guard(stmt) {
        continue;
      }
      stmts.push(self.lower_stmt(stmt)?);
    }
    Ok(ir::FunctionBody {
      span: self.span(body.span),
      stmts,
    })
  }

  pub(crate) fn lower_decorators(
    &mut self,
    decorators: &[ast::Decorator<'_>],
  ) -> LResult<Vec<ir::Decorator>> {
    let mut out = Vec::with_capacity(decorators.len());
    for decorator in decorators {
      // SWC drops the parentheses of `@(expr)`.
      let expr = match &decorator.expression {
        ast::Expression::ParenthesizedExpression(paren) => &paren.expression,
        expr => expr,
      };
      out.push(ir::Decorator {
        span: self.span(decorator.span),
        expr: self.lower_box_expr(expr)?,
      });
    }
    Ok(out)
  }

  /// The pattern of one formal parameter: binding, type, `?` and default.
  pub(crate) fn lower_param_pat(
    &mut self,
    param: &ast::FormalParameter<'_>,
    ctx: PatCtx,
  ) -> LResult<ir::Pat> {
    let pat = self.lower_binding_pattern_in(
      &param.pattern,
      param.type_annotation.as_deref(),
      param.optional,
      ctx,
    )?;
    Ok(match &param.initializer {
      Some(init) => {
        let start = oxc_span::GetSpan::span(&param.pattern).start;
        ir::Pat::Assign(ir::AssignPat {
          span: self.span_of(start, oxc_span::GetSpan::span(&**init).end),
          left: Box::new(pat),
          right: self.lower_box_expr(init)?,
        })
      },
      None => pat,
    })
  }

  pub(crate) fn lower_rest_param(
    &mut self,
    rest: &ast::FormalParameterRest<'_>,
  ) -> LResult<ir::Param> {
    let pat = ir::Pat::Rest(self.lower_rest_param_pat(rest, PatCtx::Param)?);
    Ok(ir::Param {
      span: self.span(rest.span),
      decorators: self.lower_decorators(&rest.decorators)?,
      pat,
    })
  }

  pub(crate) fn lower_params(
    &mut self,
    params: &ast::FormalParameters<'_>,
  ) -> LResult<Vec<ir::Param>> {
    let mut out = Vec::with_capacity(params.items.len() + 1);
    for param in &params.items {
      if param.accessibility.is_some() || param.readonly || param.r#override {
        return Err(self.unsupported("parameter property outside a constructor", param.span));
      }
      out.push(ir::Param {
        span: self.span(param.span),
        decorators: self.lower_decorators(&param.decorators)?,
        pat: self.lower_param_pat(param, PatCtx::Param)?,
      });
    }
    if let Some(rest) = &params.rest {
      out.push(self.lower_rest_param(rest)?);
    }
    Ok(out)
  }

  /// Constructor parameters, which may be TypeScript parameter properties.
  pub(crate) fn lower_constructor_params(
    &mut self,
    params: &ast::FormalParameters<'_>,
  ) -> LResult<Vec<ir::ParamOrTsParamProp>> {
    let mut out = Vec::with_capacity(params.items.len() + 1);
    for param in &params.items {
      let decorators = self.lower_decorators(&param.decorators)?;
      let pat = self.lower_param_pat(param, PatCtx::Param)?;
      if param.accessibility.is_some() || param.readonly || param.r#override {
        let prop_param = match pat {
          ir::Pat::Ident(id) => ir::TsParamPropParam::Ident(id),
          ir::Pat::Assign(assign) => ir::TsParamPropParam::Assign(assign),
          _ => return Err(self.unsupported("parameter property pattern", param.span)),
        };
        out.push(ir::ParamOrTsParamProp::TsParamProp(ir::TsParamProp {
          span: self.span(param.span),
          decorators,
          accessibility: param.accessibility.map(accessibility),
          is_override: param.r#override,
          readonly: param.readonly,
          param: prop_param,
        }));
      } else {
        out.push(ir::ParamOrTsParamProp::Param(ir::Param {
          span: self.span(param.span),
          decorators,
          pat,
        }));
      }
    }
    if let Some(rest) = &params.rest {
      out.push(ir::ParamOrTsParamProp::Param(self.lower_rest_param(rest)?));
    }
    Ok(out)
  }

  pub(crate) fn lower_arrow(
    &mut self,
    arrow: &ast::ArrowFunctionExpression<'_>,
  ) -> LResult<ir::ArrowExpr> {
    let mut type_params = self.lower_type_params_opt(arrow.type_parameters.as_deref())?;
    if let Some(flow) = self.flow
      && type_params.is_none()
    {
      let key = self.original_offset(arrow.params.span.start);
      type_params = crate::flow::FlowFacts::keyed(&flow.facts.type_params, key)
        .map(|range| self.flow_type_params(&range));
    }
    // SWC reads `async <T>(...)` parameters with the function parameter
    // rules, other arrow parameters as converted parenthesized expressions.
    let ctx = if arrow.r#async && arrow.type_parameters.is_some() {
      PatCtx::Param
    } else {
      PatCtx::Arrow
    };
    let mut params = Vec::with_capacity(arrow.params.items.len() + 1);
    for param in &arrow.params.items {
      params.push(self.lower_param_pat(param, ctx)?);
    }
    if let Some(rest) = &arrow.params.rest {
      params.push(ir::Pat::Rest(self.lower_rest_param_pat(rest, ctx)?));
    }
    let mut return_type = self.lower_type_ann_opt(arrow.return_type.as_deref())?;
    if let Some(flow) = self.flow
      && return_type.is_none()
    {
      let key = self.original_offset(arrow.params.span.end);
      return_type = crate::flow::FlowFacts::keyed(&flow.facts.returns, key)
        .map(|range| self.flow_type_ann(&range));
    }
    let body = match &arrow.body {
      ast::ArrowFunctionBody::FunctionBody(body) => {
        ir::ArrowFunctionBody::FunctionBody(self.lower_function_body(body)?)
      },
      _ => ir::ArrowFunctionBody::Expr(self.lower_box_expr(arrow.body.to_expression())?),
    };
    Ok(ir::ArrowExpr {
      span: self.span(arrow.span),
      ctxt: self.arrow_ctxt(arrow),
      params,
      body: Box::new(body),
      is_async: arrow.r#async,
      is_generator: false,
      type_params,
      return_type,
    })
  }
}

pub(crate) fn accessibility(value: ast::TSAccessibility) -> ir::Accessibility {
  match value {
    ast::TSAccessibility::Private => ir::Accessibility::Private,
    ast::TSAccessibility::Protected => ir::Accessibility::Protected,
    ast::TSAccessibility::Public => ir::Accessibility::Public,
  }
}
