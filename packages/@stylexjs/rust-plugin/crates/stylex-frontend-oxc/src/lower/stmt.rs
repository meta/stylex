//! Lowering: statements and declarations.

use oxc_ast::ast::{self, Statement as S};
use oxc_span::GetSpan;
use swc_core::ecma::ast as ir;
use swc_core::ecma::atoms::Atom;

use super::{LResult, Lowerer};

/// A statement as the IR has it: most are `Stmt`, a few TypeScript forms
/// are module declarations.
pub(crate) enum Item {
  Stmt(ir::Stmt),
  ModuleDecl(ir::ModuleDecl),
}

impl<'s> Lowerer<'s> {
  /// A directive prologue entry as the expression statement SWC keeps.
  pub(crate) fn lower_directive(&self, directive: &ast::Directive<'_>) -> ir::Stmt {
    ir::Stmt::Expr(ir::ExprStmt {
      span: self.span(directive.span),
      expr: Box::new(ir::Expr::Lit(ir::Lit::Str(
        self.lower_str(&directive.expression),
      ))),
    })
  }

  /// Lowers a statement that must be a `Stmt`.
  pub(crate) fn lower_stmt(&mut self, stmt: &S<'_>) -> LResult<ir::Stmt> {
    match self.lower_item(stmt)? {
      Item::Stmt(stmt) => Ok(stmt),
      Item::ModuleDecl(_) => Err(self.unsupported("module declaration in a block", stmt.span())),
    }
  }

  pub(crate) fn lower_box_stmt(&mut self, stmt: &S<'_>) -> LResult<Box<ir::Stmt>> {
    Ok(Box::new(self.lower_stmt(stmt)?))
  }

  pub(crate) fn lower_block(&mut self, block: &ast::BlockStatement<'_>) -> LResult<ir::BlockStmt> {
    let mut stmts = Vec::with_capacity(block.body.len());
    for stmt in &block.body {
      stmts.push(self.lower_stmt(stmt)?);
    }
    let lowered = ir::BlockStmt {
      span: self.span(block.span),
      ctxt: self.block_ctxt(block),
      stmts,
    };
    Ok(self.flow_match_statement(block.span, lowered))
  }

  fn label(&self, label: &ast::LabelIdentifier<'_>) -> ir::Ident {
    self.ident_plain(label.span, label.name.as_str())
  }

  /// Lowers any statement, including module declarations.
  pub(crate) fn lower_item(&mut self, stmt: &S<'_>) -> LResult<Item> {
    let stmt = match stmt {
      S::BlockStatement(block) => ir::Stmt::Block(self.lower_block(block)?),
      S::BreakStatement(stmt) => ir::Stmt::Break(ir::BreakStmt {
        span: self.span(stmt.span),
        label: stmt.label.as_ref().map(|l| self.label(l)),
      }),
      S::ContinueStatement(stmt) => ir::Stmt::Continue(ir::ContinueStmt {
        span: self.span(stmt.span),
        label: stmt.label.as_ref().map(|l| self.label(l)),
      }),
      S::DebuggerStatement(stmt) => ir::Stmt::Debugger(ir::DebuggerStmt {
        span: self.span(stmt.span),
      }),
      S::DoWhileStatement(stmt) => ir::Stmt::DoWhile(ir::DoWhileStmt {
        span: self.span(stmt.span),
        body: self.lower_box_stmt(&stmt.body)?,
        test: self.lower_box_expr(&stmt.test)?,
      }),
      S::EmptyStatement(stmt) => ir::Stmt::Empty(ir::EmptyStmt {
        span: self.span(stmt.span),
      }),
      S::ExpressionStatement(stmt) => ir::Stmt::Expr(ir::ExprStmt {
        span: self.span(stmt.span),
        expr: self.lower_box_expr(&stmt.expression)?,
      }),
      S::ForInStatement(stmt) => ir::Stmt::ForIn(ir::ForInStmt {
        span: self.span(stmt.span),
        left: self.lower_for_head(&stmt.left)?,
        right: self.lower_box_expr(&stmt.right)?,
        body: self.lower_box_stmt(&stmt.body)?,
      }),
      S::ForOfStatement(stmt) => ir::Stmt::ForOf(ir::ForOfStmt {
        span: self.span(stmt.span),
        is_await: stmt.r#await,
        left: self.lower_for_head(&stmt.left)?,
        right: self.lower_box_expr(&stmt.right)?,
        body: self.lower_box_stmt(&stmt.body)?,
      }),
      S::ForStatement(stmt) => ir::Stmt::For(ir::ForStmt {
        span: self.span(stmt.span),
        init: match &stmt.init {
          None => None,
          Some(ast::ForStatementInit::VariableDeclaration(decl)) => {
            match self.lower_var_decl(decl)? {
              ir::Decl::Var(var) => Some(ir::VarDeclOrExpr::VarDecl(var)),
              _ => return Err(self.unsupported("`using` in a for statement", decl.span)),
            }
          },
          Some(init) => Some(ir::VarDeclOrExpr::Expr(
            self.lower_box_expr(init.to_expression())?,
          )),
        },
        test: match &stmt.test {
          Some(test) => Some(self.lower_box_expr(test)?),
          None => None,
        },
        update: match &stmt.update {
          Some(update) => Some(self.lower_box_expr(update)?),
          None => None,
        },
        body: self.lower_box_stmt(&stmt.body)?,
      }),
      S::IfStatement(stmt) => ir::Stmt::If(ir::IfStmt {
        span: self.span(stmt.span),
        test: self.lower_box_expr(&stmt.test)?,
        cons: self.lower_box_stmt(&stmt.consequent)?,
        alt: match &stmt.alternate {
          Some(alt) => Some(self.lower_box_stmt(alt)?),
          None => None,
        },
      }),
      S::LabeledStatement(stmt) => ir::Stmt::Labeled(ir::LabeledStmt {
        span: self.span(stmt.span),
        label: self.label(&stmt.label),
        body: self.lower_box_stmt(&stmt.body)?,
      }),
      S::ReturnStatement(stmt) => ir::Stmt::Return(ir::ReturnStmt {
        span: self.span(stmt.span),
        arg: match &stmt.argument {
          Some(arg) => Some(self.lower_box_expr(arg)?),
          None => None,
        },
      }),
      S::SwitchStatement(stmt) => {
        let discriminant = self.lower_box_expr(&stmt.discriminant)?;
        let mut cases = Vec::with_capacity(stmt.cases.len());
        for case in &stmt.cases {
          let mut cons = Vec::with_capacity(case.consequent.len());
          for stmt in &case.consequent {
            cons.push(self.lower_stmt(stmt)?);
          }
          cases.push(ir::SwitchCase {
            span: self.span(case.span),
            test: match &case.test {
              Some(test) => Some(self.lower_box_expr(test)?),
              None => None,
            },
            cons,
          });
        }
        ir::Stmt::Switch(ir::SwitchStmt {
          span: self.span(stmt.span),
          body_ctxt: self.switch_body_ctxt(stmt),
          discriminant,
          cases,
        })
      },
      S::ThrowStatement(stmt) => ir::Stmt::Throw(ir::ThrowStmt {
        span: self.span(stmt.span),
        arg: self.lower_box_expr(&stmt.argument)?,
      }),
      S::TryStatement(stmt) => ir::Stmt::Try(Box::new(ir::TryStmt {
        span: self.span(stmt.span),
        block: self.lower_block(&stmt.block)?,
        handler: match &stmt.handler {
          Some(handler) => Some(ir::CatchClause {
            span: self.span(handler.span),
            param: match &handler.param {
              Some(param) => Some(self.lower_binding_pattern(
                &param.pattern,
                param.type_annotation.as_deref(),
                false,
              )?),
              None => None,
            },
            body: self.lower_block(&handler.body)?,
          }),
          None => None,
        },
        finalizer: match &stmt.finalizer {
          Some(block) => Some(self.lower_block(block)?),
          None => None,
        },
      })),
      S::WhileStatement(stmt) => ir::Stmt::While(ir::WhileStmt {
        span: self.span(stmt.span),
        test: self.lower_box_expr(&stmt.test)?,
        body: self.lower_box_stmt(&stmt.body)?,
      }),
      S::WithStatement(stmt) => ir::Stmt::With(ir::WithStmt {
        span: self.span(stmt.span),
        obj: self.lower_box_expr(&stmt.object)?,
        body: self.lower_box_stmt(&stmt.body)?,
      }),
      S::TSImportEqualsDeclaration(decl) => {
        return Ok(Item::ModuleDecl(ir::ModuleDecl::TsImportEquals(Box::new(
          self.lower_ts_import_equals(decl, false, decl.span)?,
        ))));
      },
      S::VariableDeclaration(_)
      | S::FunctionDeclaration(_)
      | S::ClassDeclaration(_)
      | S::TSTypeAliasDeclaration(_)
      | S::TSInterfaceDeclaration(_)
      | S::TSEnumDeclaration(_)
      | S::TSExternalModuleDeclaration(_)
      | S::TSNamespaceDeclaration(_)
      | S::TSGlobalDeclaration(_) => ir::Stmt::Decl(self.lower_decl(stmt.to_declaration())?),
      S::ImportDeclaration(_)
      | S::ExportAllDeclaration(_)
      | S::ExportDefaultDeclaration(_)
      | S::ExportDeclaration(_)
      | S::ExportNamedDeclaration(_)
      | S::ExportFromDeclaration(_)
      | S::TSExportAssignment(_)
      | S::TSNamespaceExportDeclaration(_) => {
        return Ok(Item::ModuleDecl(
          self.lower_module_decl(stmt.to_module_declaration())?,
        ));
      },
    };
    Ok(Item::Stmt(stmt))
  }

  fn lower_for_head(&mut self, left: &ast::ForStatementLeft<'_>) -> LResult<ir::ForHead> {
    Ok(match left {
      ast::ForStatementLeft::VariableDeclaration(decl) => match self.lower_var_decl(decl)? {
        ir::Decl::Var(var) => ir::ForHead::VarDecl(var),
        ir::Decl::Using(mut using) => {
          // SWC starts the declarator of `for (using x of y)` at `using`.
          if let Some(first) = using.decls.first_mut() {
            first.span = first.span.with_lo(using.span.lo);
          }
          ir::ForHead::UsingDecl(using)
        },
        _ => return Err(self.unsupported("for head", decl.span)),
      },
      _ => ir::ForHead::Pat(Box::new(
        self.lower_target_pat(left.to_assignment_target())?,
      )),
    })
  }

  pub(crate) fn lower_var_decl(
    &mut self,
    decl: &ast::VariableDeclaration<'_>,
  ) -> LResult<ir::Decl> {
    if let Some(flow_enum) = self.flow_enum(decl) {
      return self.lower_flow_enum(decl, flow_enum);
    }
    let mut decls = Vec::with_capacity(decl.declarations.len());
    for declarator in &decl.declarations {
      let mut span = self.span(declarator.span);
      if declarator.init.is_none() {
        if let Some(flow) = self.flow {
          // `let x: T;`: SWC spans the declarator over the annotation.
          let start = self.original_offset(declarator.span.start);
          let end = self.original_offset(declarator.span.end);
          span.hi = swc_core::common::BytePos(self.base + flow.facts.declarator_end(start, end));
        }
      }
      decls.push(ir::VarDeclarator {
        span,
        name: self.lower_binding_pattern(
          &declarator.id,
          declarator.type_annotation.as_deref(),
          false,
        )?,
        init: match &declarator.init {
          Some(init) => Some(self.lower_box_expr(init)?),
          None => None,
        },
        definite: declarator.definite,
      });
    }
    let span = self.span(decl.span);
    let kind = match decl.kind {
      ast::VariableDeclarationKind::Var => ir::VarDeclKind::Var,
      ast::VariableDeclarationKind::Let => ir::VarDeclKind::Let,
      ast::VariableDeclarationKind::Const => ir::VarDeclKind::Const,
      ast::VariableDeclarationKind::Using | ast::VariableDeclarationKind::AwaitUsing => {
        return Ok(ir::Decl::Using(Box::new(ir::UsingDecl {
          span,
          is_await: decl.kind == ast::VariableDeclarationKind::AwaitUsing,
          decls,
        })));
      },
    };
    Ok(ir::Decl::Var(Box::new(ir::VarDecl {
      span,
      ctxt: self.ctxt(),
      kind,
      declare: decl.declare,
      decls,
    })))
  }

  /// The Flow enum a `let` declaration was rewritten from, if any.
  fn flow_enum(&self, decl: &ast::VariableDeclaration<'_>) -> Option<&'s crate::flow::EnumFact> {
    let flow = self.flow?;
    if decl.kind != ast::VariableDeclarationKind::Let {
      return None;
    }
    let start = self.original_offset(decl.span.start);
    let enums = &flow.facts.enums;
    let index = enums.binary_search_by_key(&start, |e| e.span.start).ok()?;
    Some(&enums[index])
  }

  /// A Flow enum, rewritten as `let E = [inits]`, lowered as the SWC Flow
  /// parser lowers it: a `TsEnumDecl` whose members have empty contexts.
  fn lower_flow_enum(
    &mut self,
    decl: &ast::VariableDeclaration<'_>,
    fact: &crate::flow::EnumFact,
  ) -> LResult<ir::Decl> {
    let span = decl.span;
    let unexpected = |lowerer: &Self| lowerer.unsupported("rewritten Flow enum", span);
    let [declarator] = decl.declarations.as_slice() else {
      return Err(unexpected(self));
    };
    let ast::BindingPattern::BindingIdentifier(id) = &declarator.id else {
      return Err(unexpected(self));
    };
    let mut inits: Vec<&ast::Expression<'_>> = Vec::new();
    match &declarator.init {
      Some(ast::Expression::ArrayExpression(array)) => {
        for element in &array.elements {
          if let Some(expr) = element.as_expression() {
            inits.push(expr);
          }
        }
      },
      Some(ast::Expression::NumericLiteral(_)) => {},
      _ => return Err(unexpected(self)),
    }
    let original = self.flow.map_or("", |flow| flow.original);
    let mut members = Vec::with_capacity(fact.members.len());
    for member in &fact.members {
      let init = match &member.init {
        Some(range) => {
          let Some(expr) = inits
            .iter()
            .find(|expr| self.original_offset(expr.span().start) == range.start)
          else {
            return Err(unexpected(self));
          };
          Some(self.lower_box_expr(expr)?)
        },
        None => None,
      };
      members.push(ir::TsEnumMember {
        span: self.original_span(&member.span),
        id: ir::TsEnumMemberId::Ident(ir::Ident {
          span: self.original_span(&member.id),
          ctxt: Default::default(),
          sym: self.atom(&original[member.id.start as usize..member.id.end as usize]),
          optional: false,
        }),
        init,
      });
    }
    Ok(ir::Decl::TsEnum(Box::new(ir::TsEnumDecl {
      span: self.original_span(&fact.span),
      declare: false,
      is_const: false,
      id: self.ident_binding(id),
      members,
    })))
  }

  pub(crate) fn lower_decl(&mut self, decl: &ast::Declaration<'_>) -> LResult<ir::Decl> {
    use ast::Declaration as D;
    Ok(match decl {
      D::VariableDeclaration(decl) => self.lower_var_decl(decl)?,
      D::FunctionDeclaration(func) => {
        let Some(id) = &func.id else {
          return Err(self.unsupported("function declaration without a name", func.span));
        };
        ir::Decl::Fn(ir::FnDecl {
          ident: self.ident_binding(id),
          declare: func.declare,
          function: Box::new(self.lower_function(func)?),
        })
      },
      D::ClassDeclaration(class) => {
        let Some(id) = &class.id else {
          return Err(self.unsupported("class declaration without a name", class.span));
        };
        ir::Decl::Class(ir::ClassDecl {
          ident: self.ident_binding(id),
          declare: class.declare,
          class: Box::new(self.lower_class(class)?),
        })
      },
      D::TSTypeAliasDeclaration(decl) => {
        ir::Decl::TsTypeAlias(Box::new(self.lower_ts_type_alias(decl)?))
      },
      D::TSInterfaceDeclaration(decl) => {
        ir::Decl::TsInterface(Box::new(self.lower_ts_interface(decl)?))
      },
      D::TSEnumDeclaration(decl) => ir::Decl::TsEnum(Box::new(self.lower_ts_enum(decl)?)),
      D::TSExternalModuleDeclaration(decl) => {
        ir::Decl::TsModule(Box::new(self.lower_ts_external_module(decl)?))
      },
      D::TSNamespaceDeclaration(decl) => {
        ir::Decl::TsModule(Box::new(self.lower_ts_namespace(decl)?))
      },
      D::TSGlobalDeclaration(decl) => ir::Decl::TsModule(Box::new(self.lower_ts_global(decl)?)),
      D::TSImportEqualsDeclaration(decl) => {
        return Err(self.unsupported("import equals declaration here", decl.span));
      },
    })
  }

  #[allow(dead_code)]
  pub(crate) fn str_atom(&self, s: &str) -> Atom {
    Atom::from(s)
  }
}
