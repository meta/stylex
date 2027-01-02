//! Collect lexical bindings and writes before resolving references.

use super::*;

/// What a name is bound to, in Babel's terms (`binding.path`).
#[derive(Clone, Copy, Debug)]
pub enum BindKind<'p, 'a> {
  /// `const|let|var x = init` (init is `None` for `let x;`).
  Var(Option<&'p Expression<'a>>),
  /// A name inside a destructuring declarator (`binding.path` is the declarator).
  Pattern(&'p VariableDeclarator<'a>),
  /// `import { x } from 'source'`.
  ImportNamed,
  ImportDefault,
  ImportNamespace,
  /// A binding `path.resolve()` cannot follow (TS enums): `Referenced constant is not defined.`
  Unresolvable,
  /// Anything else evaluation refuses. The string is Babel's node type for `binding.path`.
  Other(&'static str),
}

#[derive(Clone, Debug)]
pub struct Binding<'p, 'a> {
  pub kind: BindKind<'p, 'a>,
  /// The range the name is visible in.
  pub scope: (u32, u32),
  /// Babel's `binding.path` node span.
  pub decl: (u32, u32),
  /// Reassigned or redeclared: Babel's `constantViolations` (the binding is not `constant`).
  pub violated: bool,
  /// Babel's `isMutated` (property writes, `delete`, mutating calls). Only checked when evaluated.
  pub mutated: bool,
}

#[derive(Default)]
pub struct Bindings<'p, 'a> {
  /// References that generated names could capture, including undeclared globals.
  pub(crate) uid_refs: HashSet<&'a str>,
  map: HashMap<&'a str, Vec<Binding<'p, 'a>>>,
}

impl<'p, 'a> Bindings<'p, 'a> {
  /// The binding `name` refers to at byte offset `pos`: the innermost scope that holds it.
  pub fn lookup(&self, name: &str, pos: u32) -> Option<&Binding<'p, 'a>> {
    let list = self.map.get(name)?;
    let mut best: Option<&Binding> = None;
    for b in list {
      if b.scope.0 <= pos && pos < b.scope.1 {
        let w = b.scope.1 - b.scope.0;
        if best.is_none_or(|x| w <= x.scope.1 - x.scope.0) {
          best = Some(b);
        }
      }
    }
    best
  }

  pub fn is_top_level(&self, id: &IdentifierReference) -> bool {
    self
      .lookup(id.name.as_str(), id.span.start)
      .is_some_and(|b| b.scope == (0, u32::MAX))
  }

  pub fn is_bound(&self, name: &str, pos: u32) -> bool {
    self.lookup(name, pos).is_some()
  }
}

pub(super) fn collect<'p, 'a>(program: &'p Program<'a>) -> (HashSet<String>, Bindings<'p, 'a>) {
  let mut names = Names::default();
  names.visit_program(program);
  let declared = std::mem::take(&mut names.declared);
  (declared, names.finish())
}

const MUTATING_ARRAY_METHODS: [&str; 9] = [
  "push",
  "pop",
  "shift",
  "unshift",
  "splice",
  "sort",
  "reverse",
  "fill",
  "copyWithin",
];

/// One pass over the program: every binding with its scope, plus writes to resolve later.
#[derive(Default)]
struct Names<'p, 'a> {
  declared: HashSet<String>,
  uid_refs: HashSet<&'a str>,
  list: Vec<(&'a str, Binding<'p, 'a>)>,
  /// (name, position, is a mutation) of a reassignment or a mutation.
  writes: Vec<(&'a str, u32, bool)>,
  /// Open scopes: (range, is a function or program scope).
  stack: Vec<((u32, u32), bool)>,
  var_kind: Option<VariableDeclarationKind>,
}

/// The AST arena outlives the visitor's borrow, so its node references are valid for `'p`.
fn extend<'p, T>(r: &T) -> &'p T {
  unsafe { &*(r as *const T) }
}

impl<'p, 'a> Names<'p, 'a> {
  fn scope(&self, function: bool) -> (u32, u32) {
    self
      .stack
      .iter()
      .rev()
      .find(|(_, f)| !function || *f)
      .map(|(s, _)| *s)
      .unwrap_or((0, u32::MAX))
  }

  fn bind(&mut self, name: &'a str, kind: BindKind<'p, 'a>, scope: (u32, u32), decl: (u32, u32)) {
    self.list.push((
      name,
      Binding {
        kind,
        scope,
        decl,
        violated: false,
        mutated: false,
      },
    ));
  }

  fn bind_pattern(
    &mut self,
    p: &BindingPattern<'a>,
    kind: BindKind<'p, 'a>,
    scope: (u32, u32),
    decl: (u32, u32),
  ) {
    for id in p.get_binding_identifiers() {
      self.bind(id.name.as_str(), kind, scope, decl);
    }
  }

  fn write_target(&mut self, t: &AssignmentTarget<'a>) {
    match t {
      AssignmentTarget::AssignmentTargetIdentifier(id) => {
        self.writes.push((id.name.as_str(), id.span.start, false));
      },
      AssignmentTarget::ArrayAssignmentTarget(a) => {
        for el in a.elements.iter().flatten() {
          self.write_maybe_default(el);
        }
        if let Some(r) = &a.rest {
          self.write_target(&r.target);
        }
      },
      AssignmentTarget::ObjectAssignmentTarget(o) => {
        for p in &o.properties {
          match p {
            AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(i) => {
              self
                .writes
                .push((i.binding.name.as_str(), i.binding.span.start, false));
            },
            AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
              self.write_maybe_default(&p.binding);
            },
          }
        }
        if let Some(r) = &o.rest {
          self.write_target(&r.target);
        }
      },
      t => {
        if let Some(m) = t.as_member_expression() {
          self.mutate_member(m);
        }
      },
    }
  }

  fn write_maybe_default(&mut self, t: &AssignmentTargetMaybeDefault<'a>) {
    match t {
      AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(d) => self.write_target(&d.binding),
      t => {
        if let Some(t) = t.as_assignment_target() {
          self.write_target(t);
        }
      },
    }
  }

  /// `x.y = ...`, `x.y++`, `delete x.y`: a mutation of `x` (only when `x` is the direct object).
  fn mutate_member(&mut self, m: &MemberExpression<'a>) {
    if let Expression::Identifier(o) = m.object().without_parentheses() {
      self.writes.push((o.name.as_str(), o.span.start, true));
    }
  }

  fn finish(mut self) -> Bindings<'p, 'a> {
    // Redeclaring in one scope is a constant violation. Babel keeps the first as `binding.path`.
    let mut seen: HashMap<(&str, (u32, u32)), usize> = HashMap::default();
    let mut dup = vec![false; self.list.len()];
    for i in 0..self.list.len() {
      let key = (self.list[i].0, self.list[i].1.scope);
      if let Some(&j) = seen.get(&key) {
        self.list[j].1.violated = true;
        dup[i] = true;
      } else {
        seen.insert(key, i);
      }
    }
    let mut out = Bindings {
      uid_refs: self.uid_refs,
      ..Default::default()
    };
    for (i, (name, b)) in self.list.into_iter().enumerate() {
      if !dup[i] {
        out.map.entry(name).or_default().push(b);
      }
    }
    for (name, pos, mutation) in self.writes {
      let Some(list) = out.map.get_mut(name) else {
        continue;
      };
      let mut best: Option<usize> = None;
      for (i, b) in list.iter().enumerate() {
        if b.scope.0 <= pos && pos < b.scope.1 {
          let w = b.scope.1 - b.scope.0;
          if best.is_none_or(|j| w <= list[j].scope.1 - list[j].scope.0) {
            best = Some(i);
          }
        }
      }
      if let Some(i) = best {
        if mutation {
          list[i].mutated = true;
        } else {
          list[i].violated = true;
        }
      }
    }
    out
  }
}

fn span(s: oxc_span::Span) -> (u32, u32) {
  (s.start, s.end)
}

impl<'p, 'a> Visit<'a> for Names<'p, 'a> {
  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    // generateUid always starts with an underscore.
    if it.name.starts_with('_') {
      self.uid_refs.insert(it.name.as_str());
    }
  }

  fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
    self.declared.insert(it.name.to_string());
  }

  fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
    let saved = self.var_kind.replace(it.kind);
    walk::walk_variable_declaration(self, it);
    self.var_kind = saved;
  }

  fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
    let function = matches!(self.var_kind, Some(VariableDeclarationKind::Var) | None);
    let scope = self.scope(function);
    let kind = match &it.id {
      BindingPattern::BindingIdentifier(_) => BindKind::Var(it.init.as_ref().map(extend)),
      _ => BindKind::Pattern(extend(it)),
    };
    self.bind_pattern(&it.id, kind, scope, span(it.span));
    walk::walk_variable_declarator(self, it);
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    if it.is_declaration()
      && let Some(id) = &it.id
    {
      let scope = self.scope(false);
      self.bind(
        id.name.as_str(),
        BindKind::Other("FunctionDeclaration"),
        scope,
        span(it.span),
      );
    }
    self.stack.push((span(it.span), true));
    if !it.is_declaration()
      && let Some(id) = &it.id
    {
      self.bind(
        id.name.as_str(),
        BindKind::Other("FunctionExpression"),
        span(it.span),
        span(it.span),
      );
    }
    walk::walk_function(self, it, flags);
    self.stack.pop();
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    self.stack.push((span(it.span), true));
    walk::walk_arrow_function_expression(self, it);
    self.stack.pop();
  }

  fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
    // Body declarations (including var) do not shadow reads in parameter defaults.
    self.stack.push((span(it.span), true));
    walk::walk_function_body(self, it);
    self.stack.pop();
  }

  fn visit_formal_parameters(&mut self, it: &FormalParameters<'a>) {
    let scope = self.scope(true);
    for p in &it.items {
      let ty = match (&p.pattern, &p.initializer) {
        (_, Some(_)) => "AssignmentPattern",
        (BindingPattern::BindingIdentifier(_), None) => "Identifier",
        (BindingPattern::ObjectPattern(_), None) => "ObjectPattern",
        (BindingPattern::ArrayPattern(_), None) => "ArrayPattern",
        (BindingPattern::AssignmentPattern(_), None) => "AssignmentPattern",
      };
      let decl = match &p.pattern {
        BindingPattern::BindingIdentifier(id) if p.initializer.is_none() => span(id.span),
        _ => span(p.span),
      };
      self.bind_pattern(&p.pattern, BindKind::Other(ty), scope, decl);
    }
    if let Some(r) = &it.rest {
      self.bind_pattern(
        &r.rest.argument,
        BindKind::Other("RestElement"),
        scope,
        span(r.span),
      );
    }
    walk::walk_formal_parameters(self, it);
  }

  fn visit_class(&mut self, it: &Class<'a>) {
    if let Some(id) = &it.id {
      if it.is_declaration() {
        let scope = self.scope(false);
        self.bind(
          id.name.as_str(),
          BindKind::Other("ClassDeclaration"),
          scope,
          span(it.span),
        );
      } else {
        self.bind(
          id.name.as_str(),
          BindKind::Other("ClassExpression"),
          span(it.span),
          span(it.span),
        );
      }
    }
    self.stack.push((span(it.span), false));
    walk::walk_class(self, it);
    self.stack.pop();
  }

  fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
    self.stack.push((span(it.span), false));
    walk::walk_block_statement(self, it);
    self.stack.pop();
  }

  fn visit_static_block(&mut self, it: &StaticBlock<'a>) {
    self.stack.push((span(it.span), true));
    walk::walk_static_block(self, it);
    self.stack.pop();
  }

  fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
    self.stack.push((span(it.span), false));
    walk::walk_for_statement(self, it);
    self.stack.pop();
  }

  fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
    if let Some(t) = it.left.as_assignment_target() {
      self.write_target(t);
    }
    self.stack.push((span(it.span), false));
    walk::walk_for_in_statement(self, it);
    self.stack.pop();
  }

  fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
    if let Some(t) = it.left.as_assignment_target() {
      self.write_target(t);
    }
    self.stack.push((span(it.span), false));
    walk::walk_for_of_statement(self, it);
    self.stack.pop();
  }

  fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
    self.stack.push((span(it.span), false));
    walk::walk_switch_statement(self, it);
    self.stack.pop();
  }

  fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
    self.stack.push((span(it.span), false));
    if let Some(p) = &it.param {
      self.bind_pattern(
        &p.pattern,
        BindKind::Other("CatchClause"),
        span(it.span),
        span(it.span),
      );
    }
    walk::walk_catch_clause(self, it);
    self.stack.pop();
  }

  fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
    if let Some(specs) = &it.specifiers {
      for sp in specs {
        let (name, kind, s) = match sp {
          ImportDeclarationSpecifier::ImportSpecifier(s) => {
            (s.local.name.as_str(), BindKind::ImportNamed, s.span)
          },
          ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
            (s.local.name.as_str(), BindKind::ImportDefault, s.span)
          },
          ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
            (s.local.name.as_str(), BindKind::ImportNamespace, s.span)
          },
        };
        self.bind(name, kind, (0, u32::MAX), span(s));
      }
    }
    walk::walk_import_declaration(self, it);
  }

  fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
    let scope = self.scope(false);
    self.bind(
      it.id.name.as_str(),
      BindKind::Unresolvable,
      scope,
      span(it.span),
    );
    walk::walk_ts_enum_declaration(self, it);
  }

  fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
    self.write_target(&it.left);
    walk::walk_assignment_expression(self, it);
  }

  fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
    match &it.argument {
      SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
        self.writes.push((id.name.as_str(), id.span.start, false));
      },
      t => {
        if let Some(m) = t.as_member_expression() {
          self.mutate_member(m);
        }
      },
    }
    walk::walk_update_expression(self, it);
  }

  fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
    if it.operator == UnaryOperator::Delete
      && let Some(m) = it.argument.without_parentheses().as_member_expression()
    {
      self.mutate_member(m);
    }
    walk::walk_unary_expression(self, it);
  }

  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    if let Some(m) = it.callee.without_parentheses().as_member_expression() {
      let prop = match m {
        MemberExpression::StaticMemberExpression(s) => Some(s.property.name.as_str()),
        _ => None,
      };
      if prop.is_some_and(|p| MUTATING_ARRAY_METHODS.contains(&p)) {
        self.mutate_member(m);
      }
      let prop = prop.or_else(|| match m {
        MemberExpression::ComputedMemberExpression(c) => match &c.expression {
          Expression::StringLiteral(s) => s.value.as_str(),
          _ => None,
        },
        _ => None,
      });
      if matches!(m.object().without_parentheses(), Expression::Identifier(o) if o.name == "Object")
        && prop.is_some_and(|p| {
          matches!(
            p,
            "assign" | "defineProperty" | "defineProperties" | "setPrototypeOf"
          )
        })
        && let Some(arg) = it.arguments.first().and_then(Argument::as_expression)
        && let Expression::Identifier(id) = arg.without_parentheses()
      {
        self.writes.push((id.name.as_str(), id.span.start, true));
      }
    }
    walk::walk_call_expression(self, it);
  }
}
