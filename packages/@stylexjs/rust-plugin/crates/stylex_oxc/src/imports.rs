//! Import discovery and a binding table with Babel's scoping, violations and mutations.

use crate::fx::{HashMap, HashSet, IndexSet};
use std::path::PathBuf;

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::operator::UnaryOperator;
use oxc_syntax::scope::ScopeFlags;

use crate::eval::Scope;
use crate::options::{ImportSource, Opts};
use crate::resolve::{file_path_resolver, is_theme_import, resolve_vars_import};

#[derive(Default)]
pub struct Imports {
  /// Locals bound to the StyleX namespace (`import * as stylex`, default imports, `{from, as}`).
  pub ns: IndexSet<String>,
  /// Named imports: local -> imported name.
  pub named: HashMap<String, String>,
  /// Locals bound to a `.stylex` file export: local -> (canonical file, export name).
  pub vars: HashMap<String, (String, String)>,
  /// `experimental_crossFileParsing` imports: local -> (absolute file, export name).
  pub files: HashMap<String, (PathBuf, String)>,
  /// The first import from a StyleX source, type-only ones included.
  pub any_source: Option<String>,
  /// `.stylex` import local -> (import declaration start, source literal span).
  pub var_sources: HashMap<String, (u32, (u32, u32))>,
  /// The namespace an `sx` prop adds when the file has none. Babel counts it for props() calls.
  pub sx_ns: Option<String>,
}

/// The imported value denoted by an expression at its point of use.
#[derive(Clone, Copy)]
pub(crate) enum StylexRef<'b> {
  Namespace,
  Api(&'b str),
  Helper(&'b str, &'b str),
  // An implicit JSX namespace can only supply props and attrs.
  Jsx,
}

impl<'b> StylexRef<'b> {
  fn member(self, key: &'b str) -> Option<Self> {
    match self {
      Self::Namespace => Some(Self::Api(key)),
      Self::Jsx if matches!(key, "props" | "attrs") => Some(Self::Api(key)),
      Self::Api(group @ ("when" | "types")) => Some(Self::Helper(group, key)),
      _ => None,
    }
  }
}

impl Scope<'_, '_> {
  /// Resolve calls through the same lexical bindings in both transform passes and the evaluator.
  pub(crate) fn api<'b>(&'b self, callee: &'b Expression) -> Option<&'b str> {
    match self.stylex_ref(callee, 0)? {
      StylexRef::Namespace => Some("default"),
      StylexRef::Api(name) => Some(name),
      _ => None,
    }
  }

  pub(crate) fn helper<'b>(&'b self, callee: &'b Expression, group: &str) -> Option<&'b str> {
    match self.stylex_ref(callee, 0)? {
      StylexRef::Helper(g, name) if g == group => Some(name),
      _ => None,
    }
  }

  fn stylex_ref<'b>(&'b self, expr: &'b Expression, depth: u32) -> Option<StylexRef<'b>> {
    // Bound the work on deeply nested members and chains of aliases.
    if depth > 64 {
      return None;
    }
    match expr.get_inner_expression() {
      Expression::Identifier(id) => self.stylex_ident(id.name.as_str(), id.span.start, depth),
      expr => {
        let m = expr.as_member_expression()?;
        let base = self.stylex_ref(m.object(), depth + 1)?;
        let key = match m {
          MemberExpression::StaticMemberExpression(s) => s.property.name.as_str(),
          MemberExpression::ComputedMemberExpression(c) => self.static_string(&c.expression, 0)?,
          _ => return None,
        };
        base.member(key)
      },
    }
  }

  pub(crate) fn stylex_ident<'b>(
    &'b self,
    name: &str,
    pos: u32,
    depth: u32,
  ) -> Option<StylexRef<'b>> {
    let Some(b) = self.bindings.lookup(name, pos) else {
      return (self.imports.sx_ns.as_deref() == Some(name)).then_some(StylexRef::Jsx);
    };
    if b.violated || b.mutated {
      return None;
    }
    if b.scope == (0, u32::MAX) {
      if self.imports.ns.contains(name) {
        return Some(StylexRef::Namespace);
      }
      if let Some(api) = self.imports.named.get(name) {
        return Some(StylexRef::Api(api));
      }
    }
    if pos < b.decl.1 {
      return None;
    }
    match b.kind {
      BindKind::Var(Some(init)) => self.stylex_ref(init, depth + 1),
      BindKind::Pattern(decl) => {
        let base = self.stylex_ref(decl.init.as_ref()?, depth + 1)?;
        self.pattern_ref(&decl.id, name, base)
      },
      _ => None,
    }
  }

  /// Follow the selected path in a destructuring alias, e.g. `{when: {ancestor: a}}`.
  fn pattern_ref<'b>(
    &'b self,
    pattern: &'b BindingPattern,
    name: &str,
    base: StylexRef<'b>,
  ) -> Option<StylexRef<'b>> {
    match pattern {
      BindingPattern::BindingIdentifier(id) if id.name == name => Some(base),
      BindingPattern::ObjectPattern(o) => o.properties.iter().find_map(|p| {
        let key = match &p.key {
          PropertyKey::StaticIdentifier(id) => id.name.as_str(),
          key => self.static_string(key.as_expression()?, 0)?,
        };
        self.pattern_ref(&p.value, name, base.member(key)?)
      }),
      _ => None,
    }
  }

  /// Computed API names must be known without running user code.
  fn static_string<'b>(&'b self, expr: &'b Expression, depth: u32) -> Option<&'b str> {
    match expr.get_inner_expression() {
      Expression::StringLiteral(s) => s.value.as_str(),
      Expression::TemplateLiteral(t) if t.expressions.is_empty() => {
        t.quasis.first()?.value.cooked?.as_str()
      },
      Expression::Identifier(id) if depth < 64 => {
        let b = self.bindings.lookup(id.name.as_str(), id.span.start)?;
        if b.violated || b.mutated || id.span.start < b.decl.1 {
          return None;
        }
        let BindKind::Var(Some(init)) = b.kind else {
          return None;
        };
        self.static_string(init, depth + 1)
      },
      _ => None,
    }
  }
}

impl Imports {
  pub fn is_empty(&self) -> bool {
    self.ns.is_empty() && self.named.is_empty()
  }
}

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

pub(crate) fn build_scope<'p, 'a>(program: &'p Program<'a>, opts: &Opts) -> Scope<'p, 'a> {
  let mut names = Names::default();
  names.visit_program(program);
  let declared = std::mem::take(&mut names.declared);
  let bindings = names.finish();
  let mut imports = Imports::default();
  let mut consts = HashMap::default();
  let mut exported = HashSet::default();
  for stmt in &program.body {
    match stmt {
      Statement::ImportDeclaration(d) => read_import(d, opts, &mut imports),
      Statement::ExportNamedDeclaration(e) => {
        for sp in &e.specifiers {
          // `export { a as b }` is a renamed export, which Babel does not count.
          if sp.local.name() == sp.exported.name() {
            exported.insert(sp.local.name().to_string());
          }
        }
      },
      _ => {
        if let Some(d) = var_declaration(stmt) {
          read_declaration(d, opts, &bindings, &mut imports, &mut consts);
        }
      },
    }
  }
  Scope {
    imports,
    consts,
    values: HashMap::default(),
    declared,
    bindings,
    used_imports: Default::default(),
    exported,
    const_cache: Default::default(),
    protos: Default::default(),
    dyn_calls: Default::default(),
    code: "",
  }
}

/// One import declaration: StyleX namespace and named imports, and imports of theme files.
fn read_import(d: &ImportDeclaration, opts: &Opts, imports: &mut Imports) {
  let source = d.source.value.as_str().unwrap_or("");
  if imports.any_source.is_none()
    && opts.import_sources.iter().any(
      |s| matches!(s, ImportSource::Plain(p) | ImportSource::Named { from: p, .. } if p == source),
    )
  {
    imports.any_source = Some(source.to_string());
  }
  if d.import_kind.is_type() {
    return;
  }
  let mut matched_ns_as: Option<&str> = None;
  let mut plain = false;
  for s in &opts.import_sources {
    match s {
      ImportSource::Plain(p) if p == source => plain = true,
      ImportSource::Named { from, as_ } if from == source => matched_ns_as = Some(as_),
      _ => {},
    }
  }
  let Some(specs) = &d.specifiers else { return };
  if plain {
    for sp in specs {
      match sp {
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
          imports.ns.insert(s.local.name.to_string());
        },
        ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
          imports.ns.insert(s.local.name.to_string());
        },
        ImportDeclarationSpecifier::ImportSpecifier(s) => {
          let imported = s.imported.name().to_string();
          if imported == "default" {
            imports.ns.insert(s.local.name.to_string());
          } else {
            imports.named.insert(s.local.name.to_string(), imported);
          }
        },
      }
    }
  } else if let Some(as_) = matched_ns_as {
    for sp in specs {
      if let ImportDeclarationSpecifier::ImportSpecifier(s) = sp
        && s.imported.name().as_str() == as_
      {
        imports.ns.insert(s.local.name.to_string());
      }
    }
  } else if let Some(file) = cross_file_path(source, opts) {
    bind_theme_imports(d, specs, file, &mut imports.files, &mut imports.var_sources);
  } else if let Some(file) = resolve_vars_import(source, opts) {
    bind_theme_imports(d, specs, file, &mut imports.vars, &mut imports.var_sources);
  }
}

/// One top-level variable declaration: `require` of a StyleX source, and constants.
fn read_declaration<'p, 'a>(
  d: &'p VariableDeclaration<'a>,
  opts: &Opts,
  bindings: &Bindings,
  imports: &mut Imports,
  consts: &mut HashMap<String, &'p Expression<'a>>,
) {
  for v in &d.declarations {
    // Babel's `readRequires`. `require('<source>')` with exactly one string argument.
    let stylex_require = matches!(v.init.as_ref().map(Expression::without_parentheses), Some(Expression::CallExpression(c))
    if matches!(c.callee.without_parentheses(), Expression::Identifier(r) if r.name == "require" && !bindings.is_bound("require", r.span.start))
      && c.arguments.len() == 1
      && matches!(c.arguments[0].as_expression(), Some(Expression::StringLiteral(s))
        if opts.import_sources.iter().any(|i| match i {
          ImportSource::Plain(p) => s.value.as_str() == Some(p.as_str()),
          ImportSource::Named { from, .. } => s.value.as_str() == Some(from.as_str()),
        })));
    match (&v.id, &v.init) {
      // `const stylex = require('stylex')`
      (BindingPattern::BindingIdentifier(id), Some(_)) if stylex_require => {
        imports.ns.insert(id.name.to_string());
      },
      // `const { create, props: p } = require('stylex')`, plain `key: name` only, as Babel.
      (BindingPattern::ObjectPattern(o), Some(_)) if stylex_require => {
        for prop in &o.properties {
          if prop.computed {
            continue;
          }
          if let PropertyKey::StaticIdentifier(key) = &prop.key
            && let BindingPattern::BindingIdentifier(local) = &prop.value
          {
            imports
              .named
              .insert(local.name.to_string(), key.name.to_string());
          }
        }
      },
      (BindingPattern::BindingIdentifier(id), Some(init)) => {
        consts.insert(id.name.to_string(), init);
      },
      _ => {},
    }
  }
}

/// Binds each named import of a theme file and records the declaration and source spans.
fn bind_theme_imports<F: Clone>(
  d: &ImportDeclaration,
  specs: &[ImportDeclarationSpecifier],
  file: F,
  names: &mut HashMap<String, (F, String)>,
  var_sources: &mut HashMap<String, (u32, (u32, u32))>,
) {
  for sp in specs {
    if let ImportDeclarationSpecifier::ImportSpecifier(s) = sp {
      names.insert(
        s.local.name.to_string(),
        (file.clone(), s.imported.name().to_string()),
      );
      var_sources.insert(
        s.local.name.to_string(),
        (d.span.start, (d.source.span.start, d.source.span.end)),
      );
    }
  }
}

/// The variable declaration of a statement, exported (`export const`) or not.
pub(crate) fn var_declaration<'s, 'a>(
  stmt: &'s Statement<'a>,
) -> Option<&'s VariableDeclaration<'a>> {
  match stmt {
    Statement::VariableDeclaration(d) => Some(d),
    Statement::ExportDeclaration(e) => match &e.declaration {
      Declaration::VariableDeclaration(d) => Some(d),
      _ => None,
    },
    _ => None,
  }
}

/// Babel's `['filePath', path]` resolution for `experimental_crossFileParsing`.
fn cross_file_path(source: &str, opts: &Opts) -> Option<PathBuf> {
  let mr = opts.module_resolution.as_ref()?;
  if mr.kind != "experimental_crossFileParsing" {
    return None;
  }
  let ext = &mr.theme_file_extension;
  if !is_theme_import(source, ext) {
    return None;
  }
  let filename = opts.filename.as_ref()?;
  file_path_resolver(source, filename, &opts.aliases, mr.root_dir.as_deref())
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
pub(crate) struct Names<'p, 'a> {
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
