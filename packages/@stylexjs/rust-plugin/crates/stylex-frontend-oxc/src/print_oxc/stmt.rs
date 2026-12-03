//! Statements, declarations and module declarations.

use anyhow::bail;
use oxc_allocator::GetAddress;
use oxc_ast::ast::*;

use super::list::ListFormat;
use super::{P, R};

/// A statement of a block or function body: a directive (the IR's string
/// expression statement) or a statement.
pub(crate) enum Item<'b, 'a> {
  Directive(&'b Directive<'a>),
  Stmt(&'b Statement<'a>),
}

pub(crate) fn items<'b, 'a>(
  directives: &'b [Directive<'a>],
  statements: &'b [Statement<'a>],
) -> Vec<Item<'b, 'a>> {
  directives
    .iter()
    .map(Item::Directive)
    .chain(statements.iter().map(Item::Stmt))
    .collect()
}

impl P<'_> {
  fn item(&mut self, item: &Item<'_, '_>) -> R {
    match item {
      Item::Directive(d) if self.reused(super::ReuseKind::Stmt, super::address_of(*d)) => {
        self.w.line();
        Ok(())
      },
      Item::Directive(d) => {
        self.str_lit(&d.expression);
        self.p(";");
        self.w.line();
        Ok(())
      },
      Item::Stmt(s) => self.stmt(s),
    }
  }

  pub(crate) fn stmt(&mut self, stmt: &Statement<'_>) -> R {
    use Statement as S;
    if self.reused(
      super::ReuseKind::Stmt,
      oxc_allocator::GetAddress::address(stmt),
    ) {
      self.w.line();
      return Ok(());
    }
    match stmt {
      S::BlockStatement(b) => return self.braced_in(Some(b.span), &items(&[], &b.body)),
      S::ExpressionStatement(e) => {
        // A statement cannot start with `{`, `function` or `class`: such an
        // expression is grouped (SWC 33 printed it bare).
        let copied = self
          .reuse
          .is_some_and(|reuse| reuse.contains(super::ReuseKind::Expr, e.expression.address()));
        if !copied && starts_like_a_declaration(&e.expression) {
          self.p("(");
          self.expr(&e.expression)?;
          self.p(")");
        } else {
          self.expr(&e.expression)?;
        }
        self.p(";");
      },
      S::EmptyStatement(_) => self.p(";"),
      S::DebuggerStatement(_) => self.p("debugger;"),
      S::WithStatement(n) => {
        self.p("with");
        self.sp();
        self.p("(");
        self.expr(&n.object)?;
        self.p(")");
        self.stmt(&n.body)?;
      },
      S::ReturnStatement(n) => {
        self.p("return");
        if let Some(arg) = &n.argument {
          self.sp();
          self.expr(arg)?;
        }
        self.p(";");
      },
      S::LabeledStatement(n) => {
        self.name(n.label.name.as_str());
        self.p(":");
        self.sp();
        self.stmt(&n.body)?;
      },
      S::BreakStatement(n) => {
        self.p("break");
        if let Some(label) = &n.label {
          self.sp();
          self.name(label.name.as_str());
        }
        self.p(";");
      },
      S::ContinueStatement(n) => {
        self.p("continue");
        if let Some(label) = &n.label {
          self.sp();
          self.name(label.name.as_str());
        }
        self.p(";");
      },
      S::IfStatement(n) => {
        self.p("if");
        self.sp();
        self.p("(");
        self.expr(&n.test)?;
        self.p(")");
        self.sp();
        self.stmt(&n.consequent)?;
        if let Some(alt) = &n.alternate {
          if matches!(&n.consequent, S::BlockStatement(_)) {
            self.sp();
          }
          self.p("else");
          self.sp();
          self.stmt(alt)?;
        }
      },
      S::SwitchStatement(n) => {
        self.p("switch");
        self.p("(");
        self.expr(&n.discriminant)?;
        self.p(")");
        self.p("{");
        // Each case's authored text runs to the next case, or to the `}`.
        let ends: Vec<Option<u32>> = n
          .cases
          .iter()
          .enumerate()
          .map(|(index, case)| {
            if super::is_dummy(case.span) || super::is_dummy(n.span) {
              return None;
            }
            match n.cases.get(index + 1) {
              Some(next) if !super::is_dummy(next.span) => Some(next.span.start),
              Some(_) => None,
              None => Some(n.span.end - 1),
            }
          })
          .collect();
        let mut index = 0;
        self.list(&n.cases, ListFormat::CaseBlockClauses, |p, case| {
          let end = ends[index];
          index += 1;
          p.switch_case(case, end)
        })?;
        self.p("}");
      },
      S::ThrowStatement(n) => {
        self.p("throw");
        self.sp();
        self.expr(&n.argument)?;
        self.p(";");
      },
      S::TryStatement(n) => {
        self.p("try");
        self.sp();
        self.braced_in(Some(n.block.span), &items(&[], &n.block.body))?;
        if let Some(catch) = &n.handler {
          self.sp();
          self.p("catch");
          self.sp();
          if let Some(param) = &catch.param {
            self.p("(");
            self.binding_pattern(&param.pattern, param.type_annotation.as_deref(), false)?;
            self.p(")");
          }
          self.sp();
          self.braced_in(Some(catch.body.span), &items(&[], &catch.body.body))?;
        }
        if let Some(finalizer) = &n.finalizer {
          self.sp();
          self.p("finally");
          self.braced_in(Some(finalizer.span), &items(&[], &finalizer.body))?;
        }
      },
      S::WhileStatement(n) => {
        self.p("while");
        self.p("(");
        self.expr(&n.test)?;
        self.p(")");
        self.stmt(&n.body)?;
      },
      S::DoWhileStatement(n) => {
        self.p("do");
        self.sp();
        self.stmt(&n.body)?;
        self.p("while");
        self.sp();
        self.p("(");
        self.expr(&n.test)?;
        self.p(")");
      },
      S::ForStatement(n) => {
        self.p("for");
        self.p("(");
        match &n.init {
          Some(ForStatementInit::VariableDeclaration(v)) => {
            if v.kind.is_using() {
              bail!("`using` in a for statement");
            }
            self.var_decl(v)?;
          },
          Some(init) => self.expr(init.to_expression())?,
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
      S::ForInStatement(n) => {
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
      S::ForOfStatement(n) => {
        self.p("for");
        if n.r#await {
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
      S::VariableDeclaration(v) => {
        self.var_decl(v)?;
        self.p(";");
      },
      S::FunctionDeclaration(_)
      | S::ClassDeclaration(_)
      | S::TSTypeAliasDeclaration(_)
      | S::TSInterfaceDeclaration(_)
      | S::TSEnumDeclaration(_)
      | S::TSExternalModuleDeclaration(_)
      | S::TSNamespaceDeclaration(_)
      | S::TSGlobalDeclaration(_) => self.decl(stmt.to_declaration())?,
      S::TSImportEqualsDeclaration(d) => self.ts_import_equals(d, false)?,
      S::ImportDeclaration(_)
      | S::ExportAllDeclaration(_)
      | S::ExportDefaultDeclaration(_)
      | S::ExportDeclaration(_)
      | S::ExportNamedDeclaration(_)
      | S::ExportFromDeclaration(_)
      | S::TSExportAssignment(_)
      | S::TSNamespaceExportDeclaration(_) => self.module_decl(stmt.to_module_declaration())?,
    }
    self.w.line();
    Ok(())
  }

  fn for_head(&mut self, head: &ForStatementLeft<'_>) -> R {
    match head {
      ForStatementLeft::VariableDeclaration(v) => self.var_decl(v),
      _ => self.assign_target(head.to_assignment_target()),
    }
  }

  fn switch_case(&mut self, case: &SwitchCase<'_>, end: Option<u32>) -> R {
    if let Some(test) = &case.test {
      self.p("case");
      self.sp();
      self.expr(test)?;
    } else {
      self.p("default");
    }
    self.p(":");
    // The authored statements start after the case's `:`.
    let colon = (!super::is_dummy(case.span))
      .then(|| {
        let from = case
          .test
          .as_ref()
          .map_or(case.span.start + "default".len() as u32, |test| {
            oxc_span::GetSpan::span(test).end
          });
        let src = self.src?;
        src
          .get(from as usize..case.span.end as usize)?
          .find(':')
          .map(|at| from + at as u32 + 1)
      })
      .flatten();
    let stmts = items(&[], &case.consequent);
    self.gapped_list(
      colon,
      end,
      &stmts,
      ListFormat::CaseOrDefaultClauseStatements,
    )
  }

  /// `emit_braced_stmts`.
  pub(crate) fn braced(&mut self, stmts: &[Item<'_, '_>]) -> R {
    self.braced_in(None, stmts)
  }

  /// [`P::braced`] for the authored block at `span`: authored text between its
  /// statements that the AST does not carry (a Flow declaration the front end
  /// blanked) is copied in place when the block is printed with reuse.
  pub(crate) fn braced_in(&mut self, span: Option<oxc_span::Span>, stmts: &[Item<'_, '_>]) -> R {
    self.p("{");
    let mut format = ListFormat::MultiLineBlockStatements;
    if stmts.is_empty() {
      format -= ListFormat::MultiLine | ListFormat::Indented;
    }
    let span = span.filter(|span| !super::is_dummy(*span));
    self.gapped_list(
      span.map(|span| span.start + 1),
      span.map(|span| span.end - 1),
      stmts,
      format,
    )?;
    self.p("}");
    Ok(())
  }

  /// Prints a statement list whose authored text runs from `start` to `end`.
  /// When the list is printed with reuse and gaps, authored text between its
  /// statements that the AST lacks (blanked Flow declarations) is copied back
  /// in place, and the front end's synthetic `;` guards, which stand inside
  /// that text, are not printed.
  fn gapped_list(
    &mut self,
    start: Option<u32>,
    end: Option<u32>,
    stmts: &[Item<'_, '_>],
    format: ListFormat,
  ) -> R {
    let gaps = self.reuse.is_some() && self.src.is_some() && self.gaps.is_some();
    // Where the authored text before the next statement starts, while the
    // statements keep their authored order.
    let mut previous = start.filter(|_| gaps);
    let last = stmts.len().saturating_sub(1);
    let mut index = 0;
    self.list(stmts, format, |p, s| {
      let item = match s {
        Item::Directive(d) => d.span,
        Item::Stmt(s) => oxc_span::GetSpan::span(*s),
      };
      let synthetic = gaps
        && matches!(s, Item::Stmt(Statement::EmptyStatement(_)))
        && !super::is_dummy(item)
        && p
          .src
          .and_then(|src| src.as_bytes().get(item.start as usize))
          .is_some_and(|byte| *byte != b';');
      if !synthetic {
        if super::is_dummy(item) {
          previous = None;
        } else {
          if let Some(from) = previous.filter(|from| *from <= item.start) {
            p.authored_gap(from, item.start);
          }
          previous = Some(item.end);
        }
        p.item(s)?;
      }
      if index == last
        && let (Some(from), Some(end)) = (previous, end)
        && from < end
      {
        p.authored_gap(from, end);
      }
      index += 1;
      Ok(())
    })
  }

  /// Copies the significant authored text in `from..to` (outside white space
  /// and comments), as its own line, and records it as written: only when all
  /// of it lies in [`PrintOptions::gaps`](super::PrintOptions), never a
  /// statement the transform removed.
  fn authored_gap(&mut self, from: u32, to: u32) {
    let (Some(src), Some(reuse), Some(allowed)) = (self.src, self.reuse, self.gaps) else {
      return;
    };
    let inside = |at: usize| {
      let at = at as u32;
      allowed.iter().any(|range| range.start <= at && at < range.end)
    };
    if src.get(from as usize..to as usize).is_none() {
      return;
    }
    let comments = self.comments.unwrap_or(&[]);
    let mut first = None;
    let mut last = None;
    let mut at = from as usize;
    let end = to as usize;
    while at < end {
      if let Some(comment) = comments.iter().find(|c| c.start == at) {
        at = comment.end.max(at + 1);
        continue;
      }
      let c = src[at..].chars().next().unwrap_or(' ');
      if !(c.is_whitespace() || c == '\u{feff}') {
        if !inside(at) {
          return;
        }
        first.get_or_insert(at);
        last = Some(at + c.len_utf8());
      }
      at += c.len_utf8();
    }
    if let (Some(first), Some(last)) = (first, last) {
      self.w.write(&src[first..last]);
      reuse.record(first..last);
      self.w.line();
    }
  }

  pub(crate) fn function_body(&mut self, body: &FunctionBody<'_>) -> R {
    self.braced_in(Some(body.span), &items(&body.directives, &body.statements))
  }

  /// `var_decl` / `using_decl`, without the semicolon.
  pub(crate) fn var_decl(&mut self, v: &VariableDeclaration<'_>) -> R {
    match v.kind {
      VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing => {
        if v.kind == VariableDeclarationKind::AwaitUsing {
          self.p("await");
          self.sp();
        }
        self.p("using");
      },
      kind => {
        if v.declare {
          self.p("declare");
          self.sp();
        }
        self.p(match kind {
          VariableDeclarationKind::Var => "var",
          VariableDeclarationKind::Let => "let",
          _ => "const",
        });
      },
    }
    self.sp();
    self.list(
      &v.declarations,
      ListFormat::VariableDeclarationList,
      |p, d| {
        p.binding_pattern(&d.id, d.type_annotation.as_deref(), false)?;
        if let Some(init) = &d.init {
          p.sp();
          p.p("=");
          p.sp();
          p.expr(init)?;
        }
        Ok(())
      },
    )
  }

  pub(crate) fn decl(&mut self, d: &Declaration<'_>) -> R {
    use Declaration as D;
    match d {
      D::VariableDeclaration(v) => {
        self.var_decl(v)?;
        if !v.kind.is_using() {
          self.p(";");
        }
        Ok(())
      },
      D::FunctionDeclaration(f) => self.fn_decl(f),
      D::ClassDeclaration(c) => self.class_decl(c, false),
      D::TSTypeAliasDeclaration(n) => self.ts_type_alias(n),
      D::TSInterfaceDeclaration(n) => self.ts_interface(n),
      D::TSEnumDeclaration(n) => self.ts_enum(n),
      D::TSExternalModuleDeclaration(n) => self.ts_external_module(n),
      D::TSNamespaceDeclaration(n) => self.ts_namespace(n),
      D::TSGlobalDeclaration(n) => self.ts_global(n),
      D::TSImportEqualsDeclaration(_) => bail!("import equals declaration here"),
    }
  }

  /// A declaration statement: `Stmt::Decl` (a `using` declaration gets its
  /// semicolon here).
  fn module_decl(&mut self, d: &ModuleDeclaration<'_>) -> R {
    use ModuleDeclaration as M;
    match d {
      M::ImportDeclaration(n) => self.import_decl(n),
      M::ExportDeclaration(n) => match &n.declaration {
        Declaration::TSImportEqualsDeclaration(d) => self.ts_import_equals(d, true),
        Declaration::ClassDeclaration(c) => {
          for dec in &c.decorators {
            self.decorator(dec)?;
          }
          self.p("export");
          self.sp();
          self.class_decl(c, true)
        },
        Declaration::VariableDeclaration(v) if v.kind.is_using() => {
          self.p("export");
          self.sp();
          self.var_decl(v)
        },
        decl => {
          self.p("export");
          self.sp();
          self.decl(decl)
        },
      },
      M::ExportNamedDeclaration(n) => {
        self.named_export(&n.specifiers, n.export_kind.is_type(), None, None)
      },
      M::ExportFromDeclaration(n) => self.named_export(
        &n.specifiers,
        n.export_kind.is_type(),
        Some(&n.source),
        n.with_clause.as_deref(),
      ),
      M::ExportDefaultDeclaration(n) => {
        self.p("export");
        self.sp();
        self.p("default");
        self.sp();
        match &n.declaration {
          ExportDefaultDeclarationKind::FunctionDeclaration(f) => self.fn_expr(f),
          ExportDefaultDeclarationKind::ClassDeclaration(c) => self.class_expr(c),
          ExportDefaultDeclarationKind::TSInterfaceDeclaration(i) => self.ts_interface(i),
          other => {
            self.expr(other.to_expression())?;
            self.p(";");
            Ok(())
          },
        }
      },
      M::ExportAllDeclaration(n) => {
        let type_only = n.export_kind.is_type();
        self.p("export");
        if let Some(exported) = &n.exported {
          if type_only {
            self.sp();
            self.p("type");
          }
          self.sp();
          self.p("*");
          self.sp();
          self.p("as");
          self.sp();
          self.module_export_name(exported);
          self.sp();
          self.p("from");
          self.sp();
          self.str_lit(&n.source);
          self.with_clause(n.with_clause.as_deref())?;
          self.p(";");
          return Ok(());
        }
        self.sp();
        if type_only {
          self.p("type");
          self.sp();
        }
        self.p("*");
        self.sp();
        self.p("from");
        self.sp();
        self.str_lit(&n.source);
        self.with_clause(n.with_clause.as_deref())?;
        self.p(";");
        Ok(())
      },
      M::TSExportAssignment(n) => {
        self.p("export");
        self.sp();
        self.p("=");
        self.sp();
        self.expr(&n.expression)
      },
      M::TSNamespaceExportDeclaration(n) => {
        self.p("export");
        self.sp();
        self.p("as");
        self.sp();
        self.p("namespace");
        self.sp();
        self.name(n.id.name.as_str());
        self.p(";");
        Ok(())
      },
    }
  }

  /// Import attributes, printed as the IR's object literal of string values.
  fn with_clause(&mut self, with: Option<&WithClause<'_>>) -> R {
    let Some(with) = with else {
      return Ok(());
    };
    self.sp();
    self.p("with");
    self.sp();
    self.p("{");
    let new_line = !with.with_entries.is_empty();
    if new_line {
      self.w.line();
    }
    let mut format =
      ListFormat::ObjectLiteralExpressionProperties | ListFormat::CanSkipTrailingComma;
    if !new_line {
      format -= ListFormat::MultiLine | ListFormat::Indented;
    }
    self.list(&with.with_entries, format, |p, entry| {
      match &entry.key {
        ImportAttributeKey::Identifier(id) => p.name(id.name.as_str()),
        ImportAttributeKey::StringLiteral(s) => p.str_lit(s),
      }
      p.p(":");
      p.sp();
      p.str_lit(&entry.value);
      Ok(())
    })?;
    if new_line {
      self.w.line();
    }
    self.p("}");
    Ok(())
  }

  fn import_decl(&mut self, n: &ImportDeclaration<'_>) -> R {
    self.p("import");
    if n.import_kind.is_type() {
      self.sp();
      self.p("type");
    }
    match n.phase {
      Some(ImportPhase::Source) => {
        self.sp();
        self.p("source");
      },
      Some(ImportPhase::Defer) => {
        self.sp();
        self.p("defer");
      },
      None => {},
    }
    self.sp();
    let mut named = Vec::new();
    let mut emitted_default = false;
    let mut emitted_ns = false;
    for specifier in n.specifiers.iter().flatten() {
      match specifier {
        ImportDeclarationSpecifier::ImportSpecifier(s) => named.push(&**s),
        ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
          self.name(s.local.name.as_str());
          emitted_default = true;
        },
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
          if emitted_default {
            self.p(",");
            self.sp();
          }
          emitted_ns = true;
          self.p("*");
          self.sp();
          self.p("as");
          self.sp();
          self.name(ns.local.name.as_str());
        },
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
      self.list(&named, ListFormat::NamedImportsOrExportsElements, |p, s| {
        if s.import_kind.is_type() {
          // Flow's `typeof` specifier is type-only in the AST too.
          p.p(if p.flow_typeof_before(s.span) {
            "typeof"
          } else {
            "type"
          });
          p.sp();
        }
        if !import_is_shorthand(s) {
          p.module_export_name(&s.imported);
          p.sp();
          p.p("as");
          p.sp();
        }
        p.name(s.local.name.as_str());
        Ok(())
      })?;
      self.p("}");
      self.sp();
      self.p("from");
      self.sp();
    }
    self.str_lit(&n.source);
    self.with_clause(n.with_clause.as_deref())?;
    self.p(";");
    Ok(())
  }

  fn module_export_name(&mut self, name: &ModuleExportName<'_>) {
    match name {
      ModuleExportName::IdentifierName(i) => self.name(i.name.as_str()),
      ModuleExportName::IdentifierReference(i) => self.name(i.name.as_str()),
      ModuleExportName::StringLiteral(s) => self.str_lit(s),
    }
  }

  fn named_export(
    &mut self,
    specifiers: &[ExportSpecifier<'_>],
    type_only: bool,
    src: Option<&StringLiteral<'_>>,
    with: Option<&WithClause<'_>>,
  ) -> R {
    self.p("export");
    if type_only {
      self.sp();
      self.p("type");
    }
    self.sp();
    self.p("{");
    self.list(
      specifiers,
      ListFormat::NamedImportsOrExportsElements,
      |p, s| {
        if s.export_kind.is_type() {
          p.p("type");
          p.sp();
        }
        p.module_export_name(&s.local);
        if !export_is_shorthand(s) {
          p.sp();
          p.p("as");
          p.sp();
          p.module_export_name(&s.exported);
        }
        Ok(())
      },
    )?;
    self.p("}");
    if let Some(src) = src {
      self.sp();
      self.p("from");
      self.sp();
      self.str_lit(src);
      self.with_clause(with)?;
    }
    self.p(";");
    Ok(())
  }
}

fn export_name_text<'a>(name: &ModuleExportName<'a>) -> Option<&'a str> {
  match name {
    ModuleExportName::IdentifierName(i) => Some(i.name.as_str()),
    ModuleExportName::IdentifierReference(i) => Some(i.name.as_str()),
    ModuleExportName::StringLiteral(_) => None,
  }
}

/// `import { a }`: the IR has no `imported` when the parser saw one name.
/// A generated specifier (dummy spans) is shorthand when both names match.
fn import_is_shorthand(s: &ImportSpecifier<'_>) -> bool {
  use oxc_span::GetSpan;
  let imported = s.imported.span();
  if super::is_dummy(imported) && super::is_dummy(s.local.span) {
    return export_name_text(&s.imported) == Some(s.local.name.as_str());
  }
  imported == s.local.span
}

fn export_is_shorthand(s: &ExportSpecifier<'_>) -> bool {
  use oxc_span::GetSpan;
  let (local, exported) = (s.local.span(), s.exported.span());
  if super::is_dummy(local) && super::is_dummy(exported) {
    return matches!(
      (export_name_text(&s.local), export_name_text(&s.exported)),
      (Some(a), Some(b)) if a == b
    );
  }
  local == exported
}

/// Whether an expression statement written as `e` would read as a block,
/// function or class declaration: its leftmost token is `{`, `function` or
/// `class` (as in `{}.x`, `function(){}()`, `class{}.y`).
fn starts_like_a_declaration(e: &Expression<'_>) -> bool {
  match e {
    Expression::ObjectExpression(_)
    | Expression::FunctionExpression(_)
    | Expression::ClassExpression(_) => true,
    Expression::StaticMemberExpression(m) => starts_like_a_declaration(&m.object),
    Expression::ComputedMemberExpression(m) => starts_like_a_declaration(&m.object),
    Expression::PrivateFieldExpression(m) => starts_like_a_declaration(&m.object),
    Expression::CallExpression(c) => starts_like_a_declaration(&c.callee),
    Expression::TaggedTemplateExpression(t) => starts_like_a_declaration(&t.tag),
    Expression::BinaryExpression(b) => starts_like_a_declaration(&b.left),
    Expression::LogicalExpression(l) => starts_like_a_declaration(&l.left),
    Expression::ConditionalExpression(c) => starts_like_a_declaration(&c.test),
    Expression::SequenceExpression(s) => {
      s.expressions.first().is_some_and(starts_like_a_declaration)
    },
    Expression::AssignmentExpression(a) => matches!(
      a.left,
      AssignmentTarget::ObjectAssignmentTarget(_)
    ) || a
      .left
      .as_member_expression()
      .is_some_and(|m| starts_like_a_declaration(m.object())),
    Expression::UpdateExpression(u) if !u.prefix => u
      .argument
      .as_member_expression()
      .is_some_and(|m| starts_like_a_declaration(m.object())),
    Expression::TSAsExpression(t) => starts_like_a_declaration(&t.expression),
    Expression::TSSatisfiesExpression(t) => starts_like_a_declaration(&t.expression),
    Expression::TSNonNullExpression(t) => starts_like_a_declaration(&t.expression),
    Expression::TSInstantiationExpression(t) => starts_like_a_declaration(&t.expression),
    Expression::ChainExpression(c) => match &c.expression {
      ChainElement::CallExpression(call) => starts_like_a_declaration(&call.callee),
      ChainElement::TSNonNullExpression(t) => starts_like_a_declaration(&t.expression),
      member => member
        .as_member_expression()
        .is_some_and(|m| starts_like_a_declaration(m.object())),
    },
    _ => false,
  }
}
