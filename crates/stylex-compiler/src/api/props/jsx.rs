//! Lower sx attributes and JSX props spreads and select the runtime import.

use super::*;

/// A folded props() value as a JSX attribute. Babel stringifies non-strings (`[object Object]`).
fn attr_text(v: &Val) -> String {
  match v {
    Val::Str(s) => s.clone(),
    _ => "[object Object]".to_string(),
  }
}

impl<'x, 'c, 's, 'p, 'a> Pass2<'x, 'c, 's, 'p, 'a> {
  /// The `sx` prop on a lowercase JSX element. Returns true when the caller must not walk on.
  pub(crate) fn sx_prop(&mut self, it: &JSXOpeningElement<'a>) -> bool {
    let tag = match &it.name {
      JSXElementName::Identifier(n) => Some(n.name.as_str()),
      JSXElementName::IdentifierReference(r) => Some(r.name.as_str()),
      _ => None,
    };
    // Babel: `name[0] === name[0].toLowerCase()`.
    if let Some(sx) = self.cx.opts.sx_prop_name.clone()
      && let Some(tag) = tag
      && tag.chars().next().is_some_and(|c| !c.is_uppercase())
    {
      for (attr_index, attr) in it.attributes.iter().enumerate() {
        let JSXAttributeItem::Attribute(a) = attr else {
          continue;
        };
        let JSXAttributeName::Identifier(an) = &a.name else {
          continue;
        };
        if an.name.as_str() != sx {
          continue;
        }
        let Some(JSXAttributeValue::ExpressionContainer(c)) = &a.value else {
          continue;
        };
        let Some(e) = c.expression.as_expression() else {
          continue;
        };
        // Babel adds the runtime binding before it knows whether props inlines.
        let ns = self.runtime_binding(a.span.start);
        let mut flat = vec![];
        flatten_arg(e, &mut flat);
        let text = match self.resolve_flat(flat) {
          Err(err) => {
            self.error = Some(err);
            return true;
          },
          Ok(Ok(args)) => {
            if args.iter().all(|a| matches!(a, Arg::Style(_))) {
              let styles = style_values(&args);
              match props_val("props", &styles) {
                // Babel keeps an empty result as a spread.
                Val::Obj(o) if o.is_empty() => "{...{}}".to_string(),
                Val::Obj(o) => jsx_attrs(&o),
                _ => String::new(),
              }
            } else {
              format!(
                "{{...{}}}",
                make_expression(&mut self.reads, self.cx.code, "props", &args)
              )
            }
          },
          Ok(Err(bail_index)) => {
            self.sx_prop_at_runtime(it, attr_index, a.span, c.span, e, &ns, bail_index);
            return true;
          },
        };
        self.cx.edits.replace(a.span, text);
        self.walk_other_attrs(it, attr_index);
        return true;
      }
    }
    false
  }

  /// An `sx` prop kept as a runtime `props()` call, spliced around the value so its edits apply.
  fn sx_prop_at_runtime(
    &mut self,
    it: &JSXOpeningElement<'a>,
    attr_index: usize,
    attr_span: Span,
    container: Span,
    e: &Expression<'a>,
    ns: &str,
    bail_index: Option<usize>,
  ) {
    // Babel compiles props() spreads in attribute order, so earlier attributes hoist first.
    for attr in &it.attributes[..attr_index] {
      self.visit_jsx_attribute_item(attr);
    }
    self.record_bailed_exprs(&[Some(e)], bail_index);
    // Comments between the braces and the value belong to the value in Babel, so they stay.
    let code = self.cx.code;
    let open = (container.start + 1) as usize;
    let close = (container.end - 1) as usize;
    let inner_start = open + (code[open..close].len() - code[open..close].trim_start().len());
    let inner_end = open + code[open..close].trim_end().len();
    // Keep a top-level comma expression as one argument to props().
    let (args_open, args_close) = if matches!(e, Expression::SequenceExpression(_)) {
      ("((", "))")
    } else {
      ("(", ")")
    };
    self.cx.edits.replace(
      Span::new(attr_span.start, inner_start as u32),
      format!("{{...{ns}.props{args_open}"),
    );
    // A line comment kept after the value would swallow the closing `)}`.
    let tail = &code[(e.span().end as usize).min(inner_end)..inner_end];
    let newline = if tail.contains("//") { "\n" } else { "" };
    self.cx.edits.replace(
      Span::new(inner_end as u32, attr_span.end),
      format!("{newline}{args_close}}}"),
    );
    self.in_bail += 1;
    self.visit_expression(e);
    self.in_bail -= 1;
    for attr in &it.attributes[attr_index + 1..] {
      self.visit_jsx_attribute_item(attr);
    }
  }

  /// Walks every attribute but the one at `skip` (the sx prop, already handled).
  fn walk_other_attrs(&mut self, it: &JSXOpeningElement<'a>, skip: usize) {
    for (i, attr) in it.attributes.iter().enumerate() {
      if i != skip {
        self.visit_jsx_attribute_item(attr);
      }
    }
  }

  /// `{...stylex.props(...)}` in JSX, turned into plain attributes. Returns true when handled.
  pub(crate) fn props_spread(&mut self, it: &JSXSpreadAttribute<'a>) -> bool {
    // Babel keeps no parenthesized nodes: `{...(stylex.props(x))}` is the same spread.
    let mut argument = &it.argument;
    while let Expression::ParenthesizedExpression(p) = argument {
      argument = &p.expression;
    }
    if let Expression::CallExpression(c) = argument
      && let Some(kind @ ("props" | "attrs")) = self.scope.api(&c.callee)
    {
      let kind = kind.to_string();
      match self.resolve_args(c) {
        Err(e) => self.error = Some(e),
        Ok(Ok(args)) if args.iter().all(|a| matches!(a, Arg::Style(_))) => {
          let styles = style_values(&args);
          if let Val::Obj(o) = props_val(&kind, &styles)
            && !o.is_empty()
          {
            self.cx.edits.replace(it.span, jsx_attrs(&o));
            return true;
          }
        },
        _ => {},
      }
    }
    false
  }

  /// Babel's `getStylexRuntimeBinding`. Reuses the namespace import in scope, else adds one.
  pub(crate) fn runtime_binding(&mut self, pos: u32) -> String {
    if let Some(n) = existing_runtime_ns(self.scope, self.cx.code.len(), pos) {
      return n;
    }
    if let Some(n) = self
      .cx
      .runtime_ns
      .iter()
      .find(|n| !self.scope.bindings.is_bound(n, pos))
    {
      return n.clone();
    }
    let existing = self.scope.imports.any_source.clone();
    let source = existing.unwrap_or_else(|| {
      self
        .cx
        .opts
        .import_sources
        .get(2)
        .or(self.cx.opts.import_sources.first())
        .map(|s| match s {
          ImportSource::Plain(p) => p.clone(),
          ImportSource::Named { from, .. } => from.clone(),
        })
        .unwrap_or_default()
    });
    let stmt = self.stmt_start;
    self.cx.atoms.sx_after_inject = self.cx.atoms.main_inject_starts.iter().any(|s| *s <= stmt);
    // The first sx prop may have reserved a name before pass 2. If a later
    // element shadows that name, Babel prepends another namespace import.
    let name = if self.cx.runtime_ns.is_empty()
      && let Some(n) = &self.scope.imports.sx_ns
      && !self.scope.bindings.is_bound(n, pos)
    {
      n.clone()
    } else {
      new_runtime_name(self.scope, self.cx, pos)
    };
    self.cx.header.insert_str(
      0,
      &format!("import * as {name} from {};\n", js_string(&source)),
    );
    self.cx.runtime_ns.push(name.clone());
    name
  }
}

fn jsx_attrs(o: &Obj) -> String {
  o.iter()
    .map(|(k, v)| format!("{k}={}", crate::emit::jsx_attr(&attr_text(v))))
    .collect::<Vec<_>>()
    .join(" ")
}

/// The name of the namespace import the first `sx` prop in `program` adds, when it adds one.
pub(crate) fn new_sx_namespace(
  scope: &Scope<'_, '_>,
  cx: &mut Cx<'_>,
  program: &Program<'_>,
) -> Option<String> {
  let sx = cx.opts.sx_prop_name.as_deref()?;
  let pos = first_sx_prop(program, sx)?;
  if existing_runtime_ns(scope, program.source_text.len(), pos).is_some() {
    return None;
  }
  Some(new_runtime_name(scope, cx, pos))
}

/// A StyleX namespace import that is the binding in scope at `pos`. `len`: the code's length.
fn existing_runtime_ns(scope: &Scope<'_, '_>, len: usize, pos: u32) -> Option<String> {
  // Babel: `path.scope.getBinding(name) === programBinding`.
  let imported_here = |name: &str| {
    scope.bindings.lookup(name, pos).is_some_and(|b| {
      matches!(
        b.kind,
        BindKind::ImportNamespace | BindKind::ImportDefault | BindKind::ImportNamed
      ) || (b.scope.0 == 0 && b.scope.1 as usize >= len)
    })
  };
  scope.imports.ns.iter().find(|n| imported_here(n)).cloned()
}

fn new_runtime_name(scope: &Scope<'_, '_>, cx: &mut Cx<'_>, pos: u32) -> String {
  if scope.imports.any_source.is_some() || scope.bindings.is_bound("stylex", pos) {
    cx.uid(scope, "stylex")
  } else {
    "stylex".to_string()
  }
}

/// Whether `text` may hold a JSX attribute `name`. A shortcut around the tree walk below.
fn may_name_attribute(text: &str, name: &str) -> bool {
  if name.is_empty() {
    return text.contains(name);
  }
  let name_char = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'-' | b':');
  let b = text.as_bytes();
  memchr::memmem::find_iter(b, name.as_bytes()).any(|i| {
    !(i > 0 && name_char(b[i - 1])) && !b.get(i + name.len()).is_some_and(|&c| name_char(c))
  })
}

/// The first lowercase JSX element with an `sx` expression attribute, in Babel's order.
fn first_sx_prop(program: &Program<'_>, sx: &str) -> Option<u32> {
  struct Find<'s> {
    sx: &'s str,
    at: Option<u32>,
  }
  impl<'a> Visit<'a> for Find<'_> {
    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
      if self.at.is_some() {
        return;
      }
      let tag = match &it.name {
        JSXElementName::Identifier(n) => Some(n.name.as_str()),
        JSXElementName::IdentifierReference(r) => Some(r.name.as_str()),
        _ => None,
      };
      let has_sx = it.attributes.iter().any(|attr| {
        matches!(attr, JSXAttributeItem::Attribute(a)
          if matches!(&a.name, JSXAttributeName::Identifier(n) if n.name.as_str() == self.sx)
            && matches!(&a.value, Some(JSXAttributeValue::ExpressionContainer(c)) if c.expression.as_expression().is_some()))
      });
      if has_sx && tag.is_some_and(|t| t.chars().next().is_some_and(|c| !c.is_uppercase())) {
        self.at = Some(it.span.start);
      }
      walk::walk_jsx_opening_element(self, it);
    }
  }
  if !may_name_attribute(program.source_text, sx) {
    return None;
  }
  let mut f = Find { sx, at: None };
  f.visit_program(program);
  f.at
}
