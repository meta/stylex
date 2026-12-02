//! Lowering: classes.

use oxc_ast::ast;
use oxc_span::GetSpan;
use swc_core::ecma::ast as ir;

use super::function::accessibility;
use super::{LResult, Lowerer};

impl Lowerer<'_> {
  pub(crate) fn lower_class(&mut self, class: &ast::Class<'_>) -> LResult<ir::Class> {
    let decorators = self.lower_decorators(&class.decorators)?;
    let mut type_params = self.lower_type_params_opt(class.type_parameters.as_deref())?;
    if let Some(flow) = self.flow
      && type_params.is_none()
    {
      let key = self.original_offset(class.span.start);
      type_params = crate::flow::FlowFacts::keyed(&flow.facts.type_params, key)
        .map(|range| self.flow_type_params(&range));
    }
    let (super_class, super_type_params) = match &class.heritage {
      Some(heritage) => (
        Some(self.lower_box_expr(&heritage.expression)?),
        match self.lower_type_args_opt(heritage.type_arguments.as_deref())? {
          Some(args) => Some(args),
          None => self.flow_type_args_after(oxc_span::GetSpan::span(&heritage.expression).end),
        },
      ),
      None => (None, None),
    };
    let mut implements = Vec::with_capacity(class.implements.len());
    for item in &class.implements {
      implements.push(ir::TsExprWithTypeArgs {
        span: self.span(item.span),
        expr: Box::new(self.lower_ts_type_name_expr(&item.expression)?),
        type_args: self.lower_type_args_opt(item.type_arguments.as_deref())?,
      });
    }
    let body = self.lower_class_body(&class.body)?;
    Ok(ir::Class {
      span: self.span(self.class_span(class)),
      ctxt: self.ctxt(),
      decorators,
      body,
      super_class,
      is_abstract: class.r#abstract,
      type_params,
      super_type_params,
      implements,
    })
  }

  /// SWC starts a class at its first decorator, except when the decorators
  /// follow `export` or `export default`: then it starts after them.
  fn class_span(&self, class: &ast::Class<'_>) -> oxc_span::Span {
    let (Some(first), Some(last)) = (class.decorators.first(), class.decorators.last()) else {
      return class.span;
    };
    let after_export = self
      .token_before(first.span.start)
      .is_some_and(|t| matches!(self.token_text(t), "export" | "default"));
    if !after_export {
      return class.span;
    }
    let start = self
      .token_after(last.span.end)
      .map_or(class.span.start, oxc_parser::Token::start);
    oxc_span::Span::new(start, class.span.end)
  }

  fn lower_class_body(&mut self, body: &ast::ClassBody<'_>) -> LResult<Vec<ir::ClassMember>> {
    let mut members = Vec::with_capacity(body.body.len());
    // oxc drops `;` members; SWC keeps them as `Empty`. Find them between
    // the members in the token stream.
    let mut cursor = body.span.start + 1;
    for element in &body.body {
      let span = element.span();
      self.push_empty_members(&mut members, cursor, span.start);
      members.push(self.lower_class_element(element)?);
      cursor = span.end;
    }
    self.push_empty_members(&mut members, cursor, body.span.end.saturating_sub(1));
    Ok(members)
  }

  fn push_empty_members(&self, members: &mut Vec<ir::ClassMember>, from: u32, to: u32) {
    let mut index = self.token_index_at(from);
    while let Some(token) = self.tokens.get(index) {
      if token.start() >= to {
        break;
      }
      if self.token_text(token) == ";" {
        members.push(ir::ClassMember::Empty(ir::EmptyStmt {
          span: self.span(token.span()),
        }));
      }
      index += 1;
    }
  }

  fn lower_class_element(&mut self, element: &ast::ClassElement<'_>) -> LResult<ir::ClassMember> {
    Ok(match element {
      ast::ClassElement::StaticBlock(block) => {
        let open = self.expect_token_after(block.span.start + 6, "{", block.span)?;
        let mut stmts = Vec::with_capacity(block.body.len());
        for stmt in &block.body {
          stmts.push(self.lower_stmt(stmt)?);
        }
        ir::ClassMember::StaticBlock(ir::StaticBlock {
          span: self.span(block.span),
          body: ir::BlockStmt {
            span: self.span_of(open.start, block.span.end),
            ctxt: self.static_block_ctxt(block),
            stmts,
          },
        })
      },
      ast::ClassElement::MethodDefinition(method) => self.lower_method_definition(method)?,
      ast::ClassElement::PropertyDefinition(prop) => self.lower_property_definition(prop)?,
      ast::ClassElement::AccessorProperty(prop) => {
        let key = match &prop.key {
          ast::PropertyKey::PrivateIdentifier(id) => ir::Key::Private(self.private_name(id)),
          key => ir::Key::Public(self.lower_prop_key(key, prop.computed)?),
        };
        ir::ClassMember::AutoAccessor(ir::AutoAccessor {
          span: self.span(prop.span),
          key,
          value: match &prop.value {
            Some(value) => Some(self.lower_box_expr(value)?),
            None => None,
          },
          type_ann: self.lower_type_ann_opt(prop.type_annotation.as_deref())?,
          is_static: prop.r#static,
          decorators: self.lower_decorators(&prop.decorators)?,
          accessibility: prop.accessibility.map(accessibility),
          is_abstract: prop.r#type == ast::AccessorPropertyType::TSAbstractAccessorProperty,
          is_override: prop.r#override,
          definite: prop.definite,
        })
      },
      ast::ClassElement::TSIndexSignature(sig) => {
        ir::ClassMember::TsIndexSignature(self.lower_index_signature(sig)?)
      },
    })
  }

  fn lower_method_definition(
    &mut self,
    method: &ast::MethodDefinition<'_>,
  ) -> LResult<ir::ClassMember> {
    let span = self.span(method.span);
    let decorators = self.lower_decorators(&method.decorators)?;
    // SWC spans a method's function like the member, decorators included.
    let func_span = oxc_span::Span::new(method.span.start, method.value.span.end);
    if method.kind == ast::MethodDefinitionKind::Constructor {
      let key = self.lower_prop_key(&method.key, method.computed)?;
      let params = self.lower_constructor_params(&method.value.params)?;
      let body = match &method.value.body {
        Some(body) => Some(self.lower_function_body(body)?),
        None => None,
      };
      return Ok(ir::ClassMember::Constructor(ir::Constructor {
        span,
        ctxt: self.function_ctxt(&method.value),
        key,
        params,
        body,
        accessibility: method.accessibility.map(accessibility),
        is_optional: method.optional,
      }));
    }
    let kind = match method.kind {
      ast::MethodDefinitionKind::Get => ir::MethodKind::Getter,
      ast::MethodDefinitionKind::Set => ir::MethodKind::Setter,
      _ => ir::MethodKind::Method,
    };
    let is_abstract = method.r#type == ast::MethodDefinitionType::TSAbstractMethodDefinition;
    if let ast::PropertyKey::PrivateIdentifier(id) = &method.key {
      let key = self.private_name(id);
      let mut function = self.lower_function_with_span(&method.value, func_span)?;
      function.decorators = decorators;
      return Ok(ir::ClassMember::PrivateMethod(ir::PrivateMethod {
        span,
        key,
        function: Box::new(function),
        kind,
        is_static: method.r#static,
        accessibility: method.accessibility.map(accessibility),
        is_abstract,
        is_optional: method.optional,
        is_override: method.r#override,
      }));
    }
    let key = self.lower_prop_key(&method.key, method.computed)?;
    let mut function = self.lower_function_with_span(&method.value, func_span)?;
    function.decorators = decorators;
    Ok(ir::ClassMember::Method(ir::ClassMethod {
      span,
      key,
      function: Box::new(function),
      kind,
      is_static: method.r#static,
      accessibility: method.accessibility.map(accessibility),
      is_abstract,
      is_optional: method.optional,
      is_override: method.r#override,
    }))
  }

  fn lower_property_definition(
    &mut self,
    prop: &ast::PropertyDefinition<'_>,
  ) -> LResult<ir::ClassMember> {
    let span = self.span(prop.span);
    let decorators = self.lower_decorators(&prop.decorators)?;
    let value = match &prop.value {
      Some(value) => Some(self.lower_box_expr(value)?),
      None => None,
    };
    let mut type_ann = self.lower_type_ann_opt(prop.type_annotation.as_deref())?;
    if let Some(flow) = self.flow
      && type_ann.is_none()
    {
      let key = self.original_offset(oxc_span::GetSpan::span(&prop.key).start);
      type_ann = crate::flow::FlowFacts::keyed(&flow.facts.property_annotations, key)
        .map(|range| self.flow_type_ann(&range));
    }
    if let ast::PropertyKey::PrivateIdentifier(id) = &prop.key {
      return Ok(ir::ClassMember::PrivateProp(ir::PrivateProp {
        span,
        ctxt: self.ctxt(),
        key: self.private_name(id),
        value,
        type_ann,
        is_static: prop.r#static,
        decorators,
        accessibility: prop.accessibility.map(accessibility),
        is_optional: prop.optional,
        is_override: prop.r#override,
        readonly: prop.readonly,
        definite: prop.definite,
      }));
    }
    let key = self.lower_prop_key(&prop.key, prop.computed)?;
    Ok(ir::ClassMember::ClassProp(ir::ClassProp {
      span,
      key,
      value,
      type_ann,
      is_static: prop.r#static,
      decorators,
      accessibility: prop.accessibility.map(accessibility),
      is_abstract: prop.r#type == ast::PropertyDefinitionType::TSAbstractPropertyDefinition,
      is_optional: prop.optional,
      is_override: prop.r#override,
      readonly: prop.readonly,
      declare: prop.declare,
      definite: prop.definite,
    }))
  }
}
