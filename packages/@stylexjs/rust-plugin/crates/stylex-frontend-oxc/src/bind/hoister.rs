//! SWC's resolver `Hoister`, replayed over the oxc AST.
//!
//! Runs before a statement list is resolved and binds, in the current scope,
//! the declarations SWC hoists: `var`s (also from nested blocks), and at the
//! list's own level `let`, `const`, `using`, classes, functions, imports,
//! enums, namespaces, interfaces and type aliases (type aliases also from
//! nested blocks). Function declarations in nested blocks are left to their
//! block: the root resolves a module, which is strict. The catch rules are
//! SWC's (see `Hoister::visit_mut_catch_clause` there).

use oxc_ast::ast::*;

use super::resolver::{DeclKind, IdentSet, Resolver, for_each_binding};

pub(super) struct Hoister<'r, 'a> {
  r: &'r mut Resolver<'a>,
  kind: DeclKind,
  in_block: bool,
  in_catch_body: bool,
  excluded_from_catch: IdentSet<'a>,
  catch_param_decls: IdentSet<'a>,
}

impl<'r, 'a> Hoister<'r, 'a> {
  pub(super) fn new(r: &'r mut Resolver<'a>, kind: DeclKind) -> Self {
    Self {
      r,
      kind,
      in_block: false,
      in_catch_body: false,
      excluded_from_catch: IdentSet::default(),
      catch_param_decls: IdentSet::default(),
    }
  }

  /// `visit_mut_module_items`: in source order.
  pub(super) fn module_items(&mut self, items: &[Statement<'a>]) {
    for item in items {
      self.stmt(item);
    }
  }

  /// `visit_mut_stmts`: variable and function declarations first.
  pub(super) fn stmts(&mut self, stmts: &[Statement<'a>]) {
    let first = |stmt: &Statement<'a>| {
      matches!(stmt, Statement::FunctionDeclaration(_))
        || matches!(stmt, Statement::VariableDeclaration(v) if !is_using(v))
    };
    for stmt in stmts.iter().filter(|s| first(s)) {
      self.stmt(stmt);
    }
    for stmt in stmts.iter().filter(|s| !first(s)) {
      self.stmt(stmt);
    }
  }

  /// `visit_mut_block_stmt`.
  fn block(&mut self, stmts: &[Statement<'a>]) {
    let old = self.in_block;
    self.in_block = true;
    self.stmts(stmts);
    self.in_block = old;
  }

  fn stmt(&mut self, stmt: &Statement<'a>) {
    match stmt {
      Statement::BlockStatement(b) => self.block(&b.body),
      Statement::IfStatement(s) => {
        self.stmt(&s.consequent);
        if let Some(alt) = &s.alternate {
          self.stmt(alt);
        }
      },
      Statement::ForStatement(s) => {
        // `visit_mut_var_decl_or_expr`: `let`/`const` stay in the loop.
        if let Some(ForStatementInit::VariableDeclaration(v)) = &s.init
          && v.kind == VariableDeclarationKind::Var
        {
          self.var_decl(v);
        }
        self.stmt(&s.body);
      },
      Statement::ForInStatement(s) => {
        self.for_head(&s.left);
        self.stmt(&s.body);
      },
      Statement::ForOfStatement(s) => {
        self.for_head(&s.left);
        self.stmt(&s.body);
      },
      Statement::WhileStatement(s) => self.stmt(&s.body),
      Statement::DoWhileStatement(s) => self.stmt(&s.body),
      Statement::LabeledStatement(s) => self.stmt(&s.body),
      Statement::WithStatement(s) => self.stmt(&s.body),
      Statement::TryStatement(s) => {
        self.block(&s.block.body);
        if let Some(handler) = &s.handler {
          self.catch_clause(handler);
        }
        if let Some(finalizer) = &s.finalizer {
          self.block(&finalizer.body);
        }
      },
      Statement::SwitchStatement(s) => {
        let old = self.in_block;
        self.in_block = true;
        for case in &s.cases {
          self.stmts(&case.consequent);
        }
        self.in_block = old;
      },
      Statement::ImportDeclaration(decl) => {
        if let Some(specifiers) = &decl.specifiers {
          for specifier in specifiers {
            let local = specifier.local();
            self
              .r
              .modify(local.name, local.span.start, DeclKind::Lexical);
            if self.r.handle_types {
              self.r.current().types.insert(local.name);
            }
          }
        }
      },
      Statement::ExportNamedDeclaration(_) => {},
      Statement::ExportDeclaration(decl) => self.decl(&decl.declaration),
      Statement::ExportDefaultDeclaration(decl) => match &decl.declaration {
        ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
          if let Some(id) = &f.id {
            self.r.modify(id.name, id.span.start, DeclKind::Var);
          }
        },
        ExportDefaultDeclarationKind::ClassDeclaration(c) => {
          if let Some(id) = &c.id {
            self.r.modify(id.name, id.span.start, DeclKind::Lexical);
          }
          // The class is walked as an expression: only static blocks hold
          // statements.
          for element in &c.body.body {
            if let ClassElement::StaticBlock(block) = element {
              self.block(&block.body);
            }
          }
        },
        _ => {},
      },
      _ => {
        if let Some(decl) = stmt.as_declaration() {
          self.decl(decl);
        }
      },
    }
  }

  /// `visit_mut_decl`.
  fn decl(&mut self, decl: &Declaration<'a>) {
    match decl {
      Declaration::VariableDeclaration(v) if is_using(v) => self.using_decl(v),
      Declaration::VariableDeclaration(v) => self.var_decl(v),
      Declaration::FunctionDeclaration(f) => self.fn_decl(f),
      Declaration::ClassDeclaration(c) => self.class_decl(c),
      Declaration::TSInterfaceDeclaration(i) if self.r.handle_types => {
        if self.in_block {
          return;
        }
        self.modify_with_in_type(&i.id, DeclKind::Type, true);
      },
      Declaration::TSTypeAliasDeclaration(a) if self.r.handle_types => {
        self.modify_with_in_type(&a.id, DeclKind::Type, true);
      },
      Declaration::TSEnumDeclaration(e) if !self.in_block => {
        self.modify_with_in_type(&e.id, DeclKind::Lexical, false);
      },
      Declaration::TSNamespaceDeclaration(n) if !self.in_block => {
        self.modify_with_in_type(&n.id, DeclKind::Lexical, false);
      },
      _ => {},
    }
  }

  fn modify_with_in_type(&mut self, id: &BindingIdentifier<'a>, kind: DeclKind, in_type: bool) {
    let old = self.r.in_type;
    self.r.in_type = in_type;
    self.r.modify(id.name, id.span.start, kind);
    self.r.in_type = old;
  }

  /// `visit_mut_for_head`.
  fn for_head(&mut self, left: &ForStatementLeft<'a>) {
    if let ForStatementLeft::VariableDeclaration(v) = left {
      match v.kind {
        VariableDeclarationKind::Var => self.var_decl(v),
        VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing => {
          self.using_decl(v);
        },
        VariableDeclarationKind::Let | VariableDeclarationKind::Const => {},
      }
    }
  }

  /// `visit_mut_var_decl`.
  fn var_decl(&mut self, v: &VariableDeclaration<'a>) {
    if v.declare && !self.r.handle_types {
      return;
    }
    if self.in_block && v.kind != VariableDeclarationKind::Var {
      return;
    }
    let old = self.kind;
    self.kind = if v.kind == VariableDeclarationKind::Var {
      DeclKind::Var
    } else {
      DeclKind::Lexical
    };
    for declarator in &v.declarations {
      self.pat(&declarator.id);
    }
    self.kind = old;
  }

  /// `visit_mut_using_decl`.
  fn using_decl(&mut self, v: &VariableDeclaration<'a>) {
    if self.in_block {
      return;
    }
    let old = self.kind;
    self.kind = DeclKind::Lexical;
    for declarator in &v.declarations {
      self.pat(&declarator.id);
    }
    self.kind = old;
  }

  /// `visit_mut_fn_decl`.
  fn fn_decl(&mut self, f: &Function<'a>) {
    if f.declare && !self.r.handle_types {
      return;
    }
    let Some(id) = &f.id else { return };
    if self.catch_param_decls.contains(&id.name) {
      return;
    }
    // Block-level functions are block scoped in strict mode.
    if self.in_block {
      return;
    }
    self.r.modify(id.name, id.span.start, DeclKind::Function);
  }

  /// `visit_mut_class_decl`.
  fn class_decl(&mut self, c: &Class<'a>) {
    if c.declare && !self.r.handle_types {
      return;
    }
    if self.in_block {
      return;
    }
    let Some(id) = &c.id else { return };
    self.r.modify(id.name, id.span.start, DeclKind::Lexical);
    if self.r.handle_types {
      self.r.current().types.insert(id.name);
    }
  }

  /// `visit_mut_catch_clause`.
  fn catch_clause(&mut self, c: &CatchClause<'a>) {
    let old_exclude = std::mem::take(&mut self.excluded_from_catch);
    let old_in_catch_body = self.in_catch_body;
    let orig = self.catch_param_decls.clone();
    if let Some(param) = &c.param {
      for_each_binding(&param.pattern, &mut |id| {
        self.catch_param_decls.insert(id.name);
      });
    }
    self.in_catch_body = true;
    self.block(&c.body.body);
    self.in_catch_body = false;
    if let Some(param) = &c.param {
      self.pat(&param.pattern);
    }
    self.catch_param_decls = orig;
    self.in_catch_body = old_in_catch_body;
    self.excluded_from_catch = old_exclude;
  }

  /// `visit_mut_pat` / `visit_mut_assign_pat_prop`.
  fn pat(&mut self, pat: &BindingPattern<'a>) {
    match pat {
      BindingPattern::BindingIdentifier(id) => self.add_pat_id(id),
      BindingPattern::ObjectPattern(obj) => {
        for prop in &obj.properties {
          self.pat(&prop.value);
        }
        if let Some(rest) = &obj.rest {
          self.pat(&rest.argument);
        }
      },
      BindingPattern::ArrayPattern(arr) => {
        for elem in arr.elements.iter().flatten() {
          self.pat(elem);
        }
        if let Some(rest) = &arr.rest {
          self.pat(&rest.argument);
        }
      },
      BindingPattern::AssignmentPattern(assign) => self.pat(&assign.left),
    }
  }

  /// `Hoister::add_pat_id`.
  fn add_pat_id(&mut self, id: &BindingIdentifier<'a>) {
    let sym = id.name;
    if self.in_catch_body {
      // If we have a binding, it's a different variable.
      if self.r.scope_for_ref(sym, true).is_some() && self.catch_param_decls.contains(&sym) {
        return;
      }
      self.excluded_from_catch.insert(sym);
    } else if self.catch_param_decls.contains(&sym) && !self.excluded_from_catch.contains(&sym) {
      return;
    }
    self.r.modify(sym, id.span.start, self.kind);
  }
}

fn is_using(v: &VariableDeclaration<'_>) -> bool {
  matches!(
    v.kind,
    VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing
  )
}
