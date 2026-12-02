//! Lowering: program, module declarations, imports and exports.

use oxc_ast::ast;
use oxc_span::GetSpan;
use swc_core::ecma::ast as ir;

use super::stmt::Item;
use super::{LResult, Lowerer};

impl Lowerer<'_> {
  pub(crate) fn lower_module(&mut self, program: &ast::Program<'_>) -> LResult<ir::Module> {
    let mut body = Vec::with_capacity(program.directives.len() + program.body.len());
    for directive in &program.directives {
      body.push(ir::ModuleItem::Stmt(self.lower_directive(directive)));
    }
    for stmt in &program.body {
      if self.is_flow_prologue_guard(stmt) {
        continue;
      }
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
    let span = match self.flow {
      // Rewritten Flow input: SWC's first and last tokens may be blanked
      // type syntax, so span the module over the original text.
      Some(flow) => {
        let comments: Vec<(u32, u32)> = program
          .comments
          .iter()
          .map(|c| {
            (
              self.original_offset(c.span.start),
              self.original_offset(c.span.end),
            )
          })
          .collect();
        let after = program
          .hashbang
          .as_ref()
          .map_or(0, |hashbang| self.original_offset(hashbang.span.end));
        match significant_bounds(flow.original, &comments, after) {
          Some((first, last)) => {
            let start = match &program.hashbang {
              Some(hashbang) => self.original_offset(hashbang.span.start).min(first),
              None => first,
            };
            self.original_span(&(start..last))
          },
          None => self.span_of(start, end),
        }
      },
      None => self.span_of(start, end),
    };
    Ok(ir::Module {
      span,
      body,
      shebang: program
        .hashbang
        .as_ref()
        .map(|hashbang| self.atom(hashbang.value.as_str())),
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
            // SWC starts the specifier at `*`, or at `type` in `export type *`.
            let star = self
              .find_token(
                export.span.start,
                exported.span().start,
                if type_only { "type" } else { "*" },
              )
              .ok_or_else(|| self.unsupported("expected `*`", export.span))?;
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
            let mut imported = if s.imported.span() == s.local.span {
              None
            } else {
              Some(self.lower_module_export_name(&s.imported))
            };
            let mut span = self.span(s.span);
            let mut is_type_only = s.import_kind == ast::ImportOrExportKind::Type;
            if let Some(flow) = self.flow_type_only_specifier(s.span.start) {
              // `type x` / `typeof x` in Flow: the keyword was blanked. SWC
              // starts the specifier at the keyword and, for `typeof`, also
              // names the import.
              is_type_only = true;
              span.lo = swc_core::common::BytePos(self.base + flow.keyword);
              if flow.typeof_ && imported.is_none() {
                imported = Some(ir::ModuleExportName::Ident(ir::Ident {
                  ctxt: Default::default(),
                  ..local.clone()
                }));
              }
            }
            ir::ImportSpecifier::Named(ir::ImportNamedSpecifier {
              span,
              local,
              imported,
              is_type_only,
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
      type_only: import.import_kind == ast::ImportOrExportKind::Type
        || self.flow.is_some_and(|flow| {
          flow
            .facts
            .type_only_imports
            .binary_search(&self.original_offset(import.span.start))
            .is_ok()
        }),
      with: self.lower_with_clause(import.with_clause.as_deref())?,
      phase: match import.phase {
        None => ir::ImportPhase::Evaluation,
        Some(ast::ImportPhase::Source) => ir::ImportPhase::Source,
        Some(ast::ImportPhase::Defer) => ir::ImportPhase::Defer,
      },
    })
  }

  /// The Flow `type`/`typeof` keyword of the import specifier starting at
  /// `start` (an oxc offset), if it had one.
  fn flow_type_only_specifier(&self, start: u32) -> Option<crate::flow::TypeOnlySpecifier> {
    let flow = self.flow?;
    let start = self.original_offset(start);
    let specifiers = &flow.facts.type_only_specifiers;
    let index = specifiers.binary_search_by_key(&start, |s| s.start).ok()?;
    Some(specifiers[index])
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

/// The first and last byte offsets (end exclusive) of `text` after `after`
/// that are neither whitespace nor inside one of `comments` (sorted ranges).
fn significant_bounds(text: &str, comments: &[(u32, u32)], after: u32) -> Option<(u32, u32)> {
  let in_comment = |offset: u32| {
    let index = comments.partition_point(|&(start, _)| start <= offset);
    index.checked_sub(1).is_some_and(|i| offset < comments[i].1)
  };
  let significant = |(offset, c): &(usize, char)| {
    !c.is_whitespace() && *c != '\u{feff}' && !in_comment(*offset as u32)
  };
  let rest = &text[after as usize..];
  let first = rest.char_indices().find(significant)?;
  let last = rest.char_indices().rev().find(significant)?;
  Some((
    after + first.0 as u32,
    after + (last.0 + last.1.len_utf8()) as u32,
  ))
}
