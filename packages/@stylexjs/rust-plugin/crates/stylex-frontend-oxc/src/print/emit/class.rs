//! Objects, functions and classes.

use anyhow::bail;
use swc_core::ecma::ast::*;

use super::{Emitter, Prec, R};

impl Emitter {
  pub(crate) fn object(&mut self, n: &ObjectLit) -> R {
    self.p("{");
    let new_line = !n.props.is_empty();
    if new_line {
      self.w.line();
    }
    let mut format =
      ListFormat::ObjectLiteralExpressionProperties | ListFormat::CanSkipTrailingComma;
    if !new_line {
      format -= ListFormat::MultiLine | ListFormat::Indented;
    }
    self.list(&n.props, format, |e, prop| match prop {
      PropOrSpread::Spread(s) => {
        e.p("...");
        e.expr(&s.expr)
      },
      PropOrSpread::Prop(p) => e.prop(p),
      #[allow(unreachable_patterns)]
      _ => bail!("unknown property"),
    })?;
    if new_line {
      self.w.line();
    }
    self.p("}");
    Ok(())
  }

  pub(crate) fn prop(&mut self, p: &Prop) -> R {
    match p {
      Prop::Shorthand(i) => {
        self.ident(i);
        Ok(())
      },
      Prop::KeyValue(kv) => {
        self.prop_name(&kv.key)?;
        self.p(":");
        self.sp();
        self.expr(&kv.value)
      },
      Prop::Assign(a) => {
        self.ident(&a.key);
        self.p("=");
        self.expr(&a.value)
      },
      Prop::Getter(g) => {
        self.p("get");
        self.sp();
        self.prop_name(&g.key)?;
        self.sp();
        self.fn_trailing(&g.function)
      },
      Prop::Setter(s) => {
        self.p("set");
        self.sp();
        self.prop_name(&s.key)?;
        self.sp();
        if let Some(tp) = &s.function.type_params {
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.fn_params(&s.function)?;
        if let Some(ty) = &s.function.return_type {
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
        match &s.function.body {
          Some(body) => self.braced_stmts(&body.stmts),
          None => {
            self.p(";");
            Ok(())
          },
        }
      },
      Prop::Method(m) => {
        if m.function.is_async {
          self.p("async");
          self.sp();
        }
        if m.function.is_generator {
          self.p("*");
        }
        self.prop_name(&m.key)?;
        self.sp();
        self.fn_trailing(&m.function)
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown property"),
    }
  }

  pub(crate) fn prop_name(&mut self, key: &PropName) -> R {
    match key {
      PropName::Ident(i) => self.ident_name(i),
      PropName::Str(s) => self.str_lit(s),
      PropName::Num(n) => {
        self.num_lit(n, false);
      },
      PropName::BigInt(b) => self.bigint(b),
      PropName::Computed(c) => self.computed(c)?,
      #[allow(unreachable_patterns)]
      _ => bail!("unknown property name"),
    }
    Ok(())
  }

  /// `emit_fn_trailing`: `<T>(params): R {body}`.
  pub(crate) fn fn_trailing(&mut self, f: &Function) -> R {
    if let Some(tp) = &f.type_params {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    self.fn_params(f)?;
    if let Some(ty) = &f.return_type {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    match &f.body {
      Some(body) => {
        self.sp();
        self.braced_stmts(&body.stmts)
      },
      None => {
        self.p(";");
        Ok(())
      },
    }
  }

  fn fn_params(&mut self, f: &Function) -> R {
    self.p("(");
    if let Some(this) = &f.this_param {
      self.ts_this_param(this)?;
      if !f.params.is_empty() {
        self.p(",");
        self.sp();
      }
    }
    self.list(&f.params, ListFormat::CommaListElements, |e, p| e.param(p))?;
    self.p(")");
    Ok(())
  }

  pub(crate) fn param(&mut self, p: &Param) -> R {
    self.list(&p.decorators, ListFormat::Decorators, |e, d| e.decorator(d))?;
    self.pat(&p.pat)
  }

  pub(crate) fn decorator(&mut self, d: &Decorator) -> R {
    self.p("@");
    self.expr(&d.expr)?;
    self.w.line();
    Ok(())
  }

  pub(crate) fn fn_expr(&mut self, n: &FnExpr) -> R {
    if n.function.is_async {
      self.p("async");
      self.sp();
    }
    self.p("function");
    if n.function.is_generator {
      self.p("*");
    }
    if let Some(i) = &n.ident {
      self.sp();
      self.ident(i);
    }
    self.fn_trailing(&n.function)
  }

  pub(crate) fn fn_decl(&mut self, n: &FnDecl) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    if n.function.is_async {
      self.p("async");
      self.sp();
    }
    self.p("function");
    if n.function.is_generator {
      self.p("*");
    }
    self.sp();
    self.ident(&n.ident);
    self.fn_trailing(&n.function)
  }

  pub(crate) fn class_decl(&mut self, n: &ClassDecl, skip_decorators: bool) -> R {
    if n.declare {
      self.p("declare");
      self.sp();
    }
    if !skip_decorators {
      for d in &n.class.decorators {
        self.decorator(d)?;
      }
    }
    if n.class.is_abstract {
      self.p("abstract");
      self.sp();
    }
    self.p("class");
    self.sp();
    self.ident(&n.ident);
    if let Some(tp) = &n.class.type_params {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    self.class_trailing(&n.class)
  }

  pub(crate) fn class_expr(&mut self, n: &ClassExpr) -> R {
    for d in &n.class.decorators {
      self.decorator(d)?;
    }
    if n.class.is_abstract {
      self.p("abstract");
      self.sp();
    }
    self.p("class");
    if let Some(i) = &n.ident {
      self.sp();
      self.ident(i);
      if let Some(tp) = &n.class.type_params {
        self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
      }
    }
    self.class_trailing(&n.class)
  }

  fn class_trailing(&mut self, c: &Class) -> R {
    if let Some(super_class) = &c.super_class {
      self.sp();
      self.p("extends");
      self.sp();
      self.expr_prec(super_class, Prec::Postfix)?;
      if let Some(args) = &c.super_type_params {
        self.ts_type_args(args, ListFormat::TypeParameters)?;
      }
    }
    if !c.implements.is_empty() {
      self.sp();
      self.p("implements");
      self.sp();
      self.list(&c.implements, ListFormat::ClassHeritageClauses, |e, i| {
        e.ts_expr_with_type_args(i)
      })?;
    }
    self.sp();
    self.p("{");
    self.list(&c.body, ListFormat::ClassMembers, |e, m| e.class_member(m))?;
    self.p("}");
    Ok(())
  }

  fn accessibility(&mut self, a: Option<Accessibility>) {
    if let Some(a) = a {
      self.p(match a {
        Accessibility::Public => "public",
        Accessibility::Protected => "protected",
        Accessibility::Private => "private",
      });
      self.sp();
    }
  }

  fn key(&mut self, key: &Key) -> R {
    match key {
      Key::Private(p) => {
        self.private_name(p);
        Ok(())
      },
      Key::Public(p) => self.prop_name(p),
      #[allow(unreachable_patterns)]
      _ => bail!("unknown key"),
    }
  }

  fn class_member(&mut self, m: &ClassMember) -> R {
    match m {
      ClassMember::Constructor(c) => {
        self.accessibility(c.accessibility);
        self.p("constructor");
        self.p("(");
        self.list(&c.params, ListFormat::Parameters, |e, p| match p {
          ParamOrTsParamProp::Param(p) => e.param(p),
          ParamOrTsParamProp::TsParamProp(p) => e.ts_param_prop(p),
          #[allow(unreachable_patterns)]
          _ => bail!("unknown parameter"),
        })?;
        self.p(")");
        match &c.body {
          Some(body) => self.braced_stmts(&body.stmts),
          None => {
            self.p(";");
            Ok(())
          },
        }
      },
      ClassMember::Method(m) => {
        for d in &m.function.decorators {
          self.decorator(d)?;
        }
        self.accessibility(m.accessibility);
        if m.is_static {
          self.p("static");
          self.sp();
        }
        if m.is_abstract {
          self.p("abstract");
          self.sp();
        }
        if m.is_override {
          self.p("override");
          self.sp();
        }
        self.method_key(m.kind, &m.function, |e| e.prop_name(&m.key))?;
        if m.is_optional {
          self.p("?");
        }
        if let Some(tp) = &m.function.type_params {
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.fn_params(&m.function)?;
        if let Some(ty) = &m.function.return_type {
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
        match &m.function.body {
          Some(body) => {
            self.sp();
            self.braced_stmts(&body.stmts)
          },
          None => {
            self.p(";");
            Ok(())
          },
        }
      },
      ClassMember::PrivateMethod(m) => {
        if m.is_static {
          self.p("static");
          self.sp();
        }
        self.method_key(m.kind, &m.function, |e| {
          e.private_name(&m.key);
          Ok(())
        })?;
        self.fn_trailing(&m.function)
      },
      ClassMember::ClassProp(p) => {
        for d in &p.decorators {
          self.decorator(d)?;
        }
        if p.declare {
          self.p("declare");
          self.sp();
        }
        self.accessibility(p.accessibility);
        if p.is_static {
          self.p("static");
          self.sp();
        }
        if p.is_abstract {
          self.p("abstract");
          self.sp();
        }
        if p.is_override {
          self.p("override");
          self.sp();
        }
        if p.readonly {
          self.p("readonly");
          self.sp();
        }
        self.prop_name(&p.key)?;
        self.class_prop_tail(
          p.is_optional,
          p.definite,
          p.type_ann.as_deref(),
          p.value.as_deref(),
        )
      },
      ClassMember::PrivateProp(p) => {
        self.list(&p.decorators, ListFormat::Decorators, |e, d| e.decorator(d))?;
        self.accessibility(p.accessibility);
        if p.is_static {
          self.p("static");
          self.sp();
        }
        if p.is_override {
          self.p("override");
          self.sp();
        }
        if p.readonly {
          self.p("readonly");
          self.sp();
        }
        self.private_name(&p.key);
        self.class_prop_tail(
          p.is_optional,
          p.definite,
          p.type_ann.as_deref(),
          p.value.as_deref(),
        )
      },
      ClassMember::TsIndexSignature(s) => self.ts_index_signature(s),
      ClassMember::Empty(_) => {
        self.p(";");
        Ok(())
      },
      ClassMember::StaticBlock(b) => {
        self.p("static");
        self.braced_stmts(&b.body.stmts)
      },
      ClassMember::AutoAccessor(a) => {
        self.list(&a.decorators, ListFormat::Decorators, |e, d| e.decorator(d))?;
        self.accessibility(a.accessibility);
        if a.is_static {
          self.p("static");
          self.sp();
        }
        if a.is_abstract {
          self.p("abstract");
          self.sp();
        }
        if a.is_override {
          self.p("override");
          self.sp();
        }
        self.p("accessor");
        self.sp();
        self.key(&a.key)?;
        if let Some(ty) = &a.type_ann {
          if a.definite {
            self.p("!");
          }
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
        if let Some(init) = &a.value {
          self.sp();
          self.p("=");
          self.sp();
          self.expr(init)?;
        }
        self.p(";");
        Ok(())
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown class member"),
    }
  }

  fn method_key(&mut self, kind: MethodKind, f: &Function, key: impl FnOnce(&mut Self) -> R) -> R {
    match kind {
      MethodKind::Method => {
        if f.is_async {
          self.p("async");
          self.sp();
        }
        if f.is_generator {
          self.p("*");
        }
      },
      MethodKind::Getter => {
        self.p("get");
        self.sp();
      },
      MethodKind::Setter => {
        self.p("set");
        self.sp();
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown method kind"),
    }
    key(self)
  }

  fn class_prop_tail(
    &mut self,
    optional: bool,
    definite: bool,
    type_ann: Option<&TsTypeAnn>,
    value: Option<&Expr>,
  ) -> R {
    if optional {
      self.p("?");
    }
    if let Some(ty) = type_ann {
      if definite {
        self.p("!");
      }
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    if let Some(v) = value {
      self.sp();
      self.p("=");
      self.sp();
      if matches!(v, Expr::Seq(_)) {
        self.p("(");
        self.expr(v)?;
        self.p(")");
      } else {
        self.expr(v)?;
      }
    }
    self.p(";");
    Ok(())
  }
}
