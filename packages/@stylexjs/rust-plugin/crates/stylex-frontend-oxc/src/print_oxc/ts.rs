//! TypeScript types and declarations.

use anyhow::bail;
use oxc_ast::ast::*;

use super::list::ListFormat;
use super::stmt::items;
use super::{P, ParamRef, R, params};

/// A generic function type starts with its type parameter opener.
pub(crate) fn type_starts_with_lt(mut ty: &TSType<'_>) -> bool {
  loop {
    ty = match ty {
      TSType::TSFunctionType(n) => return n.type_parameters.is_some(),
      TSType::TSArrayType(n) => &n.element_type,
      TSType::TSIndexedAccessType(n) => &n.object_type,
      TSType::TSConditionalType(n) => &n.check_type,
      TSType::TSUnionType(n) => match n.types.first() {
        Some(first) => first,
        None => return false,
      },
      TSType::TSIntersectionType(n) => match n.types.first() {
        Some(first) => first,
        None => return false,
      },
      _ => return false,
    };
  }
}

fn modifier(p: &mut P<'_>, m: TSMappedTypeModifierOperator) {
  match m {
    TSMappedTypeModifierOperator::True => {},
    TSMappedTypeModifierOperator::Plus => p.p("+"),
    TSMappedTypeModifierOperator::Minus => p.p("-"),
  }
}

impl P<'_> {
  pub(crate) fn ts_type_ann(&mut self, ty: &TSTypeAnnotation<'_>) -> R {
    self.ts_type(&ty.type_annotation)
  }

  pub(crate) fn ts_type_param_decl(
    &mut self,
    n: &TSTypeParameterDeclaration<'_>,
    format: ListFormat,
  ) -> R {
    if self.reused(super::ReuseKind::TypeParams, super::address_of(n)) {
      return Ok(());
    }
    self.p("<");
    self.list(&n.params, format, |p, t| p.ts_type_param(t, false))?;
    self.p(">");
    Ok(())
  }

  pub(crate) fn ts_type_args(
    &mut self,
    n: &TSTypeParameterInstantiation<'_>,
    format: ListFormat,
  ) -> R {
    self.p("<");
    if n.params.first().is_some_and(|ty| type_starts_with_lt(ty)) {
      self.sp();
    }
    self.list(&n.params, format, |p, t| p.ts_type(t))?;
    self.p(">");
    Ok(())
  }

  fn ts_type_param(&mut self, t: &TSTypeParameter<'_>, _infer: bool) -> R {
    if t.r#const {
      self.p("const");
      self.sp();
    }
    if t.r#in {
      self.p("in");
      self.sp();
    }
    if t.out {
      self.p("out");
      self.sp();
    }
    self.name(t.name.name.as_str());
    if let Some(c) = &t.constraint {
      self.sp();
      self.p("extends");
      self.sp();
      self.ts_type(c)?;
    }
    if let Some(d) = &t.default {
      self.sp();
      self.p("=");
      self.sp();
      self.ts_type(d)?;
    }
    Ok(())
  }

  pub(crate) fn ts_this_param(&mut self, n: &TSThisParameter<'_>) -> R {
    self.p("this");
    if let Some(ty) = &n.type_annotation {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    Ok(())
  }

  /// A type name the IR keeps as an expression (`implements`, `extends`).
  pub(crate) fn ts_type_name_expr(&mut self, n: &TSTypeName<'_>) {
    self.ts_entity_name(n);
  }

  fn ts_entity_name(&mut self, n: &TSTypeName<'_>) {
    match n {
      TSTypeName::IdentifierReference(i) => self.name(i.name.as_str()),
      TSTypeName::QualifiedName(q) => {
        self.ts_entity_name(&q.left);
        self.p(".");
        self.name(q.right.name.as_str());
      },
      TSTypeName::ThisExpression(_) => self.p("this"),
    }
  }

  fn ts_import_qualifier(&mut self, q: &TSImportTypeQualifier<'_>) {
    match q {
      TSImportTypeQualifier::Identifier(i) => self.name(i.name.as_str()),
      TSImportTypeQualifier::QualifiedName(q) => {
        self.ts_import_qualifier(&q.left);
        self.p(".");
        self.name(q.right.name.as_str());
      },
    }
  }

  /// The parameters of a function type or signature (`lower_fn_params`).
  fn ts_fn_params(
    &mut self,
    this: Option<&TSThisParameter<'_>>,
    params_: &FormalParameters<'_>,
  ) -> R {
    let list = params(params_);
    for param in &list {
      if let ParamRef::Item(item) = param
        && matches!(item.pattern, BindingPattern::AssignmentPattern(_))
      {
        bail!("signature parameter");
      }
    }
    self.p("(");
    let mut first = true;
    if let Some(this) = this {
      self.ts_this_param(this)?;
      first = false;
    }
    if !list.is_empty() {
      if !first {
        self.p(",");
        self.sp();
      }
      self.list(&list, ListFormat::Parameters, |p, param| match param {
        ParamRef::Item(item) => p.binding_pattern(
          &item.pattern,
          item.type_annotation.as_deref(),
          item.optional,
        ),
        ParamRef::Rest(rest) => p.binding_rest(&rest.rest, rest.type_annotation.as_deref()),
      })?;
    }
    self.p(")");
    Ok(())
  }

  fn ts_import_type(&mut self, n: &TSImportType<'_>) -> R {
    self.p("import");
    self.p("(");
    self.str_lit(&n.source);
    if let Some(options) = &n.options {
      let with = options.properties.iter().find_map(|prop| match prop {
        ObjectPropertyKind::ObjectProperty(prop)
          if !prop.computed && prop.key.static_name().is_some_and(|name| name == "with") =>
        {
          match &prop.value {
            Expression::ObjectExpression(object) => Some(object),
            _ => None,
          }
        },
        _ => None,
      });
      let Some(with) = with else {
        bail!("import type options");
      };
      self.p(",");
      self.sp();
      self.p("{");
      self.w.line();
      self.w.indent();
      self.p("with");
      self.p(":");
      self.sp();
      self.object(with)?;
      self.w.dedent();
      self.w.line();
      self.p("}");
    }
    self.p(")");
    if let Some(q) = &n.qualifier {
      self.p(".");
      self.ts_import_qualifier(q);
    }
    if let Some(args) = &n.type_arguments {
      self.ts_type_args(args, ListFormat::TypeParameters)?;
    }
    Ok(())
  }

  fn ts_lit(&mut self, lit: &TSLiteral<'_>) -> R {
    match lit {
      TSLiteral::BooleanLiteral(b) => self.p(if b.value { "true" } else { "false" }),
      TSLiteral::NumericLiteral(n) => {
        self.num_lit(n, false);
      },
      TSLiteral::BigIntLiteral(b) => self.bigint(b),
      TSLiteral::StringLiteral(s) => self.str_lit(s),
      TSLiteral::TemplateLiteral(t) => {
        if !t.expressions.is_empty() {
          bail!("template literal type");
        }
        self.p("`");
        for quasi in &t.quasis {
          self.tpl_element(quasi);
        }
        self.p("`");
      },
      TSLiteral::UnaryExpression(u) => {
        // The IR keeps the source text of `-1` as the literal's raw.
        let raw_arg = match (&u.operator, &u.argument) {
          (UnaryOperator::UnaryNegation, Expression::NumericLiteral(n)) => n
            .raw
            .map(|r| r.as_str().to_owned())
            .unwrap_or_else(|| super::lit::print_f64(n.value)),
          (UnaryOperator::UnaryNegation, Expression::BigIntLiteral(b)) => b
            .raw
            .map(|r| r.as_str().to_owned())
            .unwrap_or_else(|| format!("{}n", b.value)),
          _ => bail!("literal type"),
        };
        match self.src.filter(|_| !super::is_dummy(u.span)) {
          Some(src) => {
            let text = src
              .get(u.span.start as usize..u.span.end as usize)
              .unwrap_or_default()
              .to_owned();
            self.p(&text);
          },
          None => {
            self.p("-");
            self.p(&raw_arg);
          },
        }
      },
    }
    Ok(())
  }

  pub(crate) fn ts_type(&mut self, ty: &TSType<'_>) -> R {
    use TSType as T;
    if self.reused(
      super::ReuseKind::Type,
      oxc_allocator::GetAddress::address(ty),
    ) {
      return Ok(());
    }
    match ty {
      T::TSAnyKeyword(_) => self.p("any"),
      T::TSUnknownKeyword(_) => self.p("unknown"),
      T::TSNumberKeyword(_) => self.p("number"),
      T::TSObjectKeyword(_) => self.p("object"),
      T::TSBooleanKeyword(_) => self.p("boolean"),
      T::TSBigIntKeyword(_) => self.p("bigint"),
      T::TSStringKeyword(_) => self.p("string"),
      T::TSSymbolKeyword(_) => self.p("symbol"),
      T::TSVoidKeyword(_) => self.p("void"),
      T::TSUndefinedKeyword(_) => self.p("undefined"),
      T::TSNullKeyword(_) => self.p("null"),
      T::TSNeverKeyword(_) => self.p("never"),
      T::TSIntrinsicKeyword(_) => self.p("intrinsic"),
      T::TSThisType(_) => self.p("this"),
      T::TSFunctionType(n) => {
        if let Some(tp) = &n.type_parameters {
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.ts_fn_params(n.this_param.as_deref(), &n.params)?;
        self.sp();
        self.p("=>");
        self.sp();
        self.ts_type_ann(&n.return_type)?;
      },
      T::TSConstructorType(n) => {
        if n.r#abstract {
          self.p("abstract");
          self.sp();
        }
        self.p("new");
        if let Some(tp) = &n.type_parameters {
          self.sp();
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.ts_fn_params(None, &n.params)?;
        self.sp();
        self.p("=>");
        self.sp();
        self.ts_type_ann(&n.return_type)?;
      },
      T::TSTypeReference(n) => {
        self.ts_entity_name(&n.type_name);
        if let Some(args) = &n.type_arguments {
          self.ts_type_args(args, ListFormat::TypeArguments)?;
        }
      },
      T::TSTypeQuery(n) => {
        self.p("typeof");
        self.sp();
        match &n.expr_name {
          TSTypeQueryExprName::TSImportType(i) => self.ts_import_type(i)?,
          name => self.ts_entity_name(name.to_ts_type_name()),
        }
        if let Some(args) = &n.type_arguments {
          self.ts_type_args(args, ListFormat::TypeParameters)?;
        }
      },
      T::TSTypeLiteral(n) => {
        self.p("{");
        self.list(
          &n.members,
          ListFormat::MultiLineTypeLiteralMembers,
          |p, m| p.ts_signature(m),
        )?;
        self.p("}");
      },
      T::TSArrayType(n) => {
        self.ts_type(&n.element_type)?;
        self.p("[");
        self.p("]");
      },
      T::TSTupleType(n) => {
        self.p("[");
        self.list(&n.element_types, ListFormat::TupleTypeElements, |p, el| {
          p.ts_tuple_element(el)
        })?;
        self.p("]");
      },
      T::TSUnionType(n) => self.list(&n.types, ListFormat::UnionTypeConstituents, |p, t| {
        p.ts_type(t)
      })?,
      T::TSIntersectionType(n) => self.list(
        &n.types,
        ListFormat::IntersectionTypeConstituents,
        |p, t| p.ts_type(t),
      )?,
      T::TSConditionalType(n) => {
        self.ts_type(&n.check_type)?;
        self.sp();
        self.p("extends");
        self.sp();
        self.ts_type(&n.extends_type)?;
        self.sp();
        self.p("?");
        self.sp();
        self.ts_type(&n.true_type)?;
        self.sp();
        self.p(":");
        self.sp();
        self.ts_type(&n.false_type)?;
      },
      T::TSInferType(n) => {
        self.p("infer");
        self.sp();
        self.ts_type_param(&n.type_parameter, true)?;
      },
      T::TSParenthesizedType(n) => {
        self.p("(");
        self.ts_type(&n.type_annotation)?;
        self.p(")");
      },
      T::TSTypeOperatorType(n) => {
        self.p(match n.operator {
          TSTypeOperatorOperator::Keyof => "keyof",
          TSTypeOperatorOperator::Unique => "unique",
          TSTypeOperatorOperator::Readonly => "readonly",
        });
        self.sp();
        self.ts_type(&n.type_annotation)?;
      },
      T::TSIndexedAccessType(n) => {
        self.ts_type(&n.object_type)?;
        self.p("[");
        self.ts_type(&n.index_type)?;
        self.p("]");
      },
      T::TSMappedType(n) => {
        self.p("{");
        self.w.line();
        self.w.indent();
        if let Some(m) = n.readonly {
          modifier(self, m);
          self.p("readonly");
          self.sp();
        }
        self.p("[");
        self.name(n.key.name.as_str());
        self.sp();
        self.p("in");
        self.sp();
        self.ts_type(&n.constraint)?;
        if let Some(name_type) = &n.name_type {
          self.sp();
          self.p("as");
          self.sp();
          self.ts_type(name_type)?;
        }
        self.p("]");
        if let Some(m) = n.optional {
          modifier(self, m);
          self.p("?");
        }
        if let Some(ty) = &n.type_annotation {
          self.p(":");
          self.sp();
          self.ts_type(ty)?;
        }
        self.p(";");
        self.w.line();
        self.w.dedent();
        self.p("}");
      },
      T::TSLiteralType(n) => self.ts_lit(&n.literal)?,
      T::TSTemplateLiteralType(n) => {
        self.p("`");
        for (i, quasi) in n.quasis.iter().enumerate() {
          if i > 0 {
            self.p("${");
            self.ts_type(&n.types[i - 1])?;
            self.p("}");
          }
          self.tpl_element(quasi);
        }
        self.p("`");
      },
      T::TSTypePredicate(n) => {
        if n.asserts {
          self.p("asserts");
          self.sp();
        }
        match &n.parameter_name {
          TSTypePredicateName::This(_) => self.p("this"),
          TSTypePredicateName::Identifier(i) => self.name(i.name.as_str()),
        }
        if let Some(ty) = &n.type_annotation {
          self.sp();
          self.p("is");
          self.sp();
          self.ts_type_ann(ty)?;
        }
      },
      T::TSImportType(n) => self.ts_import_type(n)?,
      T::TSNamedTupleMember(_) => bail!("named tuple member outside a tuple"),
      T::JSDocNullableType(_) | T::JSDocNonNullableType(_) | T::JSDocUnknownType(_) => {
        bail!("JSDoc type")
      },
    }
    Ok(())
  }

  fn ts_tuple_element(&mut self, el: &TSTupleElement<'_>) -> R {
    match el {
      TSTupleElement::TSOptionalType(o) => {
        self.ts_type(&o.type_annotation)?;
        self.p("?");
      },
      TSTupleElement::TSRestType(r) => {
        if let TSType::TSNamedTupleMember(member) = &r.type_annotation {
          self.p("...");
          self.name(member.label.name.as_str());
          self.p(":");
          self.sp();
          self.ts_tuple_element_type(&member.element_type)?;
        } else {
          self.p("...");
          self.ts_type(&r.type_annotation)?;
        }
      },
      TSTupleElement::TSNamedTupleMember(member) => {
        self.name(member.label.name.as_str());
        if member.optional {
          self.p("?");
        }
        self.p(":");
        self.sp();
        self.ts_tuple_element_type(&member.element_type)?;
      },
      _ => self.ts_type(el.to_ts_type())?,
    }
    Ok(())
  }

  /// The type of a tuple element (`lower_tuple_element(..).ty`), without a
  /// label.
  fn ts_tuple_element_type(&mut self, el: &TSTupleElement<'_>) -> R {
    match el {
      TSTupleElement::TSNamedTupleMember(member) => {
        self.ts_tuple_element_type(&member.element_type)
      },
      TSTupleElement::TSRestType(r)
        if let TSType::TSNamedTupleMember(member) = &r.type_annotation =>
      {
        self.ts_tuple_element_type(&member.element_type)
      },
      _ => self.ts_tuple_element(el),
    }
  }

  fn ts_signature_key(&mut self, key: &PropertyKey<'_>, computed: bool) -> R {
    if computed {
      self.p("[");
    }
    match key {
      PropertyKey::StaticIdentifier(id) => self.name(id.name.as_str()),
      PropertyKey::PrivateIdentifier(_) => bail!("private name in a type"),
      key => self.expr(key.to_expression())?,
    }
    if computed {
      self.p("]");
    }
    Ok(())
  }

  fn ts_signature(&mut self, m: &TSSignature<'_>) -> R {
    match m {
      TSSignature::TSCallSignatureDeclaration(n) => {
        if let Some(tp) = &n.type_parameters {
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.ts_fn_params(n.this_param.as_deref(), &n.params)?;
        if let Some(ty) = &n.return_type {
          self.sp();
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
      },
      TSSignature::TSConstructSignatureDeclaration(n) => {
        self.p("new");
        if let Some(tp) = &n.type_parameters {
          self.sp();
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.ts_fn_params(None, &n.params)?;
        if let Some(ty) = &n.return_type {
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
      },
      TSSignature::TSPropertySignature(n) => {
        if n.readonly {
          self.p("readonly");
          self.sp();
        }
        self.ts_signature_key(&n.key, n.computed)?;
        if n.optional {
          self.p("?");
        }
        if let Some(ty) = &n.type_annotation {
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
      },
      TSSignature::TSMethodSignature(n) => match n.kind {
        TSMethodSignatureKind::Get => {
          self.p("get");
          self.sp();
          self.ts_signature_key(&n.key, n.computed)?;
          self.p("(");
          self.p(")");
          if let Some(ty) = &n.return_type {
            self.p(":");
            self.sp();
            self.ts_type_ann(ty)?;
          }
        },
        TSMethodSignatureKind::Set => {
          let count = n.params.items.len()
            + usize::from(n.params.rest.is_some())
            + usize::from(n.this_param.is_some());
          if count != 1 {
            bail!("setter signature");
          }
          self.p("set");
          self.sp();
          self.ts_signature_key(&n.key, n.computed)?;
          self.ts_fn_params(n.this_param.as_deref(), &n.params)?;
        },
        TSMethodSignatureKind::Method => {
          self.ts_signature_key(&n.key, n.computed)?;
          if n.optional {
            self.p("?");
          }
          if let Some(tp) = &n.type_parameters {
            self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
          }
          self.ts_fn_params(n.this_param.as_deref(), &n.params)?;
          if let Some(ty) = &n.return_type {
            self.p(":");
            self.sp();
            self.ts_type_ann(ty)?;
          }
        },
      },
      TSSignature::TSIndexSignature(n) => self.ts_index_signature(n)?,
    }
    self.p(";");
    Ok(())
  }

  pub(crate) fn ts_index_signature(&mut self, n: &TSIndexSignature<'_>) -> R {
    if n.readonly {
      self.p("readonly");
      self.sp();
    }
    self.p("[");
    self.name(n.parameter.name.as_str());
    self.p(":");
    self.sp();
    self.ts_type_ann(&n.parameter.type_annotation)?;
    self.p("]");
    self.p(":");
    self.sp();
    self.ts_type_ann(&n.type_annotation)
  }

  pub(crate) fn ts_enum(&mut self, n: &TSEnumDeclaration<'_>) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    if n.r#const {
      self.p("const");
      self.sp();
    }
    self.p("enum");
    self.sp();
    self.name(n.id.name.as_str());
    self.sp();
    self.p("{");
    self.list(&n.body.members, ListFormat::EnumMembers, |p, m| {
      match &m.id {
        TSEnumMemberName::Identifier(i) => p.name(i.name.as_str()),
        TSEnumMemberName::String(s) | TSEnumMemberName::ComputedString(s) => p.str_lit(s),
        TSEnumMemberName::ComputedTemplateString(_) => bail!("computed enum member"),
      }
      if let Some(init) = &m.initializer {
        p.sp();
        p.p("=");
        p.sp();
        p.expr(init)?;
      }
      Ok(())
    })?;
    self.p("}");
    Ok(())
  }

  pub(crate) fn ts_interface(&mut self, n: &TSInterfaceDeclaration<'_>) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    self.p("interface");
    self.sp();
    self.name(n.id.name.as_str());
    if let Some(tp) = &n.type_parameters {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    if !n.extends.is_empty() {
      self.sp();
      self.p("extends");
      self.sp();
      self.list(&n.extends, ListFormat::HeritageClauseTypes, |p, x| {
        p.ts_type_name_expr(&x.type_name);
        if let Some(args) = &x.type_arguments {
          p.ts_type_args(args, ListFormat::TypeParameters)?;
        }
        Ok(())
      })?;
    }
    self.sp();
    self.p("{");
    self.list(&n.body.body, ListFormat::InterfaceMembers, |p, m| {
      p.ts_signature(m)
    })?;
    self.p("}");
    Ok(())
  }

  pub(crate) fn ts_type_alias(&mut self, n: &TSTypeAliasDeclaration<'_>) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    self.p("type");
    self.sp();
    self.name(n.id.name.as_str());
    if let Some(tp) = &n.type_parameters {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    self.sp();
    self.p("=");
    self.sp();
    self.ts_type(&n.type_annotation)?;
    self.p(";");
    Ok(())
  }

  pub(crate) fn ts_external_module(&mut self, n: &TSExternalModuleDeclaration<'_>) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    self.p("module");
    self.sp();
    self.str_lit(&n.id);
    if let Some(body) = &n.body {
      self.sp();
      self.ts_module_block(body)?;
    }
    Ok(())
  }

  pub(crate) fn ts_namespace(&mut self, n: &TSNamespaceDeclaration<'_>) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    self.p("namespace");
    self.sp();
    self.name(n.id.name.as_str());
    let mut body = &n.body;
    while let TSNamespaceDeclarationBody::TSNamespaceDeclaration(inner) = body {
      self.p(".");
      self.name(inner.id.name.as_str());
      body = &inner.body;
    }
    self.sp();
    match body {
      TSNamespaceDeclarationBody::TSModuleBlock(block) => self.ts_module_block(block),
      TSNamespaceDeclarationBody::TSNamespaceDeclaration(_) => unreachable!(),
    }
  }

  pub(crate) fn ts_global(&mut self, n: &TSGlobalDeclaration<'_>) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    self.p("global");
    self.sp();
    self.ts_module_block(&n.body)
  }

  fn ts_module_block(&mut self, block: &TSModuleBlock<'_>) -> R {
    self.p("{");
    self.w.indent();
    let body = items(&block.directives, &block.body);
    self.list(
      &body,
      ListFormat::SourceFileStatements,
      |p, item| match item {
        super::stmt::Item::Directive(d) => {
          p.str_lit(&d.expression);
          p.p(";");
          p.w.line();
          Ok(())
        },
        super::stmt::Item::Stmt(s) => p.stmt(s),
      },
    )?;
    self.w.dedent();
    self.p("}");
    Ok(())
  }

  pub(crate) fn ts_import_equals(
    &mut self,
    n: &TSImportEqualsDeclaration<'_>,
    is_export: bool,
  ) -> R {
    if is_export {
      self.p("export");
      self.sp();
    }
    self.p("import");
    self.sp();
    if n.import_kind.is_type() {
      self.p("type");
      self.sp();
    }
    self.name(n.id.name.as_str());
    self.sp();
    self.p("=");
    self.sp();
    match &n.module_reference {
      TSModuleReference::ExternalModuleReference(r) => {
        self.p("require");
        self.p("(");
        self.str_lit(&r.expression);
        self.p(")");
      },
      TSModuleReference::IdentifierReference(i) => self.name(i.name.as_str()),
      TSModuleReference::QualifiedName(q) => {
        self.ts_entity_name(&q.left);
        self.p(".");
        self.name(q.right.name.as_str());
      },
    }
    self.p(";");
    Ok(())
  }
}
