//! TypeScript types and declarations.

use anyhow::bail;
use swc_core::ecma::ast::*;

use super::{Emitter, R};

/// A generic function type starts with its type parameter opener.
pub(crate) fn type_starts_with_lt(mut ty: &TsType) -> bool {
  loop {
    ty = match ty {
      TsType::TsFnOrConstructorType(TsFnOrConstructorType::TsFnType(n)) => {
        return n.type_params.is_some();
      },
      TsType::TsArrayType(n) => &n.elem_type,
      TsType::TsOptionalType(n) => &n.type_ann,
      TsType::TsIndexedAccessType(n) => &n.obj_type,
      TsType::TsConditionalType(n) => &n.check_type,
      TsType::TsUnionOrIntersectionType(n) => {
        let types = match n {
          TsUnionOrIntersectionType::TsUnionType(n) => &n.types,
          TsUnionOrIntersectionType::TsIntersectionType(n) => &n.types,
          #[allow(unreachable_patterns)]
          _ => return false,
        };
        match types.first() {
          Some(first) => first,
          None => return false,
        }
      },
      _ => return false,
    };
  }
}

fn true_plus_minus(e: &mut Emitter, tpm: TruePlusMinus) {
  match tpm {
    TruePlusMinus::True => {},
    TruePlusMinus::Plus => e.p("+"),
    TruePlusMinus::Minus => e.p("-"),
    #[allow(unreachable_patterns)]
    _ => {},
  }
}

impl Emitter {
  pub(crate) fn ts_type_ann(&mut self, ty: &TsTypeAnn) -> R {
    self.ts_type(&ty.type_ann)
  }

  pub(crate) fn ts_type_param_decl(&mut self, n: &TsTypeParamDecl, format: ListFormat) -> R {
    self.p("<");
    self.list(&n.params, format, |e, p| e.ts_type_param(p))?;
    self.p(">");
    Ok(())
  }

  pub(crate) fn ts_type_args(&mut self, n: &TsTypeParamInstantiation, format: ListFormat) -> R {
    self.p("<");
    if n.params.first().is_some_and(|ty| type_starts_with_lt(ty)) {
      self.sp();
    }
    self.list(&n.params, format, |e, t| e.ts_type(t))?;
    self.p(">");
    Ok(())
  }

  fn ts_type_param(&mut self, p: &TsTypeParam) -> R {
    if p.is_const {
      self.p("const");
      self.sp();
    }
    if p.is_in {
      self.p("in");
      self.sp();
    }
    if p.is_out {
      self.p("out");
      self.sp();
    }
    self.ident(&p.name);
    if let Some(c) = &p.constraint {
      self.sp();
      self.p("extends");
      self.sp();
      self.ts_type(c)?;
    }
    if let Some(d) = &p.default {
      self.sp();
      self.p("=");
      self.sp();
      self.ts_type(d)?;
    }
    Ok(())
  }

  pub(crate) fn ts_this_param(&mut self, n: &TsThisParam) -> R {
    self.p("this");
    if let Some(ty) = &n.type_ann {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    Ok(())
  }

  pub(crate) fn ts_expr_with_type_args(&mut self, n: &TsExprWithTypeArgs) -> R {
    self.expr(&n.expr)?;
    if let Some(args) = &n.type_args {
      self.ts_type_args(args, ListFormat::TypeParameters)?;
    }
    Ok(())
  }

  pub(crate) fn ts_param_prop(&mut self, n: &TsParamProp) -> R {
    self.list(&n.decorators, ListFormat::Decorators, |e, d| e.decorator(d))?;
    if let Some(a) = n.accessibility {
      self.p(match a {
        Accessibility::Public => "public",
        Accessibility::Protected => "protected",
        Accessibility::Private => "private",
      });
      self.sp();
    }
    if n.is_override {
      self.p("override");
      self.sp();
    }
    if n.readonly {
      self.p("readonly");
      self.sp();
    }
    match &n.param {
      TsParamPropParam::Ident(i) => self.binding_ident(i),
      TsParamPropParam::Assign(a) => self.pat(&Pat::Assign(a.clone())),
      #[allow(unreachable_patterns)]
      _ => bail!("unknown parameter property"),
    }
  }

  fn ts_fn_param(&mut self, p: &TsFnParam) -> R {
    match p {
      TsFnParam::Ident(n) => self.binding_ident(n),
      TsFnParam::Array(n) => self.pat(&Pat::Array(n.clone())),
      TsFnParam::Rest(n) => self.pat(&Pat::Rest(n.clone())),
      TsFnParam::Object(n) => self.pat(&Pat::Object(n.clone())),
      #[allow(unreachable_patterns)]
      _ => bail!("unknown function type parameter"),
    }
  }

  fn ts_fn_params(&mut self, params: &[TsFnParam]) -> R {
    self.p("(");
    self.list(params, ListFormat::Parameters, |e, p| e.ts_fn_param(p))?;
    self.p(")");
    Ok(())
  }

  fn ts_entity_name(&mut self, n: &TsEntityName) {
    match n {
      TsEntityName::TsQualifiedName(q) => {
        self.ts_entity_name(&q.left);
        self.p(".");
        self.ident_name(&q.right);
      },
      TsEntityName::Ident(i) => self.ident(i),
      #[allow(unreachable_patterns)]
      _ => {},
    }
  }

  fn ts_lit(&mut self, lit: &TsLit) -> R {
    match lit {
      TsLit::BigInt(b) => self.bigint(b),
      TsLit::Number(n) => {
        self.num_lit(n, false);
      },
      TsLit::Str(s) => self.str_lit(s),
      TsLit::Bool(b) => self.p(if b.value { "true" } else { "false" }),
      TsLit::Tpl(t) => {
        self.p("`");
        for (i, quasi) in t.quasis.iter().enumerate() {
          if i > 0 {
            self.p("${");
            self.ts_type(&t.types[i - 1])?;
            self.p("}");
          }
          self.tpl_element(quasi);
        }
        self.p("`");
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown literal type"),
    }
    Ok(())
  }

  fn ts_import_type(&mut self, n: &TsImportType) -> R {
    self.p("import");
    self.p("(");
    self.str_lit(&n.arg);
    if let Some(attributes) = &n.attributes {
      self.p(",");
      self.sp();
      self.p("{");
      self.w.line();
      self.w.indent();
      self.p("with");
      self.p(":");
      self.sp();
      self.object(&attributes.with)?;
      self.w.dedent();
      self.w.line();
      self.p("}");
    }
    self.p(")");
    if let Some(q) = &n.qualifier {
      self.p(".");
      self.ts_entity_name(q);
    }
    if let Some(args) = &n.type_args {
      self.ts_type_args(args, ListFormat::TypeParameters)?;
    }
    Ok(())
  }

  pub(crate) fn ts_type(&mut self, ty: &TsType) -> R {
    match ty {
      TsType::TsKeywordType(k) => self.p(match k.kind {
        TsKeywordTypeKind::TsAnyKeyword => "any",
        TsKeywordTypeKind::TsUnknownKeyword => "unknown",
        TsKeywordTypeKind::TsNumberKeyword => "number",
        TsKeywordTypeKind::TsObjectKeyword => "object",
        TsKeywordTypeKind::TsBooleanKeyword => "boolean",
        TsKeywordTypeKind::TsBigIntKeyword => "bigint",
        TsKeywordTypeKind::TsStringKeyword => "string",
        TsKeywordTypeKind::TsSymbolKeyword => "symbol",
        TsKeywordTypeKind::TsVoidKeyword => "void",
        TsKeywordTypeKind::TsUndefinedKeyword => "undefined",
        TsKeywordTypeKind::TsNullKeyword => "null",
        TsKeywordTypeKind::TsNeverKeyword => "never",
        TsKeywordTypeKind::TsIntrinsicKeyword => "intrinsic",
        #[allow(unreachable_patterns)]
        _ => bail!("unknown keyword type"),
      }),
      TsType::TsThisType(_) => self.p("this"),
      TsType::TsFnOrConstructorType(f) => match f {
        TsFnOrConstructorType::TsFnType(n) => {
          if let Some(tp) = &n.type_params {
            self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
          }
          self.ts_fn_params(&n.params)?;
          self.sp();
          self.p("=>");
          self.sp();
          self.ts_type_ann(&n.type_ann)?;
        },
        TsFnOrConstructorType::TsConstructorType(n) => {
          if n.is_abstract {
            self.p("abstract");
            self.sp();
          }
          self.p("new");
          if let Some(tp) = &n.type_params {
            self.sp();
            self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
          }
          self.ts_fn_params(&n.params)?;
          self.sp();
          self.p("=>");
          self.sp();
          self.ts_type_ann(&n.type_ann)?;
        },
        #[allow(unreachable_patterns)]
        _ => bail!("unknown function type"),
      },
      TsType::TsTypeRef(n) => {
        self.ts_entity_name(&n.type_name);
        if let Some(args) = &n.type_params {
          self.ts_type_args(args, ListFormat::TypeArguments)?;
        }
      },
      TsType::TsTypeQuery(n) => {
        self.p("typeof");
        self.sp();
        match &n.expr_name {
          TsTypeQueryExpr::TsEntityName(e) => self.ts_entity_name(e),
          TsTypeQueryExpr::Import(i) => self.ts_import_type(i)?,
          #[allow(unreachable_patterns)]
          _ => bail!("unknown type query"),
        }
        if let Some(args) = &n.type_args {
          self.ts_type_args(args, ListFormat::TypeParameters)?;
        }
      },
      TsType::TsTypeLit(n) => {
        self.p("{");
        self.list(
          &n.members,
          ListFormat::MultiLineTypeLiteralMembers,
          |e, m| e.ts_type_element(m),
        )?;
        self.p("}");
      },
      TsType::TsArrayType(n) => {
        self.ts_type(&n.elem_type)?;
        self.p("[");
        self.p("]");
      },
      TsType::TsTupleType(n) => {
        self.p("[");
        self.list(&n.elem_types, ListFormat::TupleTypeElements, |e, el| {
          if let Some(label) = &el.label {
            e.pat(label)?;
            e.p(":");
            e.sp();
          }
          e.ts_type(&el.ty)
        })?;
        self.p("]");
      },
      TsType::TsOptionalType(n) => {
        self.ts_type(&n.type_ann)?;
        self.p("?");
      },
      TsType::TsRestType(n) => {
        self.p("...");
        self.ts_type(&n.type_ann)?;
      },
      TsType::TsUnionOrIntersectionType(u) => match u {
        TsUnionOrIntersectionType::TsUnionType(n) => {
          self.list(&n.types, ListFormat::UnionTypeConstituents, |e, t| {
            e.ts_type(t)
          })?
        },
        TsUnionOrIntersectionType::TsIntersectionType(n) => self.list(
          &n.types,
          ListFormat::IntersectionTypeConstituents,
          |e, t| e.ts_type(t),
        )?,
        #[allow(unreachable_patterns)]
        _ => bail!("unknown union type"),
      },
      TsType::TsConditionalType(n) => {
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
      TsType::TsInferType(n) => {
        self.p("infer");
        self.sp();
        self.ts_type_param(&n.type_param)?;
      },
      TsType::TsParenthesizedType(n) => {
        self.p("(");
        self.ts_type(&n.type_ann)?;
        self.p(")");
      },
      TsType::TsTypeOperator(n) => {
        self.p(match n.op {
          TsTypeOperatorOp::KeyOf => "keyof",
          TsTypeOperatorOp::Unique => "unique",
          TsTypeOperatorOp::ReadOnly => "readonly",
          #[allow(unreachable_patterns)]
          _ => bail!("unknown type operator"),
        });
        self.sp();
        self.ts_type(&n.type_ann)?;
      },
      TsType::TsIndexedAccessType(n) => {
        self.ts_type(&n.obj_type)?;
        self.p("[");
        self.ts_type(&n.index_type)?;
        self.p("]");
      },
      TsType::TsMappedType(n) => {
        self.p("{");
        self.w.line();
        self.w.indent();
        if let Some(tpm) = n.readonly {
          true_plus_minus(self, tpm);
          self.p("readonly");
          self.sp();
        }
        self.p("[");
        self.ident(&n.type_param.name);
        if let Some(c) = &n.type_param.constraint {
          self.sp();
          self.p("in");
          self.sp();
          self.ts_type(c)?;
        }
        if let Some(d) = &n.type_param.default {
          self.sp();
          self.p("=");
          self.sp();
          self.ts_type(d)?;
        }
        if let Some(name_type) = &n.name_type {
          self.sp();
          self.p("as");
          self.sp();
          self.ts_type(name_type)?;
        }
        self.p("]");
        if let Some(tpm) = n.optional {
          true_plus_minus(self, tpm);
          self.p("?");
        }
        if let Some(ty) = &n.type_ann {
          self.p(":");
          self.sp();
          self.ts_type(ty)?;
        }
        self.p(";");
        self.w.line();
        self.w.dedent();
        self.p("}");
      },
      TsType::TsLitType(n) => self.ts_lit(&n.lit)?,
      TsType::TsTypePredicate(n) => {
        if n.asserts {
          self.p("asserts");
          self.sp();
        }
        match &n.param_name {
          TsThisTypeOrIdent::TsThisType(_) => self.p("this"),
          TsThisTypeOrIdent::Ident(i) => self.ident(i),
          #[allow(unreachable_patterns)]
          _ => bail!("unknown predicate"),
        }
        if let Some(ty) = &n.type_ann {
          self.sp();
          self.p("is");
          self.sp();
          self.ts_type_ann(ty)?;
        }
      },
      TsType::TsImportType(n) => self.ts_import_type(n)?,
      #[allow(unreachable_patterns)]
      _ => bail!("unknown type"),
    }
    Ok(())
  }

  fn ts_type_element(&mut self, m: &TsTypeElement) -> R {
    match m {
      TsTypeElement::TsCallSignatureDecl(n) => {
        if let Some(tp) = &n.type_params {
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.ts_fn_params(&n.params)?;
        if let Some(ty) = &n.type_ann {
          self.sp();
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
      },
      TsTypeElement::TsConstructSignatureDecl(n) => {
        self.p("new");
        if let Some(tp) = &n.type_params {
          self.sp();
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.ts_fn_params(&n.params)?;
        if let Some(ty) = &n.type_ann {
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
      },
      TsTypeElement::TsPropertySignature(n) => {
        if n.readonly {
          self.p("readonly");
          self.sp();
        }
        self.ts_key(&n.key, n.computed)?;
        if n.optional {
          self.p("?");
        }
        if let Some(ty) = &n.type_ann {
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
      },
      TsTypeElement::TsMethodSignature(n) => {
        self.ts_key(&n.key, n.computed)?;
        if n.optional {
          self.p("?");
        }
        if let Some(tp) = &n.type_params {
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.ts_fn_params(&n.params)?;
        if let Some(ty) = &n.type_ann {
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
      },
      TsTypeElement::TsIndexSignature(n) => self.ts_index_signature(n)?,
      TsTypeElement::TsGetterSignature(n) => {
        self.p("get");
        self.sp();
        self.ts_key(&n.key, n.computed)?;
        self.p("(");
        self.p(")");
        if let Some(ty) = &n.type_ann {
          self.p(":");
          self.sp();
          self.ts_type(&ty.type_ann)?;
        }
      },
      TsTypeElement::TsSetterSignature(n) => {
        self.p("set");
        self.sp();
        self.ts_key(&n.key, n.computed)?;
        self.p("(");
        self.ts_fn_param(&n.param)?;
        self.p(")");
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown type element"),
    }
    self.p(";");
    Ok(())
  }

  fn ts_key(&mut self, key: &Expr, computed: bool) -> R {
    if computed {
      self.p("[");
      self.expr(key)?;
      self.p("]");
      Ok(())
    } else {
      self.expr(key)
    }
  }

  pub(crate) fn ts_index_signature(&mut self, n: &TsIndexSignature) -> R {
    if n.readonly {
      self.p("readonly");
      self.sp();
    }
    self.p("[");
    self.list(&n.params, ListFormat::Parameters, |e, p| e.ts_fn_param(p))?;
    self.p("]");
    if let Some(ty) = &n.type_ann {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    Ok(())
  }

  pub(crate) fn ts_enum(&mut self, n: &TsEnumDecl) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    if n.is_const {
      self.p("const");
      self.sp();
    }
    self.p("enum");
    self.sp();
    self.ident(&n.id);
    self.sp();
    self.p("{");
    self.list(&n.members, ListFormat::EnumMembers, |e, m| {
      match &m.id {
        TsEnumMemberId::Ident(i) => e.ident(i),
        TsEnumMemberId::Str(s) => e.str_lit(s),
        #[allow(unreachable_patterns)]
        _ => bail!("unknown enum member"),
      }
      if let Some(init) = &m.init {
        e.sp();
        e.p("=");
        e.sp();
        e.expr(init)?;
      }
      Ok(())
    })?;
    self.p("}");
    Ok(())
  }

  pub(crate) fn ts_interface(&mut self, n: &TsInterfaceDecl) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    self.p("interface");
    self.sp();
    self.ident(&n.id);
    if let Some(tp) = &n.type_params {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    if !n.extends.is_empty() {
      self.sp();
      self.p("extends");
      self.sp();
      self.list(&n.extends, ListFormat::HeritageClauseTypes, |e, x| {
        e.ts_expr_with_type_args(x)
      })?;
    }
    self.sp();
    self.p("{");
    self.list(&n.body.body, ListFormat::InterfaceMembers, |e, m| {
      e.ts_type_element(m)
    })?;
    self.p("}");
    Ok(())
  }

  pub(crate) fn ts_type_alias(&mut self, n: &TsTypeAliasDecl) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    self.p("type");
    self.sp();
    self.ident(&n.id);
    if let Some(tp) = &n.type_params {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    self.sp();
    self.p("=");
    self.sp();
    self.ts_type(&n.type_ann)?;
    self.p(";");
    Ok(())
  }

  pub(crate) fn ts_module(&mut self, n: &TsModuleDecl) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    if n.global {
      self.p("global");
    } else {
      match &n.id {
        TsModuleName::Ident(i) => {
          self.p("namespace");
          self.sp();
          self.ident(i);
        },
        TsModuleName::Str(s) => {
          self.p("module");
          self.sp();
          self.str_lit(s);
        },
        #[allow(unreachable_patterns)]
        _ => bail!("unknown module name"),
      }
    }
    if let Some(mut body) = n.body.as_ref() {
      while let TsNamespaceBody::TsNamespaceDecl(decl) = body {
        self.p(".");
        self.ident(&decl.id);
        body = &decl.body;
      }
      self.sp();
      self.ts_namespace_body(body)?;
    }
    Ok(())
  }

  fn ts_namespace_body(&mut self, body: &TsNamespaceBody) -> R {
    self.p("{");
    self.w.indent();
    match body {
      TsNamespaceBody::TsModuleBlock(b) => {
        self.list(&b.body, ListFormat::SourceFileStatements, |e, item| {
          e.module_item(item)
        })?
      },
      TsNamespaceBody::TsNamespaceDecl(d) => {
        if d.declare {
          self.p("declare");
          self.sp();
        }
        self.p("namespace");
        self.sp();
        self.ident(&d.id);
        self.sp();
        self.ts_namespace_body(&d.body)?;
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown namespace body"),
    }
    self.w.dedent();
    self.p("}");
    Ok(())
  }

  pub(crate) fn ts_import_equals(&mut self, n: &TsImportEqualsDecl) -> R {
    if n.is_export {
      self.p("export");
      self.sp();
    }
    self.p("import");
    self.sp();
    if n.is_type_only {
      self.p("type");
      self.sp();
    }
    self.ident(&n.id);
    self.sp();
    self.p("=");
    self.sp();
    match &n.module_ref {
      TsModuleRef::TsEntityName(e) => self.ts_entity_name(e),
      TsModuleRef::TsExternalModuleRef(r) => {
        self.p("require");
        self.p("(");
        self.str_lit(&r.expr);
        self.p(")");
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown module reference"),
    }
    self.p(";");
    Ok(())
  }
}
