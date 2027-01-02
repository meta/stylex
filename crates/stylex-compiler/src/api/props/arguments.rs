//! Resolve and flatten props arguments, including eligible Object.values spreads.

use super::*;

fn is_props_call(scope: &Scope, callee: &Expression<'_>) -> bool {
  matches!(scope.api(callee), Some("props" | "attrs"))
}

fn values_argument<'b, 'a>(
  scope: &Scope,
  spread: &'b Expression<'a>,
) -> Option<&'b IdentifierReference<'a>> {
  let Expression::CallExpression(c) = spread.without_parentheses() else {
    return None;
  };
  if !c.callee.is_specific_member_access("Object", "values")
    || scope.bindings.is_bound("Object", c.span.start)
  {
    return None;
  }
  let [arg] = c.arguments.as_slice() else {
    return None;
  };
  arg.as_expression()?.get_identifier_reference()
}

/// Only fold spreads of local styles used exclusively as props/attrs arguments.
/// An alias or a call elsewhere can mutate the styles, even after the first use in source order.
pub(crate) fn spread_candidates<'s>(
  program: &Program<'_>,
  scope: &Scope,
  styles: &'s IndexMap<String, StyleVar>,
  type_refs: &[String],
) -> HashSet<&'s str> {
  if styles.is_empty()
    || !program.source_text.contains("...")
    || !program.source_text.contains("values")
  {
    return HashSet::default();
  }
  struct Uses<'s, 'c, 'p, 'a> {
    scope: &'c Scope<'p, 'a>,
    candidates: HashSet<&'s str>,
  }
  impl<'a> Visit<'a> for Uses<'_, '_, '_, '_> {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
      let name = id.name.as_str();
      if self.candidates.contains(name)
        && self
          .scope
          .bindings
          .lookup(name, id.span.start)
          .is_some_and(|b| b.scope == (0, u32::MAX))
      {
        self.candidates.remove(name);
      }
    }

    fn visit_call_expression(&mut self, c: &CallExpression<'a>) {
      if !is_props_call(self.scope, &c.callee) {
        return walk::walk_call_expression(self, c);
      }
      for arg in &c.arguments {
        // Skip only direct style reads. A nested call such as props(edit(s)) can leak s.
        match arg {
          Argument::SpreadElement(s) if values_argument(self.scope, &s.argument).is_some() => {
            continue;
          },
          _ if arg
            .as_expression()
            .and_then(|e| e.as_member_expression())
            .is_some_and(|m| {
              m.object().get_identifier_reference().is_some() && m.static_property_name().is_some()
            }) =>
          {
            continue;
          },
          _ => self.visit_argument(arg),
        }
      }
    }
  }
  let mut uses = Uses {
    scope,
    candidates: styles
      .iter()
      .filter(|(_, sv)| sv.named && !sv.exported && sv.created.dyn_text.is_empty())
      .map(|(name, _)| name.as_str())
      .collect(),
  };
  for name in type_refs {
    uses.candidates.remove(name.as_str());
  }
  uses.visit_program(program);
  uses.candidates
}

impl<'x, 'c, 's, 'p, 'a> Pass2<'x, 'c, 's, 'p, 'a> {
  /// `transformStyleXMerge`'s loop for legacy `stylex()`. No flattening. Stops at the first bail.
  pub(super) fn resolve_merge_args<'b>(
    &mut self,
    c: &'b CallExpression<'a>,
  ) -> Res<Result<Vec<Arg<'b, 'a>>, Option<usize>>> {
    let mut out = Vec::with_capacity(c.arguments.len());
    let mut conditional = 0;
    for (index, a) in c.arguments.iter().enumerate() {
      let Some(e) = a.as_expression() else {
        return Ok(Err(Some(index)));
      };
      let arg = match e.without_parentheses() {
        e @ (Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_)) => {
          self.merge_nullable(e).map(Arg::Style)
        },
        Expression::ConditionalExpression(ce) => {
          match (
            self.merge_nullable(&ce.consequent),
            self.merge_nullable(&ce.alternate),
          ) {
            (Some(p), Some(f)) => {
              conditional += 1;
              Some(Arg::Cond(&ce.test, p, f))
            },
            _ => None,
          }
        },
        Expression::LogicalExpression(le)
          if le.operator == oxc_syntax::operator::LogicalOperator::And =>
        {
          match (
            self.merge_nullable(&le.left),
            self.merge_nullable(&le.right),
          ) {
            (None, Some(r)) => {
              conditional += 1;
              Some(Arg::Cond(&le.left, r, None))
            },
            _ => None,
          }
        },
        _ => None,
      };
      match arg {
        Some(a) => out.push(a),
        None => return Ok(Err(Some(index))),
      }
      if conditional > 4 {
        return Ok(Err(None));
      }
    }
    if !self.cx.opts.inlined_conditional_merge && conditional > 0 {
      return Ok(Err(None));
    }
    Ok(Ok(out))
  }

  /// `parseNullableStyle`. Null, undefined, or a top-level `create` namespace. `None` is "other".
  fn merge_nullable(&self, e: &Expression<'a>) -> Option<Option<Val>> {
    let e = e.without_parentheses();
    match e {
      Expression::NullLiteral(_) => return Some(None),
      Expression::Identifier(i)
        if i.name == "undefined" && !self.scope.bindings.is_bound("undefined", i.span.start) =>
      {
        return Some(None);
      },
      _ => {},
    }
    let m = e.as_member_expression()?;
    let Expression::Identifier(o) = m.object() else {
      return None;
    };
    if !self.scope.bindings.is_top_level(o) {
      return None;
    }
    // Only declarator-init creates are in Babel's `styleMap`. Others are evaluated.
    if !self
      .reads
      .vars
      .get(o.name.as_str())
      .is_some_and(|sv| sv.named)
    {
      return None;
    }
    let prop = match m {
      MemberExpression::StaticMemberExpression(s) => s.property.name.to_string(),
      MemberExpression::ComputedMemberExpression(c) => match &c.expression {
        Expression::StringLiteral(s) => crate::eval::str_of(s.value),
        Expression::NumericLiteral(n) => to_js_string(n.value),
        _ => return None,
      },
      MemberExpression::PrivateFieldExpression(_) => return None,
    };
    match self
      .scope
      .values
      .get(o.name.as_str())?
      .as_obj()?
      .get(&prop)?
    {
      Val::Null | Val::Undefined => None,
      v => Some(Some(v.clone())),
    }
  }

  /// `parseNullableStyle`: `Ok(None)` means "other" (not statically known).
  pub(crate) fn nullable(&mut self, e: &Expression<'a>) -> Res<Option<Option<Val>>> {
    let e = e.without_parentheses();
    if let Some(v) = self.atom_value(e) {
      return Ok(Some(Some(v)));
    }
    match e {
      Expression::NullLiteral(_) => return Ok(Some(None)),
      Expression::Identifier(i)
        if i.name == "undefined" && !self.scope.bindings.is_bound("undefined", i.span.start) =>
      {
        return Ok(Some(None));
      },
      Expression::CallExpression(c) if self.scope.api(&c.callee) != Some("defaultMarker") => {
        return Ok(None);
      },
      _ => {},
    }
    // Babel reads `styles.ns` of a top-level create straight from `styleMap`.
    if let Some(v) = self.merge_nullable(e)
      && e.as_member_expression().is_some()
    {
      return Ok(Some(v));
    }
    // Through `evaluate`, a dynamic namespace is the compiled arrow, not a style object.
    if let Some(m) = e.as_member_expression()
      && let Expression::Identifier(o) = m.object().without_parentheses()
      && let Some(sv) = self.reads.vars.get(o.name.as_str())
      && !sv.named
      && m
        .static_property_name()
        .and_then(|p| p.as_str())
        .is_some_and(|p| sv.created.dyn_text.contains_key(p))
      && self
        .scope
        .bindings
        .lookup(o.name.as_str(), o.span.start)
        .is_some_and(|b| b.scope == (0, u32::MAX))
    {
      return Ok(None);
    }
    // `evaluate` deopts on a binding used before its declaration.
    if used_before_declaration(self.scope, e) {
      return Ok(None);
    }
    let mut ev = Eval::new(self.scope, self.cx.opts);
    ev.disable_imports = true;
    match ev.eval(e)? {
      Some(v @ (Val::Obj(_) | Val::Arr(_))) => Ok(Some(Some(v))),
      _ => Ok(None),
    }
  }

  /// Only spread the values of a statically compiled create(). Evaluating arbitrary
  /// iterables here could discard user code or treat a dynamic style as an object.
  fn spread_styles(&self, callee: &Expression<'a>, spread: &Expression<'a>) -> Option<&'s Obj> {
    let id = values_argument(self.scope, spread)?;
    let name = id.name.as_str();
    if !self.spreadable.contains(name) || !is_props_call(self.scope, callee) {
      return None;
    }
    let style = self.reads.vars.get(name)?;
    let binding = self.scope.bindings.lookup(name, id.span.start)?;
    if binding.scope != (0, u32::MAX)
      || binding.violated
      || binding.mutated
      || id.span.start < style.call.end
    {
      return None;
    }
    style.created.val.as_ref()?.as_obj()
  }

  pub(super) fn resolve_args<'b>(
    &mut self,
    c: &'b CallExpression<'a>,
  ) -> Res<Result<Vec<Arg<'b, 'a>>, Option<usize>>>
  where
    's: 'b,
  {
    let mut flat = Vec::with_capacity(c.arguments.len());
    for a in &c.arguments {
      if let Argument::SpreadElement(s) = a {
        flat.push(
          self
            .spread_styles(&c.callee, &s.argument)
            .map_or(FlatArg::Bail, FlatArg::StyleValues),
        );
        continue;
      }
      // Babel bails on `(s.root: any)`. Blanked types hide the cast, so check the source.
      let e = a.to_expression();
      if let Expression::ParenthesizedExpression(p) = e
        && self.flow_cast_after(p.expression.span().end)
      {
        flat.push(FlatArg::Bail);
        continue;
      }
      flatten_arg(e, &mut flat);
    }
    self.resolve_flat(flat)
  }

  /// Whether `e` is a Flow cast `(x: T)` under any parentheses.
  fn is_flow_cast(&self, mut e: &Expression<'a>) -> bool {
    while let Expression::ParenthesizedExpression(p) = e {
      if self.flow_cast_after(p.expression.span().end) {
        return true;
      }
      e = &p.expression;
    }
    false
  }

  /// Whether a Flow cast (`: T`) follows `end` in the original source.
  fn flow_cast_after(&self, end: u32) -> bool {
    let (text, at) = match self.cx.lowered {
      Some(segs) => (self.cx.original, crate::parse::to_original(segs, end)),
      None if self.cx.original.len() == self.cx.code.len() => (self.cx.original, end),
      None => (self.cx.code, end),
    };
    text
      .get(at as usize..)
      .unwrap_or("")
      .trim_start()
      .starts_with(':')
  }

  /// Babel's argument loop. A `||`/`??` argument overrides `bailOutIndex` and stops the loop.
  pub(super) fn resolve_flat<'b>(
    &mut self,
    flat: Vec<FlatArg<'b, 'a>>,
  ) -> Res<Result<Vec<Arg<'b, 'a>>, Option<usize>>> {
    let mut out = Vec::with_capacity(flat.len());
    let mut conditional = 0;
    let mut first_bail: Option<usize> = None;
    let mut too_many = false;
    for (index, e) in flat.into_iter().enumerate() {
      let e = match e {
        FlatArg::Expr(e) => e,
        FlatArg::StyleValues(styles) => {
          out.extend(styles.values().cloned().map(|v| Arg::Style(Some(v))));
          continue;
        },
        FlatArg::Bail => {
          first_bail.get_or_insert(index);
          continue;
        },
      };
      if let Expression::LogicalExpression(le) = e.without_parentheses()
        && le.operator != oxc_syntax::operator::LogicalOperator::And
      {
        first_bail = Some(index);
        break;
      }
      // Babel keeps resolving later arguments after a bail. Only their throws matter then.
      if first_bail.is_some() {
        let mut ignored = 0;
        self.resolve_one(e, &mut ignored)?;
        continue;
      }
      match self.resolve_one(e, &mut conditional)? {
        Some(a) => out.push(a),
        None => first_bail = Some(index),
      }
      if conditional > 4 {
        too_many = true;
      }
    }
    if let Some(i) = first_bail {
      return Ok(Err(Some(i)));
    }
    if too_many || (!self.cx.opts.inlined_conditional_merge && conditional > 0) {
      return Ok(Err(None));
    }
    Ok(Ok(out))
  }

  fn resolve_one<'b>(
    &mut self,
    e: &'b Expression<'a>,
    conditional: &mut usize,
  ) -> Res<Option<Arg<'b, 'a>>> {
    // A Flow cast argument is a TypeCastExpression for Babel, which it does not resolve.
    if self.is_flow_cast(e) {
      return Ok(None);
    }
    let inner = e.without_parentheses();
    Ok(Some(match inner {
      Expression::ConditionalExpression(ce) => {
        let (Some(p), Some(f)) = (
          self.nullable(&ce.consequent)?,
          self.nullable(&ce.alternate)?,
        ) else {
          return Ok(None);
        };
        *conditional += 1;
        Arg::Cond(&ce.test, p, f)
      },
      Expression::LogicalExpression(le) => {
        if le.operator != oxc_syntax::operator::LogicalOperator::And
          || self.nullable(&le.left)?.is_some()
        {
          return Ok(None);
        }
        let Some(r) = self.nullable(&le.right)? else {
          return Ok(None);
        };
        *conditional += 1;
        Arg::Cond(&le.left, r, None)
      },
      Expression::ObjectExpression(_)
      | Expression::Identifier(_)
      | Expression::StaticMemberExpression(_)
      | Expression::ComputedMemberExpression(_)
      | Expression::PrivateFieldExpression(_)
      | Expression::CallExpression(_) => match self.nullable(inner)? {
        Some(s) => Arg::Style(s),
        None => return Ok(None),
      },
      _ => return Ok(None),
    }))
  }
}

/// Whether `e` reads a top-level constant before its declaration (`USED_BEFORE_DECLARATION`).
pub(crate) fn used_before_declaration(scope: &Scope, e: &Expression) -> bool {
  struct V<'s, 'p, 'a> {
    scope: &'s Scope<'p, 'a>,
    hit: bool,
  }
  impl<'s, 'p, 'a, 'b> Visit<'b> for V<'s, 'p, 'a> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'b>) {
      if let Some(init) = self.scope.consts.get(it.name.as_str())
        && self.scope.bindings.is_top_level(it)
        && it.span.start < init.span().end
      {
        self.hit = true;
      }
    }
    fn visit_function(&mut self, _: &Function<'b>, _: oxc_syntax::scope::ScopeFlags) {}
    fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'b>) {}
  }
  if scope.consts.is_empty() {
    return false;
  }
  let mut v = V { scope, hit: false };
  v.visit_expression(e);
  v.hit
}

/// Babel flattens array arguments one level deep (`argPath.get('elements')`).
pub(super) fn flatten_arg<'b, 'a>(e: &'b Expression<'a>, out: &mut Vec<FlatArg<'b, 'a>>) {
  if let Expression::ArrayExpression(arr) = e.without_parentheses() {
    for el in &arr.elements {
      out.push(el.as_expression().map_or(FlatArg::Bail, FlatArg::Expr));
    }
  } else {
    out.push(FlatArg::Expr(e));
  }
}
