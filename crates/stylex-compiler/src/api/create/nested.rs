//! Handle create calls outside the top-level declaration pass.

use super::*;

impl<'c> Cx<'c> {
  /// Compiles the `create` calls in a top-level statement that pass 1 skips, in Babel's order.
  pub(crate) fn nested_creates_in<'p, 'a>(
    &mut self,
    stmt: &'p Statement<'a>,
    scope: &Scope<'p, 'a>,
  ) -> Res<()> {
    if !self.has_create_text {
      return Ok(());
    }
    let mut v = NestedCreates {
      cx: self,
      scope,
      stmt_start: stmt.span().start,
      nested: 0,
      error: None,
    };
    // Pass 1 compiles the statement's own `create` declarators (and `export default`).
    let decl = crate::imports::var_declaration(stmt);
    match (decl, stmt) {
      (Some(d), _) => {
        for decl in &d.declarations {
          if let (BindingPattern::BindingIdentifier(_), Some(Expression::CallExpression(c))) = (
            &decl.id,
            decl.init.as_ref().map(|e| e.without_parentheses()),
          ) && scope.api(&c.callee).is_some()
          {
            for a in &c.arguments {
              v.visit_argument(a);
            }
            continue;
          }
          // `create({...}) as const`: pass 1 compiles the create (transform.rs).
          if let Some(Expression::CallExpression(c)) =
            decl.init.as_ref().and_then(|e| create_under_ts(e, scope))
            && matches!(decl.id, BindingPattern::BindingIdentifier(_))
          {
            for a in &c.arguments {
              v.visit_argument(a);
            }
            continue;
          }
          // `(cov().s[0]++, create({...}))`: pass 1 compiles the create (transform.rs).
          if let Some(Expression::SequenceExpression(sq)) =
            decl.init.as_ref().map(|e| e.without_parentheses())
            && let Some(Expression::CallExpression(c)) =
              sq.expressions.last().map(|e| e.without_parentheses())
            && scope.api(&c.callee) == Some("create")
            && matches!(decl.id, BindingPattern::BindingIdentifier(_))
          {
            for e in &sq.expressions[..sq.expressions.len() - 1] {
              v.visit_expression(e);
            }
            for a in &c.arguments {
              v.visit_argument(a);
            }
            continue;
          }
          v.visit_variable_declarator(decl);
        }
      },
      (None, Statement::ExportDefaultDeclaration(e))
        if matches!(
          e.declaration.as_expression().map(|e| e.without_parentheses()),
          Some(Expression::CallExpression(c)) if scope.api(&c.callee) == Some("create")
        ) => {},
      _ => walk::walk_statement(&mut v, stmt),
    }
    match v.error.take() {
      Some(e) => Err(e),
      None => Ok(()),
    }
  }
}

struct NestedCreates<'x, 'c, 's, 'p, 'a> {
  cx: &'x mut Cx<'c>,
  scope: &'s Scope<'p, 'a>,
  stmt_start: u32,
  /// Functions and statements entered below the top-level statement (`isProgramLevel`).
  nested: u32,
  error: Option<StxErr>,
}

impl<'x, 'c, 's, 'p, 'a> NestedCreates<'x, 'c, 's, 'p, 'a> {
  fn is_create(&self, c: &CallExpression<'a>) -> bool {
    self.scope.api(&c.callee) == Some("create") && !self.cx.handled.contains(&c.span.start)
  }

  fn compile(&mut self, c: &CallExpression<'a>, var_name: Option<&str>) {
    self.cx.handled.insert(c.span.start);
    match self
      .cx
      .compile_create(self.scope, c, self.stmt_start, var_name)
    {
      Err(e) => self.error = Some(e),
      Ok(mut created) => {
        self
          .cx
          .register(std::mem::take(&mut created.rules), self.stmt_start);
        let text = print_create(&created, None);
        if self.nested == 0 {
          self.cx.edits.replace_atom(c.span, format!("({text})"));
          return;
        }
        let uid = self
          .cx
          .hoist_const(self.scope, self.stmt_start, "styles", &text);
        self.cx.edits.replace_atom(c.span, uid);
      },
    }
  }
}

impl<'x, 'c, 's, 'p, 'a> Visit<'a> for NestedCreates<'x, 'c, 's, 'p, 'a> {
  fn visit_statement(&mut self, it: &Statement<'a>) {
    if self.error.is_some() {
      return;
    }
    self.nested += 1;
    walk::walk_statement(self, it);
    self.nested -= 1;
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
    self.nested += 1;
    walk::walk_function(self, it, flags);
    self.nested -= 1;
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    self.nested += 1;
    walk::walk_arrow_function_expression(self, it);
    self.nested -= 1;
  }

  fn visit_expression_statement(&mut self, it: &ExpressionStatement<'a>) {
    if let Expression::CallExpression(c) = it.expression.without_parentheses()
      && self.scope.api(&c.callee) == Some("create")
    {
      return;
    }
    walk::walk_expression_statement(self, it);
  }

  fn visit_variable_declarator(&mut self, d: &VariableDeclarator<'a>) {
    if let (BindingPattern::BindingIdentifier(id), Some(Expression::CallExpression(c))) =
      (&d.id, d.init.as_ref().map(|e| e.without_parentheses()))
      && self.is_create(c)
    {
      self.compile(c, Some(id.name.as_str()));
      return;
    }
    walk::walk_variable_declarator(self, d);
  }

  fn visit_call_expression(&mut self, c: &CallExpression<'a>) {
    if self.error.is_some() {
      return;
    }
    if self.is_create(c) {
      self.compile(c, None);
      return;
    }
    walk::walk_call_expression(self, c);
  }
}

impl<'x, 'c, 's, 'p, 'a> Pass2<'x, 'c, 's, 'p, 'a> {
  /// A below-top-level create declarator `nested_creates` compiled. True when pass 2 skips it.
  pub(crate) fn hoist_nested_create(&mut self, d: &VariableDeclarator<'a>) -> bool {
    if let (BindingPattern::BindingIdentifier(_), Some(Expression::CallExpression(c))) =
      (&d.id, d.init.as_ref().map(|e| e.without_parentheses()))
      && self.scope.api(&c.callee) == Some("create")
      && !self.style_calls.contains(&(c.span.start, c.span.end))
    {
      return self.cx.handled.contains(&c.span.start);
    }
    false
  }

  /// Any other create call `nested_creates` compiled. Returns true when handled.
  pub(crate) fn skip_compiled_create(&self, c: &CallExpression<'a>) -> bool {
    self.cx.handled.contains(&c.span.start)
      && self.scope.api(&c.callee) == Some("create")
      && !self.style_calls.contains(&(c.span.start, c.span.end))
  }
}
