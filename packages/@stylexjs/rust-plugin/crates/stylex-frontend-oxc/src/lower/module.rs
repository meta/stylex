//! Lowering: program, module declarations, imports and exports.

use oxc_ast::ast;
use oxc_span::GetSpan;
use swc_core::ecma::ast as ir;
use swc_core::ecma::atoms::Atom;

use super::stmt::Item;
use super::{LResult, Lowerer};

impl Lowerer<'_> {
  pub(crate) fn lower_module(&mut self, program: &ast::Program<'_>) -> LResult<ir::Module> {
    let mut body = Vec::with_capacity(program.directives.len() + program.body.len());
    for directive in &program.directives {
      body.push(ir::ModuleItem::Stmt(self.lower_directive(directive)));
    }
    for stmt in &program.body {
      body.push(match self.lower_item(stmt)? {
        Item::Stmt(stmt) => ir::ModuleItem::Stmt(stmt),
        Item::ModuleDecl(decl) => ir::ModuleItem::ModuleDecl(decl),
      });
    }
    // SWC spans the module from its first token (or shebang) to the end of
    // its last token.
    let first = self.tokens.first().map(oxc_parser::Token::start);
    let last = self.tokens.last().map(oxc_parser::Token::end);
    let (start, end) = match (first, last) {
      (Some(start), Some(end)) => (start, end),
      _ => (0, 0),
    };
    let start = match &program.hashbang {
      Some(hashbang) => hashbang.span.start.min(start),
      None => start,
    };
    let end = match &program.hashbang {
      Some(hashbang) if first.is_none() => hashbang.span.end,
      _ => end,
    };
    Ok(ir::Module {
      span: self.span_of(start, end),
      body,
      shebang: program
        .hashbang
        .as_ref()
        .map(|hashbang| Atom::from(hashbang.value.as_str())),
    })
  }

  pub(crate) fn lower_module_decl(
    &mut self,
    decl: &ast::ModuleDeclaration<'_>,
  ) -> LResult<ir::ModuleDecl> {
    use ast::ModuleDeclaration as M;
    Ok(match decl {
      M::ImportDeclaration(import) => ir::ModuleDecl::Import(self.lower_import(import)?),
      M::ExportAllDeclaration(export) => {
        let src = Box::new(self.lower_str(&export.source));
        let with = self.lower_with_clause(export.with_clause.as_deref())?;
        let type_only = export.export_kind == ast::ImportOrExportKind::Type;
        match &export.exported {
          Some(exported) => {
            let star = self.expect_token_after(
              export.span.start + "export".len() as u32,
              "*",
              export.span,
            )?;
            let star = if type_only {
              self
                .find_token(export.span.start, exported.span().start, "*")
                .unwrap_or(star)
            } else {
              star
            };
            ir::ModuleDecl::ExportNamed(ir::NamedExport {
              span: self.span(export.span),
              specifiers: vec![ir::ExportSpecifier::Namespace(
                ir::ExportNamespaceSpecifier {
                  span: self.span_of(star.start, exported.span().end),
                  name: self.lower_module_export_name(exported),
                },
              )],
              src: Some(src),
              type_only,
              with,
            })
          },
          None => ir::ModuleDecl::ExportAll(ir::ExportAll {
            span: self.span(export.span),
            src,
            type_only,
            with,
          }),
        }
      },
      M::ExportDefaultDeclaration(export) => self.lower_export_default(export)?,
      M::ExportDeclaration(export) => match &export.declaration {
        ast::Declaration::TSImportEqualsDeclaration(decl) => ir::ModuleDecl::TsImportEquals(
          Box::new(self.lower_ts_import_equals(decl, true, export.span)?),
        ),
        declaration => ir::ModuleDecl::ExportDecl(ir::ExportDecl {
          span: self.span(export.span),
          decl: self.lower_decl(declaration)?,
        }),
      },
      M::ExportNamedDeclaration(export) => ir::ModuleDecl::ExportNamed(ir::NamedExport {
        span: self.span(export.span),
        specifiers: self.lower_export_specifiers(&export.specifiers),
        src: None,
        type_only: export.export_kind == ast::ImportOrExportKind::Type,
        with: None,
      }),
      M::ExportFromDeclaration(export) => ir::ModuleDecl::ExportNamed(ir::NamedExport {
        span: self.span(export.span),
        specifiers: self.lower_export_specifiers(&export.specifiers),
        src: Some(Box::new(self.lower_str(&export.source))),
        type_only: export.export_kind == ast::ImportOrExportKind::Type,
        with: self.lower_with_clause(export.with_clause.as_deref())?,
      }),
      M::TSExportAssignment(export) => ir::ModuleDecl::TsExportAssignment(ir::TsExportAssignment {
        span: self.span(export.span),
        expr: self.lower_box_expr(&export.expression)?,
      }),
      M::TSNamespaceExportDeclaration(export) => {
        ir::ModuleDecl::TsNamespaceExport(ir::TsNamespaceExportDecl {
          span: self.span(export.span),
          id: self.ident_plain(export.id.span, export.id.name.as_str()),
        })
      },
    })
  }

  fn lower_import(&mut self, import: &ast::ImportDeclaration<'_>) -> LResult<ir::ImportDecl> {
    let mut specifiers = Vec::new();
    if let Some(list) = &import.specifiers {
      for specifier in list {
        specifiers.push(match specifier {
          ast::ImportDeclarationSpecifier::ImportSpecifier(s) => {
            let local = self.ident_binding(&s.local);
            let imported = if s.imported.span() == s.local.span {
              None
            } else {
              Some(self.lower_module_export_name(&s.imported))
            };
            ir::ImportSpecifier::Named(ir::ImportNamedSpecifier {
              span: self.span(s.span),
              local,
              imported,
              is_type_only: s.import_kind == ast::ImportOrExportKind::Type,
            })
          },
          ast::ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
            ir::ImportSpecifier::Default(ir::ImportDefaultSpecifier {
              span: self.span(s.span),
              local: self.ident_binding(&s.local),
            })
          },
          ast::ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
            ir::ImportSpecifier::Namespace(ir::ImportStarAsSpecifier {
              span: self.span(s.span),
              local: self.ident_binding(&s.local),
            })
          },
        });
      }
    }
    Ok(ir::ImportDecl {
      span: self.span(import.span),
      specifiers,
      src: Box::new(self.lower_str(&import.source)),
      type_only: import.import_kind == ast::ImportOrExportKind::Type,
      with: self.lower_with_clause(import.with_clause.as_deref())?,
      phase: match import.phase {
        None => ir::ImportPhase::Evaluation,
        Some(ast::ImportPhase::Source) => ir::ImportPhase::Source,
        Some(ast::ImportPhase::Defer) => ir::ImportPhase::Defer,
      },
    })
  }

  fn lower_with_clause(
    &mut self,
    clause: Option<&ast::WithClause<'_>>,
  ) -> LResult<Option<Box<ir::ObjectLit>>> {
    let Some(clause) = clause else {
      return Ok(None);
    };
    let open = self
      .find_token(clause.span.start, clause.span.end, "{")
      .ok_or_else(|| self.unsupported("import attributes", clause.span))?;
    let mut props = Vec::with_capacity(clause.with_entries.len());
    for entry in &clause.with_entries {
      let key = match &entry.key {
        ast::ImportAttributeKey::Identifier(id) => ir::PropName::Ident(self.ident_name(id)),
        ast::ImportAttributeKey::StringLiteral(lit) => ir::PropName::Str(self.lower_str(lit)),
      };
      props.push(ir::PropOrSpread::Prop(Box::new(ir::Prop::KeyValue(
        ir::KeyValueProp {
          key,
          value: Box::new(ir::Expr::Lit(ir::Lit::Str(self.lower_str(&entry.value)))),
        },
      ))));
    }
    Ok(Some(Box::new(ir::ObjectLit {
      span: self.span_of(open.start, clause.span.end),
      props,
    })))
  }

  pub(crate) fn lower_module_export_name(
    &self,
    name: &ast::ModuleExportName<'_>,
  ) -> ir::ModuleExportName {
    match name {
      ast::ModuleExportName::IdentifierName(id) => {
        ir::ModuleExportName::Ident(self.ident_plain(id.span, id.name.as_str()))
      },
      ast::ModuleExportName::IdentifierReference(id) => {
        ir::ModuleExportName::Ident(self.ident_ref(id))
      },
      ast::ModuleExportName::StringLiteral(lit) => ir::ModuleExportName::Str(self.lower_str(lit)),
    }
  }

  fn lower_export_specifiers(
    &self,
    specifiers: &[ast::ExportSpecifier<'_>],
  ) -> Vec<ir::ExportSpecifier> {
    specifiers
      .iter()
      .map(|s| {
        let orig = self.lower_module_export_name(&s.local);
        let exported = if s.exported.span() == s.local.span() {
          None
        } else {
          Some(self.lower_module_export_name(&s.exported))
        };
        ir::ExportSpecifier::Named(ir::ExportNamedSpecifier {
          span: self.span(s.span),
          orig,
          exported,
          is_type_only: s.export_kind == ast::ImportOrExportKind::Type,
        })
      })
      .collect()
  }

  fn lower_export_default(
    &mut self,
    export: &ast::ExportDefaultDeclaration<'_>,
  ) -> LResult<ir::ModuleDecl> {
    let span = self.span(export.span);
    let decl = match &export.declaration {
      ast::ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
        ir::DefaultDecl::Fn(ir::FnExpr {
          ident: func.id.as_ref().map(|id| self.ident_binding(id)),
          function: Box::new(self.lower_function(func)?),
        })
      },
      ast::ExportDefaultDeclarationKind::ClassDeclaration(class) => {
        ir::DefaultDecl::Class(ir::ClassExpr {
          ident: class.id.as_ref().map(|id| self.ident_binding(id)),
          class: Box::new(self.lower_class(class)?),
        })
      },
      ast::ExportDefaultDeclarationKind::TSInterfaceDeclaration(decl) => {
        ir::DefaultDecl::TsInterfaceDecl(Box::new(self.lower_ts_interface(decl)?))
      },
      other => {
        return Ok(ir::ModuleDecl::ExportDefaultExpr(ir::ExportDefaultExpr {
          span,
          expr: self.lower_box_expr(other.to_expression())?,
        }));
      },
    };
    Ok(ir::ModuleDecl::ExportDefaultDecl(ir::ExportDefaultDecl {
      span,
      decl,
    }))
  }
}
