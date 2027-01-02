//! Resolve StyleX namespaces, API aliases and helpers at the point of use.

use super::*;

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

impl crate::transform::Cx<'_> {
  pub(crate) fn uid(&mut self, scope: &Scope, base: &str) -> String {
    // Babel's `generateUid`. Strip `_` and trailing digits, then try `_x`, `_x2`..`_x9`, `_x0`...
    let base = format!(
      "_{}",
      base
        .trim_start_matches('_')
        .trim_end_matches(|c: char| c.is_ascii_digit())
    );
    let name = |i: u32| match i {
      0 => base.clone(),
      i => {
        let n = if i >= 11 {
          i - 1
        } else if i >= 9 {
          i - 9
        } else {
          i + 1
        };
        format!("{base}{n}")
      },
    };
    let mut i = self.uid_next.get(&base).copied().unwrap_or(0);
    let mut uid = name(i);
    while self.uids.contains(&uid)
      || scope.declared.contains(&uid)
      || scope.bindings.uid_refs.contains(uid.as_str())
    {
      i += 1;
      uid = name(i);
    }
    self.uid_next.insert(base.clone(), i + 1);
    self.uids.insert(uid.clone());
    uid
  }

  /// Adds `const <name> = <init>;` before the statement at `at`, with a fresh name. Returns it.
  pub(crate) fn hoist_const(&mut self, scope: &Scope, at: u32, base: &str, init: &str) -> String {
    let name = self.uid(scope, base);
    self
      .injects
      .entry(at)
      .or_default()
      .push_str(&format!("const {name} = {init};\n"));
    name
  }
}
