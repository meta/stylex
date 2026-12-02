//! Statements, declarations and module items.

use anyhow::bail;
use swc_core::ecma::ast::*;

use super::{Emitter, R};

impl Emitter {
  pub(crate) fn module_item(&mut self, item: &ModuleItem) -> R {
    match item {
      ModuleItem::Stmt(s) => self.stmt(s),
      ModuleItem::ModuleDecl(d) => {
        self.module_decl(d)?;
        self.w.line();
        Ok(())
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown module item"),
    }
  }

  pub(crate) fn stmt(&mut self, stmt: &Stmt) -> R {
    if self.oxc && super::super::raise::is_stmt_root(stmt) {
      let text = super::super::raise::print_stmt(self, stmt)?;
      self.p(&text);
      self.w.line();
      return Ok(());
    }
    match stmt {
      Stmt::Block(b) => return self.braced_stmts(&b.stmts),
      Stmt::Expr(e) => {
        self.expr(&e.expr)?;
        self.p(";");
      },
      Stmt::Empty(_) => self.p(";"),
      Stmt::Debugger(_) => self.p("debugger;"),
      Stmt::With(n) => {
        self.p("with");
        self.sp();
        self.p("(");
        self.expr(&n.obj)?;
        self.p(")");
        self.stmt(&n.body)?;
      },
      Stmt::Return(n) => {
        self.p("return");
        if let Some(arg) = &n.arg {
          self.sp();
          self.expr(arg)?;
        }
        self.p(";");
      },
      Stmt::Labeled(n) => {
        self.ident(&n.label);
        self.p(":");
        self.sp();
        self.stmt(&n.body)?;
      },
      Stmt::Break(n) => {
        self.p("break");
        if let Some(label) = &n.label {
          self.sp();
          self.ident(label);
        }
        self.p(";");
      },
      Stmt::Continue(n) => {
        self.p("continue");
        if let Some(label) = &n.label {
          self.sp();
          self.ident(label);
        }
        self.p(";");
      },
      Stmt::If(n) => {
        self.p("if");
        self.sp();
        self.p("(");
        self.expr(&n.test)?;
        self.p(")");
        self.sp();
        self.stmt(&n.cons)?;
        if let Some(alt) = &n.alt {
          if matches!(&*n.cons, Stmt::Block(_)) {
            self.sp();
          }
          self.p("else");
          self.sp();
          self.stmt(alt)?;
        }
      },
      Stmt::Switch(n) => {
        self.p("switch");
        self.p("(");
        self.expr(&n.discriminant)?;
        self.p(")");
        self.p("{");
        self.list(&n.cases, ListFormat::CaseBlockClauses, |e, case| {
          e.switch_case(case)
        })?;
        self.p("}");
      },
      Stmt::Throw(n) => {
        self.p("throw");
        self.sp();
        self.expr(&n.arg)?;
        self.p(";");
      },
      Stmt::Try(n) => {
        self.p("try");
        self.sp();
        self.braced_stmts(&n.block.stmts)?;
        if let Some(catch) = &n.handler {
          self.sp();
          self.p("catch");
          self.sp();
          if let Some(param) = &catch.param {
            self.p("(");
            self.pat(param)?;
            self.p(")");
          }
          self.sp();
          self.braced_stmts(&catch.body.stmts)?;
        }
        if let Some(finalizer) = &n.finalizer {
          self.sp();
          self.p("finally");
          self.braced_stmts(&finalizer.stmts)?;
        }
      },
      Stmt::While(n) => {
        self.p("while");
        self.p("(");
        self.expr(&n.test)?;
        self.p(")");
        self.stmt(&n.body)?;
      },
      Stmt::DoWhile(n) => {
        self.p("do");
        self.sp();
        self.stmt(&n.body)?;
        self.p("while");
        self.sp();
        self.p("(");
        self.expr(&n.test)?;
        self.p(")");
      },
      Stmt::For(n) => {
        self.p("for");
        self.p("(");
        match &n.init {
          Some(VarDeclOrExpr::VarDecl(v)) => self.var_decl(v)?,
          Some(VarDeclOrExpr::Expr(e)) => self.expr(e)?,
          #[allow(unreachable_patterns)]
          Some(_) => bail!("unknown for init"),
          None => {},
        }
        self.p(";");
        if let Some(test) = &n.test {
          self.sp();
          self.expr(test)?;
        }
        self.p(";");
        if let Some(update) = &n.update {
          self.sp();
          self.expr(update)?;
        }
        self.p(")");
        self.stmt(&n.body)?;
      },
      Stmt::ForIn(n) => {
        self.p("for");
        self.p("(");
        self.for_head(&n.left)?;
        self.sp();
        self.p("in");
        self.sp();
        self.expr(&n.right)?;
        self.p(")");
        self.stmt(&n.body)?;
      },
      Stmt::ForOf(n) => {
        self.p("for");
        if n.is_await {
          self.sp();
          self.p("await");
        }
        self.sp();
        self.p("(");
        self.for_head(&n.left)?;
        self.sp();
        self.p("of");
        self.sp();
        self.expr(&n.right)?;
        self.p(")");
        self.stmt(&n.body)?;
      },
      Stmt::Decl(Decl::Var(v)) => {
        self.var_decl(v)?;
        self.p(";");
      },
      Stmt::Decl(d @ Decl::Using(_)) => {
        self.decl(d)?;
        self.p(";");
      },
      Stmt::Decl(d) => self.decl(d)?,
      #[allow(unreachable_patterns)]
      _ => bail!("unknown statement"),
    }
    self.w.line();
    Ok(())
  }

  fn for_head(&mut self, head: &ForHead) -> R {
    match head {
      ForHead::VarDecl(v) => self.var_decl(v),
      ForHead::UsingDecl(u) => self.using_decl(u),
      ForHead::Pat(p) => self.pat(p),
      #[allow(unreachable_patterns)]
      _ => bail!("unknown for head"),
    }
  }

  fn switch_case(&mut self, case: &SwitchCase) -> R {
    if let Some(test) = &case.test {
      self.p("case");
      self.sp();
      self.expr(test)?;
    } else {
      self.p("default");
    }
    self.p(":");
    self.list(
      &case.cons,
      ListFormat::CaseOrDefaultClauseStatements,
      |e, s| e.stmt(s),
    )
  }

  /// `emit_braced_stmts`.
  pub(crate) fn braced_stmts(&mut self, stmts: &[Stmt]) -> R {
    self.p("{");
    let mut format = ListFormat::MultiLineBlockStatements;
    if stmts.is_empty() {
      format -= ListFormat::MultiLine | ListFormat::Indented;
    }
    self.list(stmts, format, |e, s| e.stmt(s))?;
    self.p("}");
    Ok(())
  }

  pub(crate) fn var_decl(&mut self, v: &VarDecl) -> R {
    if v.declare {
      self.p("declare");
      self.sp();
    }
    self.p(v.kind.as_str());
    self.sp();
    self.list(&v.decls, ListFormat::VariableDeclarationList, |e, d| {
      e.pat(&d.name)?;
      if let Some(init) = &d.init {
        e.sp();
        e.p("=");
        e.sp();
        e.expr(init)?;
      }
      Ok(())
    })
  }

  fn using_decl(&mut self, u: &UsingDecl) -> R {
    if u.is_await {
      self.p("await");
      self.sp();
    }
    self.p("using");
    self.sp();
    self.list(&u.decls, ListFormat::VariableDeclarationList, |e, d| {
      e.pat(&d.name)?;
      if let Some(init) = &d.init {
        e.sp();
        e.p("=");
        e.sp();
        e.expr(init)?;
      }
      Ok(())
    })
  }

  pub(crate) fn decl(&mut self, d: &Decl) -> R {
    match d {
      Decl::Class(n) => self.class_decl(n, false),
      Decl::Fn(n) => self.fn_decl(n),
      Decl::Var(v) => {
        self.var_decl(v)?;
        self.p(";");
        Ok(())
      },
      Decl::Using(u) => self.using_decl(u),
      Decl::TsEnum(n) => self.ts_enum(n),
      Decl::TsInterface(n) => self.ts_interface(n),
      Decl::TsModule(n) => self.ts_module(n),
      Decl::TsTypeAlias(n) => self.ts_type_alias(n),
      #[allow(unreachable_patterns)]
      _ => bail!("unknown declaration"),
    }
  }

  fn module_decl(&mut self, d: &ModuleDecl) -> R {
    match d {
      ModuleDecl::Import(n) => self.import_decl(n),
      ModuleDecl::ExportDecl(n) => {
        match &n.decl {
          Decl::Class(c) => {
            for dec in &c.class.decorators {
              self.decorator(dec)?;
            }
            self.p("export");
            self.sp();
            self.class_decl(c, true)?;
          },
          decl => {
            self.p("export");
            self.sp();
            self.decl(decl)?;
          },
        }
        Ok(())
      },
      ModuleDecl::ExportNamed(n) => self.named_export(n),
      ModuleDecl::ExportDefaultDecl(n) => {
        self.p("export");
        self.sp();
        self.p("default");
        self.sp();
        match &n.decl {
          DefaultDecl::Class(c) => self.class_expr(c),
          DefaultDecl::Fn(f) => self.fn_expr(f),
          DefaultDecl::TsInterfaceDecl(i) => self.ts_interface(i),
          #[allow(unreachable_patterns)]
          _ => bail!("unknown default declaration"),
        }
      },
      ModuleDecl::ExportDefaultExpr(n) => {
        self.p("export");
        self.sp();
        self.p("default");
        self.sp();
        self.expr(&n.expr)?;
        self.p(";");
        Ok(())
      },
      ModuleDecl::ExportAll(n) => {
        self.p("export");
        self.sp();
        if n.type_only {
          self.p("type");
          self.sp();
        }
        self.p("*");
        self.sp();
        self.p("from");
        self.sp();
        self.str_lit(&n.src);
        self.with_clause(n.with.as_deref())?;
        self.p(";");
        Ok(())
      },
      ModuleDecl::TsExportAssignment(n) => {
        self.p("export");
        self.sp();
        self.p("=");
        self.sp();
        self.expr(&n.expr)
      },
      ModuleDecl::TsImportEquals(n) => self.ts_import_equals(n),
      ModuleDecl::TsNamespaceExport(n) => {
        self.p("export");
        self.sp();
        self.p("as");
        self.sp();
        self.p("namespace");
        self.sp();
        self.ident(&n.id);
        self.p(";");
        Ok(())
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown module declaration"),
    }
  }

  fn with_clause(&mut self, with: Option<&ObjectLit>) -> R {
    if let Some(with) = with {
      self.sp();
      self.p("with");
      self.sp();
      self.object(with)?;
    }
    Ok(())
  }

  fn import_decl(&mut self, n: &ImportDecl) -> R {
    self.p("import");
    if n.type_only {
      self.sp();
      self.p("type");
    }
    match n.phase {
      ImportPhase::Source => {
        self.sp();
        self.p("source");
      },
      ImportPhase::Defer => {
        self.sp();
        self.p("defer");
      },
      _ => {},
    }
    self.sp();
    let mut named = Vec::new();
    let mut emitted_default = false;
    let mut emitted_ns = false;
    for specifier in &n.specifiers {
      match specifier {
        ImportSpecifier::Named(s) => named.push(s),
        ImportSpecifier::Default(s) => {
          self.ident(&s.local);
          emitted_default = true;
        },
        ImportSpecifier::Namespace(ns) => {
          if emitted_default {
            self.p(",");
            self.sp();
          }
          emitted_ns = true;
          self.p("*");
          self.sp();
          self.p("as");
          self.sp();
          self.ident(&ns.local);
        },
        #[allow(unreachable_patterns)]
        _ => bail!("unknown import specifier"),
      }
    }
    if named.is_empty() {
      if emitted_ns || emitted_default {
        self.sp();
        self.p("from");
        self.sp();
      }
    } else {
      if emitted_default {
        self.p(",");
        self.sp();
      }
      self.p("{");
      self.list(&named, ListFormat::NamedImportsOrExportsElements, |e, s| {
        if s.is_type_only {
          e.p("type");
          e.sp();
        }
        if let Some(imported) = &s.imported {
          e.module_export_name(imported);
          e.sp();
          e.p("as");
          e.sp();
        }
        e.ident(&s.local);
        Ok(())
      })?;
      self.p("}");
      self.sp();
      self.p("from");
      self.sp();
    }
    self.str_lit(&n.src);
    self.with_clause(n.with.as_deref())?;
    self.p(";");
    Ok(())
  }

  fn module_export_name(&mut self, name: &ModuleExportName) {
    match name {
      ModuleExportName::Ident(i) => self.ident(i),
      ModuleExportName::Str(s) => self.str_lit(s),
      #[allow(unreachable_patterns)]
      _ => {},
    }
  }

  fn named_export(&mut self, n: &NamedExport) -> R {
    let mut namespace = None;
    let mut has_namespace = false;
    let mut named = Vec::new();
    for s in &n.specifiers {
      match s {
        ExportSpecifier::Namespace(ns) => {
          has_namespace = true;
          if namespace.is_none() {
            namespace = Some(ns);
          }
        },
        ExportSpecifier::Default(_) => bail!("export default from"),
        ExportSpecifier::Named(s) => named.push(s),
        #[allow(unreachable_patterns)]
        _ => bail!("unknown export specifier"),
      }
    }
    let has_named = !named.is_empty();
    self.p("export");
    if n.type_only {
      self.sp();
      self.p("type");
    }
    self.sp();
    if let Some(ns) = namespace {
      self.p("*");
      self.sp();
      self.p("as");
      self.sp();
      self.module_export_name(&ns.name);
      if has_named {
        self.p(",");
        self.sp();
      }
    }
    if has_named || !has_namespace {
      self.p("{");
      self.list(&named, ListFormat::NamedImportsOrExportsElements, |e, s| {
        if s.is_type_only {
          e.p("type");
          e.sp();
        }
        e.module_export_name(&s.orig);
        if let Some(exported) = &s.exported {
          e.sp();
          e.p("as");
          e.sp();
          e.module_export_name(exported);
        }
        Ok(())
      })?;
      self.p("}");
    }
    if let Some(src) = &n.src {
      self.sp();
      self.p("from");
      self.sp();
      self.str_lit(src);
      self.with_clause(n.with.as_deref())?;
    }
    self.p(";");
    Ok(())
  }
}
