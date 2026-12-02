//! Lowering: TypeScript types, declarations and expressions.

use oxc_ast::ast::{self, TSType as T};
use oxc_span::GetSpan;
use swc_core::ecma::ast as ir;

use super::pat::PatCtx;
use super::{LResult, Lowerer};

impl Lowerer<'_> {
  // Annotations and parameters.

  pub(crate) fn lower_type_ann(
    &mut self,
    ann: &ast::TSTypeAnnotation<'_>,
  ) -> LResult<ir::TsTypeAnn> {
    Ok(ir::TsTypeAnn {
      span: self.span(ann.span),
      type_ann: self.lower_ts_type(&ann.type_annotation)?,
    })
  }

  pub(crate) fn lower_type_ann_opt(
    &mut self,
    ann: Option<&ast::TSTypeAnnotation<'_>>,
  ) -> LResult<Option<Box<ir::TsTypeAnn>>> {
    match ann {
      Some(ann) => Ok(Some(Box::new(self.lower_type_ann(ann)?))),
      None => Ok(None),
    }
  }

  pub(crate) fn lower_type_params_opt(
    &mut self,
    params: Option<&ast::TSTypeParameterDeclaration<'_>>,
  ) -> LResult<Option<Box<ir::TsTypeParamDecl>>> {
    let Some(params) = params else {
      return Ok(None);
    };
    let mut out = Vec::with_capacity(params.params.len());
    for param in &params.params {
      out.push(self.lower_type_param(param)?);
    }
    Ok(Some(Box::new(ir::TsTypeParamDecl {
      span: self.span(params.span),
      params: out,
    })))
  }

  fn lower_type_param(&mut self, param: &ast::TSTypeParameter<'_>) -> LResult<ir::TsTypeParam> {
    Ok(ir::TsTypeParam {
      span: self.span(param.span),
      name: self.ident_binding(&param.name),
      is_in: param.r#in,
      is_out: param.out,
      is_const: param.r#const,
      constraint: match &param.constraint {
        Some(ty) => Some(self.lower_ts_type(ty)?),
        None => None,
      },
      default: match &param.default {
        Some(ty) => Some(self.lower_ts_type(ty)?),
        None => None,
      },
    })
  }

  pub(crate) fn lower_type_args_opt(
    &mut self,
    args: Option<&ast::TSTypeParameterInstantiation<'_>>,
  ) -> LResult<Option<Box<ir::TsTypeParamInstantiation>>> {
    match args {
      Some(args) => Ok(Some(Box::new(self.lower_type_args(args)?))),
      None => Ok(None),
    }
  }

  fn lower_type_args(
    &mut self,
    args: &ast::TSTypeParameterInstantiation<'_>,
  ) -> LResult<ir::TsTypeParamInstantiation> {
    let mut params = Vec::with_capacity(args.params.len());
    for ty in &args.params {
      params.push(self.lower_ts_type(ty)?);
    }
    Ok(ir::TsTypeParamInstantiation {
      span: self.span(args.span),
      params,
    })
  }

  /// Parameters of a signature or function type. A `this` parameter is a
  /// plain identifier parameter in the IR.
  fn lower_fn_params(
    &mut self,
    this_param: Option<&ast::TSThisParameter<'_>>,
    params: &ast::FormalParameters<'_>,
  ) -> LResult<Vec<ir::TsFnParam>> {
    let mut out = Vec::with_capacity(params.items.len() + 2);
    if let Some(this) = this_param {
      out.push(ir::TsFnParam::Ident(ir::BindingIdent {
        id: self.ident_plain(this.this_span, "this"),
        type_ann: self.lower_type_ann_opt(this.type_annotation.as_deref())?,
      }));
    }
    for param in &params.items {
      let pat = self.lower_binding_pattern_in(
        &param.pattern,
        param.type_annotation.as_deref(),
        param.optional,
        PatCtx::Param,
      )?;
      out.push(match pat {
        ir::Pat::Ident(id) => ir::TsFnParam::Ident(id),
        ir::Pat::Array(array) => ir::TsFnParam::Array(array),
        ir::Pat::Object(object) => ir::TsFnParam::Object(object),
        _ => return Err(self.unsupported("signature parameter", param.span)),
      });
    }
    if let Some(rest) = &params.rest {
      out.push(ir::TsFnParam::Rest(
        self.lower_rest_param_pat(rest, PatCtx::Param)?,
      ));
    }
    Ok(out)
  }

  // Names.

  pub(crate) fn lower_entity_name(&self, name: &ast::TSTypeName<'_>) -> LResult<ir::TsEntityName> {
    Ok(match name {
      ast::TSTypeName::IdentifierReference(id) => ir::TsEntityName::Ident(self.ident_ref(id)),
      ast::TSTypeName::QualifiedName(q) => {
        ir::TsEntityName::TsQualifiedName(Box::new(ir::TsQualifiedName {
          span: self.span(q.span),
          left: self.lower_entity_name(&q.left)?,
          right: self.ident_name(&q.right),
        }))
      },
      ast::TSTypeName::ThisExpression(this) => {
        ir::TsEntityName::Ident(self.ident_plain(this.span, "this"))
      },
    })
  }

  /// A type name as the expression SWC keeps in heritage clauses.
  pub(crate) fn lower_ts_type_name_expr(
    &mut self,
    name: &ast::TSTypeName<'_>,
  ) -> LResult<ir::Expr> {
    Ok(match name {
      ast::TSTypeName::IdentifierReference(id) => ir::Expr::Ident(self.ident_ref(id)),
      ast::TSTypeName::QualifiedName(q) => ir::Expr::Member(ir::MemberExpr {
        span: self.span(q.span),
        obj: Box::new(self.lower_ts_type_name_expr(&q.left)?),
        prop: ir::MemberProp::Ident(self.ident_name(&q.right)),
      }),
      ast::TSTypeName::ThisExpression(this) => ir::Expr::This(ir::ThisExpr {
        span: self.span(this.span),
      }),
    })
  }

  fn lower_import_qualifier(&self, qualifier: &ast::TSImportTypeQualifier<'_>) -> ir::TsEntityName {
    match qualifier {
      ast::TSImportTypeQualifier::Identifier(id) => {
        ir::TsEntityName::Ident(self.ident_plain(id.span, id.name.as_str()))
      },
      ast::TSImportTypeQualifier::QualifiedName(q) => {
        ir::TsEntityName::TsQualifiedName(Box::new(ir::TsQualifiedName {
          span: self.span(q.span),
          left: self.lower_import_qualifier(&q.left),
          right: self.ident_name(&q.right),
        }))
      },
    }
  }

  // Types.

  fn keyword(&self, span: oxc_span::Span, kind: ir::TsKeywordTypeKind) -> Box<ir::TsType> {
    Box::new(ir::TsType::TsKeywordType(ir::TsKeywordType {
      span: self.span(span),
      kind,
    }))
  }

  pub(crate) fn lower_ts_type(&mut self, ty: &T<'_>) -> LResult<Box<ir::TsType>> {
    use ir::TsKeywordTypeKind as K;
    Ok(match ty {
      T::TSAnyKeyword(k) => self.keyword(k.span, K::TsAnyKeyword),
      T::TSBigIntKeyword(k) => self.keyword(k.span, K::TsBigIntKeyword),
      T::TSBooleanKeyword(k) => self.keyword(k.span, K::TsBooleanKeyword),
      T::TSIntrinsicKeyword(k) => self.keyword(k.span, K::TsIntrinsicKeyword),
      T::TSNeverKeyword(k) => self.keyword(k.span, K::TsNeverKeyword),
      T::TSNullKeyword(k) => self.keyword(k.span, K::TsNullKeyword),
      T::TSNumberKeyword(k) => self.keyword(k.span, K::TsNumberKeyword),
      T::TSObjectKeyword(k) => self.keyword(k.span, K::TsObjectKeyword),
      T::TSStringKeyword(k) => self.keyword(k.span, K::TsStringKeyword),
      T::TSSymbolKeyword(k) => self.keyword(k.span, K::TsSymbolKeyword),
      T::TSUndefinedKeyword(k) => self.keyword(k.span, K::TsUndefinedKeyword),
      T::TSUnknownKeyword(k) => self.keyword(k.span, K::TsUnknownKeyword),
      T::TSVoidKeyword(k) => self.keyword(k.span, K::TsVoidKeyword),
      T::TSThisType(this) => Box::new(ir::TsType::TsThisType(ir::TsThisType {
        span: self.span(this.span),
      })),
      T::TSArrayType(array) => Box::new(ir::TsType::TsArrayType(ir::TsArrayType {
        span: self.span(array.span),
        elem_type: self.lower_ts_type(&array.element_type)?,
      })),
      T::TSConditionalType(cond) => {
        Box::new(ir::TsType::TsConditionalType(ir::TsConditionalType {
          span: self.span(cond.span),
          check_type: self.lower_ts_type(&cond.check_type)?,
          extends_type: self.lower_ts_type(&cond.extends_type)?,
          true_type: self.lower_ts_type(&cond.true_type)?,
          false_type: self.lower_ts_type(&cond.false_type)?,
        }))
      },
      T::TSConstructorType(ctor) => Box::new(ir::TsType::TsFnOrConstructorType(
        ir::TsFnOrConstructorType::TsConstructorType(ir::TsConstructorType {
          span: self.span(ctor.span),
          params: self.lower_fn_params(None, &ctor.params)?,
          type_params: self.lower_type_params_opt(ctor.type_parameters.as_deref())?,
          type_ann: Box::new(self.lower_type_ann(&ctor.return_type)?),
          is_abstract: ctor.r#abstract,
        }),
      )),
      T::TSFunctionType(func) => Box::new(ir::TsType::TsFnOrConstructorType(
        ir::TsFnOrConstructorType::TsFnType(ir::TsFnType {
          span: self.span(func.span),
          params: self.lower_fn_params(func.this_param.as_deref(), &func.params)?,
          type_params: self.lower_type_params_opt(func.type_parameters.as_deref())?,
          type_ann: Box::new(self.lower_type_ann(&func.return_type)?),
        }),
      )),
      T::TSImportType(import) => {
        Box::new(ir::TsType::TsImportType(self.lower_import_type(import)?))
      },
      T::TSIndexedAccessType(access) => {
        Box::new(ir::TsType::TsIndexedAccessType(ir::TsIndexedAccessType {
          span: self.span(access.span),
          readonly: false,
          obj_type: self.lower_ts_type(&access.object_type)?,
          index_type: self.lower_ts_type(&access.index_type)?,
        }))
      },
      T::TSInferType(infer) => {
        // SWC spans an inferred type parameter like its name.
        let mut type_param = self.lower_type_param(&infer.type_parameter)?;
        type_param.span = type_param.name.span;
        Box::new(ir::TsType::TsInferType(ir::TsInferType {
          span: self.span(infer.span),
          type_param,
        }))
      },
      T::TSIntersectionType(types) => {
        let mut out = Vec::with_capacity(types.types.len());
        for ty in &types.types {
          out.push(self.lower_ts_type(ty)?);
        }
        Box::new(ir::TsType::TsUnionOrIntersectionType(
          ir::TsUnionOrIntersectionType::TsIntersectionType(ir::TsIntersectionType {
            span: self.span(types.span),
            types: out,
          }),
        ))
      },
      T::TSUnionType(types) => {
        let mut out = Vec::with_capacity(types.types.len());
        for ty in &types.types {
          out.push(self.lower_ts_type(ty)?);
        }
        Box::new(ir::TsType::TsUnionOrIntersectionType(
          ir::TsUnionOrIntersectionType::TsUnionType(ir::TsUnionType {
            span: self.span(types.span),
            types: out,
          }),
        ))
      },
      T::TSLiteralType(lit) => Box::new(ir::TsType::TsLitType(ir::TsLitType {
        span: self.span(lit.span),
        lit: self.lower_ts_lit(&lit.literal)?,
      })),
      T::TSMappedType(mapped) => {
        Box::new(ir::TsType::TsMappedType(self.lower_mapped_type(mapped)?))
      },
      T::TSNamedTupleMember(member) => {
        return Err(self.unsupported("named tuple member outside a tuple", member.span));
      },
      T::TSTemplateLiteralType(tpl) => {
        let mut types = Vec::with_capacity(tpl.types.len());
        for ty in &tpl.types {
          types.push(self.lower_ts_type(ty)?);
        }
        Box::new(ir::TsType::TsLitType(ir::TsLitType {
          span: self.span(tpl.span),
          lit: ir::TsLit::Tpl(ir::TsTplLitType {
            span: self.span(tpl.span),
            types,
            quasis: tpl
              .quasis
              .iter()
              .map(|q| self.lower_tpl_element(q))
              .collect(),
          }),
        }))
      },
      T::TSTupleType(tuple) => {
        let mut elem_types = Vec::with_capacity(tuple.element_types.len());
        for element in &tuple.element_types {
          elem_types.push(self.lower_tuple_element(element)?);
        }
        Box::new(ir::TsType::TsTupleType(ir::TsTupleType {
          span: self.span(tuple.span),
          elem_types,
        }))
      },
      T::TSTypeLiteral(lit) => Box::new(ir::TsType::TsTypeLit(ir::TsTypeLit {
        span: self.span(lit.span),
        members: self.lower_signatures(&lit.members)?,
      })),
      T::TSTypeOperatorType(op) => Box::new(ir::TsType::TsTypeOperator(ir::TsTypeOperator {
        span: self.span(op.span),
        op: match op.operator {
          ast::TSTypeOperatorOperator::Keyof => ir::TsTypeOperatorOp::KeyOf,
          ast::TSTypeOperatorOperator::Unique => ir::TsTypeOperatorOp::Unique,
          ast::TSTypeOperatorOperator::Readonly => ir::TsTypeOperatorOp::ReadOnly,
        },
        type_ann: self.lower_ts_type(&op.type_annotation)?,
      })),
      T::TSTypePredicate(pred) => Box::new(ir::TsType::TsTypePredicate(ir::TsTypePredicate {
        span: self.span(pred.span),
        asserts: pred.asserts,
        param_name: match &pred.parameter_name {
          ast::TSTypePredicateName::Identifier(id) => {
            ir::TsThisTypeOrIdent::Ident(self.ident_plain(id.span, id.name.as_str()))
          },
          ast::TSTypePredicateName::This(this) => {
            ir::TsThisTypeOrIdent::TsThisType(ir::TsThisType {
              span: self.span(this.span),
            })
          },
        },
        type_ann: self.lower_type_ann_opt(pred.type_annotation.as_deref())?,
      })),
      T::TSTypeQuery(query) => Box::new(ir::TsType::TsTypeQuery(ir::TsTypeQuery {
        span: self.span(query.span),
        expr_name: match &query.expr_name {
          ast::TSTypeQueryExprName::TSImportType(import) => {
            ir::TsTypeQueryExpr::Import(self.lower_import_type(import)?)
          },
          name => {
            ir::TsTypeQueryExpr::TsEntityName(self.lower_entity_name(name.to_ts_type_name())?)
          },
        },
        type_args: self.lower_type_args_opt(query.type_arguments.as_deref())?,
      })),
      // SWC reads `intrinsic` not followed by `.` as the keyword type anywhere;
      // oxc only after `type X =`.
      T::TSTypeReference(reference)
        if reference.type_arguments.is_none()
          && matches!(&reference.type_name, ast::TSTypeName::IdentifierReference(id) if id.name == "intrinsic") =>
      {
        Box::new(ir::TsType::TsKeywordType(ir::TsKeywordType {
          span: self.span(reference.span),
          kind: ir::TsKeywordTypeKind::TsIntrinsicKeyword,
        }))
      },
      T::TSTypeReference(reference) => Box::new(ir::TsType::TsTypeRef(ir::TsTypeRef {
        span: self.span(reference.span),
        type_name: self.lower_entity_name(&reference.type_name)?,
        type_params: self.lower_type_args_opt(reference.type_arguments.as_deref())?,
      })),
      T::TSParenthesizedType(paren) => {
        Box::new(ir::TsType::TsParenthesizedType(ir::TsParenthesizedType {
          span: self.span(paren.span),
          type_ann: self.lower_ts_type(&paren.type_annotation)?,
        }))
      },
      T::JSDocNullableType(ty) => return Err(self.unsupported("JSDoc type", ty.span)),
      T::JSDocNonNullableType(ty) => return Err(self.unsupported("JSDoc type", ty.span)),
      T::JSDocUnknownType(ty) => return Err(self.unsupported("JSDoc type", ty.span)),
    })
  }

  fn lower_import_type(&mut self, import: &ast::TSImportType<'_>) -> LResult<ir::TsImportType> {
    let attributes = match &import.options {
      Some(options) => {
        // The IR keeps the object under `with`, spanned by the whole
        // options object.
        let with = options.properties.iter().find_map(|prop| match prop {
          ast::ObjectPropertyKind::ObjectProperty(prop)
            if !prop.computed && prop.key.static_name().is_some_and(|name| name == "with") =>
          {
            match &prop.value {
              ast::Expression::ObjectExpression(object) => Some(object),
              _ => None,
            }
          },
          _ => None,
        });
        let Some(with) = with else {
          return Err(self.unsupported("import type options", options.span));
        };
        Some(ir::TsImportCallOptions {
          span: self.span(options.span),
          with: Box::new(self.lower_object(with)?),
        })
      },
      None => None,
    };
    Ok(ir::TsImportType {
      span: self.span(import.span),
      arg: self.lower_str(&import.source),
      qualifier: import
        .qualifier
        .as_ref()
        .map(|q| self.lower_import_qualifier(q)),
      type_args: self.lower_type_args_opt(import.type_arguments.as_deref())?,
      attributes,
    })
  }

  fn lower_ts_lit(&mut self, lit: &ast::TSLiteral<'_>) -> LResult<ir::TsLit> {
    Ok(match lit {
      ast::TSLiteral::BooleanLiteral(b) => ir::TsLit::Bool(self.lower_bool(b)),
      ast::TSLiteral::NumericLiteral(n) => ir::TsLit::Number(self.lower_number(n)),
      ast::TSLiteral::BigIntLiteral(n) => ir::TsLit::BigInt(self.lower_bigint(n)?),
      ast::TSLiteral::StringLiteral(s) => ir::TsLit::Str(self.lower_str(s)),
      ast::TSLiteral::TemplateLiteral(tpl) => {
        let mut types = Vec::new();
        if !tpl.expressions.is_empty() {
          return Err(self.unsupported("template literal type", tpl.span));
        }
        types.clear();
        ir::TsLit::Tpl(ir::TsTplLitType {
          span: self.span(tpl.span),
          types,
          quasis: tpl
            .quasis
            .iter()
            .map(|q| self.lower_tpl_element(q))
            .collect(),
        })
      },
      ast::TSLiteral::UnaryExpression(unary) => {
        let raw = self.atom(self.text(unary.span));
        match (&unary.operator, &unary.argument) {
          (
            oxc_syntax::operator::UnaryOperator::UnaryNegation,
            ast::Expression::NumericLiteral(n),
          ) => ir::TsLit::Number(ir::Number {
            // SWC spans the number without its sign.
            span: self.span(n.span),
            value: -n.value,
            raw: Some(raw),
          }),
          (
            oxc_syntax::operator::UnaryOperator::UnaryNegation,
            ast::Expression::BigIntLiteral(n),
          ) => {
            let value = self.lower_bigint(n)?;
            ir::TsLit::BigInt(ir::BigInt {
              span: self.span(n.span),
              value: Box::new(-*value.value),
              raw: Some(raw),
            })
          },
          _ => return Err(self.unsupported("literal type", unary.span)),
        }
      },
    })
  }

  fn lower_mapped_type(&mut self, mapped: &ast::TSMappedType<'_>) -> LResult<ir::TsMappedType> {
    let modifier = |m: ast::TSMappedTypeModifierOperator| match m {
      ast::TSMappedTypeModifierOperator::True => ir::TruePlusMinus::True,
      ast::TSMappedTypeModifierOperator::Plus => ir::TruePlusMinus::Plus,
      ast::TSMappedTypeModifierOperator::Minus => ir::TruePlusMinus::Minus,
    };
    let constraint = self.lower_ts_type(&mapped.constraint)?;
    let param_end = mapped.constraint.span().end;
    Ok(ir::TsMappedType {
      span: self.span(mapped.span),
      readonly: mapped.readonly.map(modifier),
      type_param: ir::TsTypeParam {
        span: self.span_of(mapped.key.span.start, param_end),
        name: self.ident_binding(&mapped.key),
        is_in: false,
        is_out: false,
        is_const: false,
        constraint: Some(constraint),
        default: None,
      },
      name_type: match &mapped.name_type {
        Some(ty) => Some(self.lower_ts_type(ty)?),
        None => None,
      },
      optional: mapped.optional.map(modifier),
      type_ann: match &mapped.type_annotation {
        Some(ty) => Some(self.lower_ts_type(ty)?),
        None => None,
      },
    })
  }

  fn lower_tuple_element(
    &mut self,
    element: &ast::TSTupleElement<'_>,
  ) -> LResult<ir::TsTupleElement> {
    let span = self.span(element.span());
    Ok(match element {
      ast::TSTupleElement::TSOptionalType(opt) => ir::TsTupleElement {
        span,
        label: None,
        ty: Box::new(ir::TsType::TsOptionalType(ir::TsOptionalType {
          span,
          type_ann: self.lower_ts_type(&opt.type_annotation)?,
        })),
      },
      ast::TSTupleElement::TSRestType(rest) => {
        if let T::TSNamedTupleMember(member) = &rest.type_annotation {
          // `...name: T`
          let colon = self.expect_token_after(member.label.span.end, ":", member.span)?;
          let label = ir::Pat::Rest(ir::RestPat {
            span: self.span_of(rest.span.start, colon.end),
            dot3_token: self.span_of(rest.span.start, rest.span.start + 3),
            arg: Box::new(ir::Pat::Ident(ir::BindingIdent {
              id: self.ident_plain(member.label.span, member.label.name.as_str()),
              type_ann: None,
            })),
            type_ann: None,
          });
          let ty = self.lower_tuple_element(&member.element_type)?.ty;
          return Ok(ir::TsTupleElement {
            span,
            label: Some(label),
            ty,
          });
        }
        ir::TsTupleElement {
          span,
          label: None,
          ty: Box::new(ir::TsType::TsRestType(ir::TsRestType {
            span,
            type_ann: self.lower_ts_type(&rest.type_annotation)?,
          })),
        }
      },
      ast::TSTupleElement::TSNamedTupleMember(member) => {
        let mut id = self.ident_plain(member.label.span, member.label.name.as_str());
        if member.optional {
          let question = self.expect_token_after(member.label.span.end, "?", member.span)?;
          id.optional = true;
          id.span = self.span_of(member.label.span.start, question.end);
        }
        let label = ir::Pat::Ident(ir::BindingIdent { id, type_ann: None });
        let ty = self.lower_tuple_element(&member.element_type)?.ty;
        ir::TsTupleElement {
          span,
          label: Some(label),
          ty,
        }
      },
      _ => ir::TsTupleElement {
        span,
        label: None,
        ty: self.lower_ts_type(element.to_ts_type())?,
      },
    })
  }

  // Signatures.

  pub(crate) fn lower_signatures(
    &mut self,
    members: &[ast::TSSignature<'_>],
  ) -> LResult<Vec<ir::TsTypeElement>> {
    let mut out = Vec::with_capacity(members.len());
    for member in members {
      out.push(self.lower_signature(member)?);
    }
    Ok(out)
  }

  /// A signature key as the expression the IR keeps.
  fn lower_signature_key(&mut self, key: &ast::PropertyKey<'_>) -> LResult<Box<ir::Expr>> {
    Ok(Box::new(match key {
      ast::PropertyKey::StaticIdentifier(id) => {
        ir::Expr::Ident(self.ident_plain(id.span, id.name.as_str()))
      },
      ast::PropertyKey::PrivateIdentifier(id) => {
        return Err(self.unsupported("private name in a type", id.span));
      },
      key => self.lower_expr(key.to_expression())?,
    }))
  }

  fn lower_signature(&mut self, member: &ast::TSSignature<'_>) -> LResult<ir::TsTypeElement> {
    Ok(match member {
      ast::TSSignature::TSIndexSignature(sig) => {
        ir::TsTypeElement::TsIndexSignature(self.lower_index_signature(sig)?)
      },
      ast::TSSignature::TSPropertySignature(sig) => {
        ir::TsTypeElement::TsPropertySignature(ir::TsPropertySignature {
          span: self.span(sig.span),
          readonly: sig.readonly,
          key: self.lower_signature_key(&sig.key)?,
          computed: sig.computed,
          optional: sig.optional,
          type_ann: self.lower_type_ann_opt(sig.type_annotation.as_deref())?,
        })
      },
      ast::TSSignature::TSCallSignatureDeclaration(sig) => {
        ir::TsTypeElement::TsCallSignatureDecl(ir::TsCallSignatureDecl {
          span: self.span(sig.span),
          params: self.lower_fn_params(sig.this_param.as_deref(), &sig.params)?,
          type_ann: self.lower_type_ann_opt(sig.return_type.as_deref())?,
          type_params: self.lower_type_params_opt(sig.type_parameters.as_deref())?,
        })
      },
      ast::TSSignature::TSConstructSignatureDeclaration(sig) => {
        ir::TsTypeElement::TsConstructSignatureDecl(ir::TsConstructSignatureDecl {
          span: self.span(sig.span),
          params: self.lower_fn_params(None, &sig.params)?,
          type_ann: self.lower_type_ann_opt(sig.return_type.as_deref())?,
          type_params: self.lower_type_params_opt(sig.type_parameters.as_deref())?,
        })
      },
      ast::TSSignature::TSMethodSignature(sig) => {
        let span = self.span(sig.span);
        let key = self.lower_signature_key(&sig.key)?;
        match sig.kind {
          ast::TSMethodSignatureKind::Get => {
            ir::TsTypeElement::TsGetterSignature(ir::TsGetterSignature {
              span,
              key,
              computed: sig.computed,
              type_ann: self.lower_type_ann_opt(sig.return_type.as_deref())?,
            })
          },
          ast::TSMethodSignatureKind::Set => {
            let mut params = self.lower_fn_params(sig.this_param.as_deref(), &sig.params)?;
            if params.len() != 1 {
              return Err(self.unsupported("setter signature", sig.span));
            }
            ir::TsTypeElement::TsSetterSignature(ir::TsSetterSignature {
              span,
              key,
              computed: sig.computed,
              param: params.remove(0),
            })
          },
          ast::TSMethodSignatureKind::Method => {
            ir::TsTypeElement::TsMethodSignature(ir::TsMethodSignature {
              span,
              key,
              computed: sig.computed,
              optional: sig.optional,
              params: self.lower_fn_params(sig.this_param.as_deref(), &sig.params)?,
              type_ann: self.lower_type_ann_opt(sig.return_type.as_deref())?,
              type_params: self.lower_type_params_opt(sig.type_parameters.as_deref())?,
            })
          },
        }
      },
    })
  }

  pub(crate) fn lower_index_signature(
    &mut self,
    sig: &ast::TSIndexSignature<'_>,
  ) -> LResult<ir::TsIndexSignature> {
    // SWC spans the parameter name over its annotation.
    let name = &sig.parameter;
    let param = ir::TsFnParam::Ident(ir::BindingIdent {
      id: self.ident_plain(name.span, name.name.as_str()),
      type_ann: Some(Box::new(self.lower_type_ann(&name.type_annotation)?)),
    });
    Ok(ir::TsIndexSignature {
      params: vec![param],
      type_ann: Some(Box::new(self.lower_type_ann(&sig.type_annotation)?)),
      readonly: sig.readonly,
      is_static: sig.r#static,
      span: self.span(sig.span),
    })
  }

  // Expressions.

  pub(crate) fn lower_ts_as(&mut self, expr: &ast::TSAsExpression<'_>) -> LResult<ir::Expr> {
    let inner = self.lower_box_expr(&expr.expression)?;
    if let T::TSTypeReference(reference) = &expr.type_annotation
      && let ast::TSTypeName::IdentifierReference(id) = &reference.type_name
      && id.name == "const"
      && reference.type_arguments.is_none()
      && self.text(id.span) == "const"
    {
      return Ok(ir::Expr::TsConstAssertion(ir::TsConstAssertion {
        span: self.span(expr.span),
        expr: inner,
      }));
    }
    Ok(ir::Expr::TsAs(ir::TsAsExpr {
      span: self.span(expr.span),
      expr: inner,
      type_ann: self.lower_ts_type(&expr.type_annotation)?,
    }))
  }

  pub(crate) fn lower_ts_satisfies(
    &mut self,
    expr: &ast::TSSatisfiesExpression<'_>,
  ) -> LResult<ir::TsSatisfiesExpr> {
    Ok(ir::TsSatisfiesExpr {
      span: self.span(expr.span),
      expr: self.lower_box_expr(&expr.expression)?,
      type_ann: self.lower_ts_type(&expr.type_annotation)?,
    })
  }

  pub(crate) fn lower_ts_type_assertion(
    &mut self,
    expr: &ast::TSTypeAssertion<'_>,
  ) -> LResult<ir::Expr> {
    let type_ann = self.lower_ts_type(&expr.type_annotation)?;
    let inner = self.lower_box_expr(&expr.expression)?;
    if let ir::TsType::TsTypeRef(ir::TsTypeRef {
      type_name: ir::TsEntityName::Ident(id),
      type_params: None,
      ..
    }) = &*type_ann
      && &*id.sym == "const"
    {
      return Ok(ir::Expr::TsConstAssertion(ir::TsConstAssertion {
        span: self.span(expr.span),
        expr: inner,
      }));
    }
    Ok(ir::Expr::TsTypeAssertion(ir::TsTypeAssertion {
      span: self.span(expr.span),
      expr: inner,
      type_ann,
    }))
  }

  pub(crate) fn lower_ts_instantiation(
    &mut self,
    expr: &ast::TSInstantiationExpression<'_>,
  ) -> LResult<ir::TsInstantiation> {
    Ok(ir::TsInstantiation {
      span: self.span(expr.span),
      expr: self.lower_box_expr(&expr.expression)?,
      type_args: Box::new(self.lower_type_args(&expr.type_arguments)?),
    })
  }

  // Declarations.

  pub(crate) fn lower_ts_import_equals(
    &mut self,
    decl: &ast::TSImportEqualsDeclaration<'_>,
    is_export: bool,
    span: oxc_span::Span,
  ) -> LResult<ir::TsImportEqualsDecl> {
    let module_ref = match &decl.module_reference {
      ast::TSModuleReference::ExternalModuleReference(ext) => {
        ir::TsModuleRef::TsExternalModuleRef(ir::TsExternalModuleRef {
          span: self.span(ext.span),
          expr: self.lower_str(&ext.expression),
        })
      },
      ast::TSModuleReference::IdentifierReference(id) => {
        ir::TsModuleRef::TsEntityName(ir::TsEntityName::Ident(self.ident_ref(id)))
      },
      ast::TSModuleReference::QualifiedName(q) => ir::TsModuleRef::TsEntityName(
        ir::TsEntityName::TsQualifiedName(Box::new(ir::TsQualifiedName {
          span: self.span(q.span),
          left: self.lower_entity_name(&q.left)?,
          right: self.ident_name(&q.right),
        })),
      ),
    };
    Ok(ir::TsImportEqualsDecl {
      span: self.span(span),
      is_export,
      is_type_only: decl.import_kind == ast::ImportOrExportKind::Type,
      id: self.ident_binding(&decl.id),
      module_ref,
    })
  }

  pub(crate) fn lower_ts_type_alias(
    &mut self,
    decl: &ast::TSTypeAliasDeclaration<'_>,
  ) -> LResult<ir::TsTypeAliasDecl> {
    Ok(ir::TsTypeAliasDecl {
      span: self.span(decl.span),
      declare: decl.declare,
      id: self.ident_binding(&decl.id),
      type_params: self.lower_type_params_opt(decl.type_parameters.as_deref())?,
      type_ann: self.lower_ts_type(&decl.type_annotation)?,
    })
  }

  pub(crate) fn lower_ts_interface(
    &mut self,
    decl: &ast::TSInterfaceDeclaration<'_>,
  ) -> LResult<ir::TsInterfaceDecl> {
    let mut extends = Vec::with_capacity(decl.extends.len());
    for heritage in &decl.extends {
      extends.push(ir::TsExprWithTypeArgs {
        span: self.span(heritage.span),
        expr: Box::new(self.lower_ts_type_name_expr(&heritage.type_name)?),
        type_args: self.lower_type_args_opt(heritage.type_arguments.as_deref())?,
      });
    }
    Ok(ir::TsInterfaceDecl {
      span: self.span(decl.span),
      id: self.ident_binding(&decl.id),
      declare: decl.declare,
      type_params: self.lower_type_params_opt(decl.type_parameters.as_deref())?,
      extends,
      body: ir::TsInterfaceBody {
        span: self.span(decl.body.span),
        body: self.lower_signatures(&decl.body.body)?,
      },
    })
  }

  pub(crate) fn lower_ts_enum(
    &mut self,
    decl: &ast::TSEnumDeclaration<'_>,
  ) -> LResult<ir::TsEnumDecl> {
    let mut members = Vec::with_capacity(decl.body.members.len());
    for member in &decl.body.members {
      let id = match &member.id {
        ast::TSEnumMemberName::Identifier(id) => {
          ir::TsEnumMemberId::Ident(self.ident_plain(id.span, id.name.as_str()))
        },
        ast::TSEnumMemberName::String(lit) => ir::TsEnumMemberId::Str(self.lower_str(lit)),
        ast::TSEnumMemberName::ComputedString(lit) => ir::TsEnumMemberId::Str(self.lower_str(lit)),
        ast::TSEnumMemberName::ComputedTemplateString(tpl) => {
          return Err(self.unsupported("computed enum member", tpl.span));
        },
      };
      members.push(ir::TsEnumMember {
        span: self.span(member.span),
        id,
        init: match &member.initializer {
          Some(init) => Some(self.lower_box_expr(init)?),
          None => None,
        },
      });
    }
    Ok(ir::TsEnumDecl {
      span: self.span(decl.span),
      declare: decl.declare,
      is_const: decl.r#const,
      id: self.ident_binding(&decl.id),
      members,
    })
  }

  fn lower_module_block(&mut self, block: &ast::TSModuleBlock<'_>) -> LResult<ir::TsModuleBlock> {
    let mut body = Vec::with_capacity(block.directives.len() + block.body.len());
    for directive in &block.directives {
      body.push(ir::ModuleItem::Stmt(self.lower_directive(directive)));
    }
    for stmt in &block.body {
      body.push(match self.lower_item(stmt)? {
        super::stmt::Item::Stmt(stmt) => ir::ModuleItem::Stmt(stmt),
        super::stmt::Item::ModuleDecl(decl) => ir::ModuleItem::ModuleDecl(decl),
      });
    }
    Ok(ir::TsModuleBlock {
      span: self.span(block.span),
      body,
    })
  }

  pub(crate) fn lower_ts_external_module(
    &mut self,
    decl: &ast::TSExternalModuleDeclaration<'_>,
  ) -> LResult<ir::TsModuleDecl> {
    Ok(ir::TsModuleDecl {
      span: self.span(decl.span),
      declare: decl.declare,
      global: false,
      namespace: false,
      id: ir::TsModuleName::Str(self.lower_str(&decl.id)),
      body: match &decl.body {
        Some(block) => Some(ir::TsNamespaceBody::TsModuleBlock(
          self.lower_module_block(block)?,
        )),
        None => None,
      },
    })
  }

  fn lower_namespace_body(
    &mut self,
    body: &ast::TSNamespaceDeclarationBody<'_>,
  ) -> LResult<ir::TsNamespaceBody> {
    Ok(match body {
      ast::TSNamespaceDeclarationBody::TSModuleBlock(block) => {
        ir::TsNamespaceBody::TsModuleBlock(self.lower_module_block(block)?)
      },
      ast::TSNamespaceDeclarationBody::TSNamespaceDeclaration(inner) => {
        ir::TsNamespaceBody::TsNamespaceDecl(ir::TsNamespaceDecl {
          span: self.span(inner.span),
          declare: inner.declare,
          global: false,
          id: self.ident_binding(&inner.id),
          body: Box::new(self.lower_namespace_body(&inner.body)?),
        })
      },
    })
  }

  pub(crate) fn lower_ts_namespace(
    &mut self,
    decl: &ast::TSNamespaceDeclaration<'_>,
  ) -> LResult<ir::TsModuleDecl> {
    Ok(ir::TsModuleDecl {
      span: self.span(decl.span),
      declare: decl.declare,
      global: false,
      namespace: decl.kind == ast::TSNamespaceDeclarationKind::Namespace,
      id: ir::TsModuleName::Ident(self.ident_binding(&decl.id)),
      body: Some(self.lower_namespace_body(&decl.body)?),
    })
  }

  pub(crate) fn lower_ts_global(
    &mut self,
    decl: &ast::TSGlobalDeclaration<'_>,
  ) -> LResult<ir::TsModuleDecl> {
    Ok(ir::TsModuleDecl {
      span: self.span(decl.span),
      declare: decl.declare,
      global: true,
      namespace: false,
      id: ir::TsModuleName::Ident(self.ident_plain(decl.global_span, "global")),
      body: Some(ir::TsNamespaceBody::TsModuleBlock(
        self.lower_module_block(&decl.body)?,
      )),
    })
  }
}
