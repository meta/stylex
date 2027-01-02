//! `props`, `attrs`, legacy `stylex()` and the `sx` prop.

use crate::fx::{HashMap, HashSet};

use crate::fx::IndexMap;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use crate::diagnostics::Res;
use crate::emit::{Keep, StyleVar};
use crate::eval::{Eval, Scope};
use crate::imports::BindKind;
use crate::options::{ImportSource, Opts};
use crate::transform::{Cx, Pass2};
use crate::value::{Obj, Val, js_string, to_js};
use stylex_css::utils::number::to_js_string;

/// A folded props() value as a JSX attribute. Babel stringifies non-strings (`[object Object]`).
fn attr_text(v: &Val) -> String {
  match v {
    Val::Str(s) => s.clone(),
    _ => "[object Object]".to_string(),
  }
}

pub(crate) enum Arg {
  Style(Option<Val>),
  Cond(String, Option<Val>, Option<Val>),
}

enum FlatArg<'b, 'a> {
  Expr(&'b Expression<'a>),
  StyleValues(&'b Obj),
  Bail,
}

/// A props/attrs import can be shadowed by a local binding.
fn is_props_call(scope: &Scope, callee: &Expression<'_>) -> bool {
  let callee = callee.without_parentheses();
  let receiver = callee.as_member_expression().map_or(callee, |m| m.object());
  matches!(scope.imports.api(callee), Some("props" | "attrs"))
    && receiver
      .get_identifier_reference()
      .and_then(|id| scope.bindings.lookup(id.name.as_str(), id.span.start))
      .is_some_and(|b| b.scope == (0, u32::MAX) && !b.violated && !b.mutated)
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
              format!("{{...{}}}", make_expression("props", &args))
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
      && let Some(kind @ ("props" | "attrs")) = self.scope.imports.api(&c.callee)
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

  /// Keeps an empty call's inner comments in its folded object (`props(/* a */)` is `{/* a */}`).
  fn keep_inner_comments(&self, c: &CallExpression<'a>, text: String) -> String {
    if !c.arguments.is_empty() || text.split_whitespace().collect::<String>() != "({})" {
      return text;
    }
    let from = c
      .type_arguments
      .as_ref()
      .map_or(c.callee.span().end, |t| t.span.end) as usize;
    let end = c.span.end as usize - 1;
    let Some(open) = self.cx.code[from..end].find('(') else {
      return text;
    };
    let inner = &self.cx.code[from + open + 1..end];
    if inner.contains("/*") || inner.contains("//") {
      format!("({{{inner}}})")
    } else {
      text
    }
  }

  /// `props`, `attrs` and legacy `stylex()` calls. Returns true when handled.
  pub(crate) fn props_call(&mut self, c: &CallExpression<'a>) -> bool {
    if let Some(kind @ ("props" | "attrs" | "default")) = self.scope.imports.api(&c.callee) {
      let merge = kind == "default";
      if merge && !matches!(c.callee.without_parentheses(), Expression::Identifier(_)) {
        return false;
      }
      let kind = kind.to_string();
      let resolved = if merge {
        self.resolve_merge_args(c)
      } else {
        self.resolve_args(c)
      };
      match resolved {
        Err(e) => self.error = Some(e),
        Ok(Ok(args)) => {
          let text = self.keep_inner_comments(c, make_expression(&kind, &args));
          self.cx.edits.replace(c.span, text);
          return true;
        },
        Ok(Err(bail_index)) => {
          self.record_bailed(c, bail_index);
          // Only `props`/`attrs` hoist `$$css` objects in their arguments.
          self.cx.atoms.bail_hoists.push(!merge);
          self.in_bail += 1;
          walk::walk_call_expression(self, c);
          self.in_bail -= 1;
          self.cx.atoms.bail_hoists.pop();
          return true;
        },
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

  pub(crate) fn text(&self, span: Span) -> &str {
    &self.cx.code[span.start as usize..span.end as usize]
  }

  /// The text of `span`, marked as source text the replacement reuses (`emit::reused_text`).
  fn reused(&self, span: Span) -> String {
    crate::emit::reused_text(self.cx.code, span.start as usize, span.end as usize)
  }

  /// `transformStyleXMerge`'s loop for legacy `stylex()`. No flattening. Stops at the first bail.
  pub(crate) fn resolve_merge_args(
    &mut self,
    c: &CallExpression<'a>,
  ) -> Res<Result<Vec<Arg>, Option<usize>>> {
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
              Some(Arg::Cond(self.reused(ce.test.span()), p, f))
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
              Some(Arg::Cond(self.reused(le.left.span()), r, None))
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
      Expression::Identifier(i) if i.name == "undefined" => return Some(None),
      _ => {},
    }
    let m = e.as_member_expression()?;
    let Expression::Identifier(o) = m.object() else {
      return None;
    };
    // Only declarator-init creates are in Babel's `styleMap`. Others are evaluated.
    if !self
      .style_vars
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
      Expression::Identifier(i) if i.name == "undefined" => return Ok(Some(None)),
      Expression::CallExpression(c)
        if self.scope.imports.api(&c.callee) != Some("defaultMarker") =>
      {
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
      && let Some(sv) = self.style_vars.get(o.name.as_str())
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
    let style = self.style_vars.get(name)?;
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

  pub(crate) fn resolve_args(
    &mut self,
    c: &CallExpression<'a>,
  ) -> Res<Result<Vec<Arg>, Option<usize>>> {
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

  /// Babel's bail-out bookkeeping. Which namespaces (and nulls) a bailed call still needs.
  pub(crate) fn record_bailed(&mut self, c: &CallExpression<'a>, bail_index: Option<usize>) {
    // A spread argument is traversed like any non-member argument.
    let exprs: Vec<(Option<&Expression<'a>>, bool)> = c
      .arguments
      .iter()
      .map(|a| match a {
        Argument::SpreadElement(s) => (Some(&s.argument), true),
        a => (a.as_expression(), false),
      })
      .collect();
    self.record_bailed_args(&exprs, bail_index);
  }

  pub(crate) fn record_bailed_exprs(
    &mut self,
    exprs: &[Option<&Expression<'a>>],
    bail_index: Option<usize>,
  ) {
    let args: Vec<(Option<&Expression<'a>>, bool)> = exprs.iter().map(|e| (*e, false)).collect();
    self.record_bailed_args(&args, bail_index);
  }

  /// Arguments with a flag for spreads, whose argument is always traversed.
  fn record_bailed_args(
    &mut self,
    exprs: &[(Option<&Expression<'a>>, bool)],
    bail_index: Option<usize>,
  ) {
    let mut non_null: Option<Vec<String>> = Some(vec![]);
    for (index, (e, spread)) in exprs.iter().copied().enumerate() {
      let Some(e) = e else { continue };
      let mut col = BailCollector {
        atoms: &self.cx.atoms,
        scope: self.scope,
        opts: self.cx.opts,
        style_vars: self.style_vars,
        keep: &mut self.keep,
        non_null: &mut non_null,
        past_bail: bail_index.is_some_and(|b| index > b),
      };
      // Babel handles a member argument directly and traverses any other argument.
      match e.without_parentheses().as_member_expression() {
        Some(m) if !spread => col.member(m),
        _ => col.visit_expression(e),
      }
    }
  }

  /// Babel's argument loop. A `||`/`??` argument overrides `bailOutIndex` and stops the loop.
  fn resolve_flat(&mut self, flat: Vec<FlatArg<'_, 'a>>) -> Res<Result<Vec<Arg>, Option<usize>>> {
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

  pub(crate) fn resolve_one(
    &mut self,
    e: &Expression<'a>,
    conditional: &mut usize,
  ) -> Res<Option<Arg>> {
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
        Arg::Cond(self.reused(ce.test.span()), p, f)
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
        Arg::Cond(self.reused(le.left.span()), r, None)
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
fn flatten_arg<'b, 'a>(e: &'b Expression<'a>, out: &mut Vec<FlatArg<'b, 'a>>) {
  if let Expression::ArrayExpression(arr) = e.without_parentheses() {
    for el in &arr.elements {
      out.push(el.as_expression().map_or(FlatArg::Bail, FlatArg::Expr));
    }
  } else {
    out.push(FlatArg::Expr(e));
  }
}

/// `styleq` (the runtime `merge`). Returns the class name, inline style and debug string.
pub(crate) fn styleq(styles: &[&Obj]) -> (String, Option<Obj>, String) {
  let compiled =
    |s: &Obj| matches!(s.get("$$css"), Some(v) if !matches!(v, Val::Null | Val::Undefined));
  let mut debug = String::new();
  for style in styles.iter().rev() {
    if let Some(Val::Str(d)) = style.get("$$css") {
      debug = if debug.is_empty() {
        d.clone()
      } else {
        format!("{d}; {debug}")
      };
    }
  }
  let mut class_name = String::new();
  let mut inline: Option<Obj> = None;
  // One compiled object has unique keys and needs no set.
  let single = styles.len() <= 1 && styles.iter().all(|s| compiled(s));
  let mut defined: HashSet<&str> = if single {
    HashSet::default()
  } else {
    HashSet::with_capacity_and_hasher(styles.iter().map(|s| s.len()).sum(), Default::default())
  };
  for style in styles.iter().rev() {
    if !compiled(style) {
      let mut sub = Obj::default();
      for (prop, value) in style.iter() {
        if matches!(value, Val::Undefined) || !defined.insert(prop.as_str()) {
          continue;
        }
        if !matches!(value, Val::Null) {
          sub.insert(prop.clone(), value.clone());
        }
      }
      if !sub.is_empty() {
        inline = Some(match inline.take() {
          None => sub,
          Some(prev) => {
            sub.extend(prev);
            sub
          },
        });
      }
      continue;
    }
    let mut chunk = String::new();
    for (prop, value) in style.iter() {
      if prop == "$$css" {
        continue;
      }
      if matches!(value, Val::Str(_) | Val::Null)
        && (single || defined.insert(prop.as_str()))
        && let Val::Str(v) = value
      {
        if !chunk.is_empty() {
          chunk.push(' ');
        }
        chunk.push_str(v);
      }
    }
    if !chunk.is_empty() {
      class_name = if class_name.is_empty() {
        chunk
      } else {
        format!("{chunk} {class_name}")
      };
    }
  }
  // styleq does not dedupe class names: two keys can compile to the same class.
  (class_name, inline, debug)
}

pub(crate) fn flatten_styles<'v>(v: &'v Val, out: &mut Vec<&'v Obj>) {
  match v {
    Val::Obj(o) => out.push(o),
    Val::Arr(a) => a.iter().for_each(|x| flatten_styles(x, out)),
    _ => {},
  }
}

/// A folded result as Babel prints it (`convertObjectToAST`). Arrays become index-keyed objects.
fn as_object_literal(v: Val) -> Val {
  match v {
    Val::Arr(a) => Val::Obj(
      a.indexed()
        .map(|(i, e)| (i.to_string(), as_object_literal(e.clone())))
        .collect::<crate::value::Obj>()
        .into(),
    ),
    Val::Obj(o) => Val::Obj(
      o.iter()
        .map(|(k, e)| (k.clone(), as_object_literal(e.clone())))
        .collect::<crate::value::Obj>()
        .into(),
    ),
    v => v,
  }
}

pub(crate) fn props_val(kind: &str, styles: &[Option<&Val>]) -> Val {
  let mut s: Vec<&Obj> = vec![];
  for v in styles.iter().flatten() {
    flatten_styles(v, &mut s);
  }
  let (cn, inline, debug) = styleq(&s);
  match kind {
    "default" => Val::Str(cn),
    _ => {
      let mut o = Obj::default();
      if !cn.is_empty() {
        o.insert(
          if kind == "attrs" {
            "class".into()
          } else {
            "className".into()
          },
          Val::Str(cn),
        );
      }
      if let Some(style) = inline {
        // attrs() prints the inline style as `key:value;` text, kebab-casing non-custom properties.
        let v = if kind == "attrs" {
          let mut text = String::new();
          for (k, v) in style.iter() {
            if !text.is_empty() {
              text.push(';');
            }
            if k.starts_with("--") {
              text.push_str(k);
            } else {
              for ch in k.chars() {
                if ch.is_ascii_uppercase() {
                  text.push('-');
                  text.push(ch.to_ascii_lowercase());
                } else {
                  text.push(ch);
                }
              }
            }
            text.push(':');
            text.push_str(&crate::value::js_str(v, &|a, _| a.to_string()));
          }
          Val::Str(text)
        } else {
          Val::Obj(style.into())
        };
        o.insert("style".into(), v);
      }
      if !debug.is_empty() {
        o.insert("data-style-src".into(), Val::Str(debug));
      }
      Val::Obj(o.into())
    },
  }
}

fn style_values(args: &[Arg]) -> Vec<Option<&Val>> {
  args
    .iter()
    .map(|a| match a {
      Arg::Style(s) => s.as_ref(),
      _ => None,
    })
    .collect()
}

/// A props result as JSX attributes: `className="x" style={...}`.
fn jsx_attrs(o: &Obj) -> String {
  o.iter()
    .map(|(k, v)| format!("{k}={}", crate::emit::jsx_attr(&attr_text(v))))
    .collect::<Vec<_>>()
    .join(" ")
}

pub(crate) fn make_expression(kind: &str, args: &[Arg]) -> String {
  let tests: Vec<&str> = args
    .iter()
    .filter_map(|a| {
      if let Arg::Cond(t, ..) = a {
        Some(t.as_str())
      } else {
        None
      }
    })
    .collect();
  let mut s = String::new();
  if tests.is_empty() {
    let styles = style_values(args);
    let v = as_object_literal(props_val(kind, &styles));
    s.push('(');
    to_js(&v, &mut s);
    s.push(')');
    return s;
  }
  let n = tests.len();
  s.push_str("({");
  for i in 0..(1u32 << n) {
    let perm: Vec<bool> = (0..n).map(|j| i & (1 << j) != 0).collect();
    let mut k = 0;
    let styles: Vec<Option<&Val>> = args
      .iter()
      .map(|a| match a {
        Arg::Style(s) => s.as_ref(),
        Arg::Cond(_, p, f) => {
          let r = if perm[k] { p.as_ref() } else { f.as_ref() };
          k += 1;
          r
        },
      })
      .collect();
    let key = perm.iter().fold(0u32, |acc, b| (acc << 1) | (*b as u32));
    if i > 0 {
      s.push(',');
    }
    s.push_str(&format!("\n{key}: "));
    to_js(&as_object_literal(props_val(kind, &styles)), &mut s);
  }
  s.push_str("\n})[");
  for (i, t) in tests.iter().enumerate() {
    if i > 0 {
      s.push_str(" | ");
    }
    s.push_str(&format!("!!({t}) << {}", n - i - 1));
  }
  s.push(']');
  s
}

pub(crate) struct BailCollector<'k, 's, 'p, 'a> {
  atoms: &'k crate::api::atoms::Atoms,
  scope: &'s Scope<'p, 'a>,
  opts: &'s Opts,
  style_vars: &'s IndexMap<String, StyleVar>,
  keep: &'k mut HashMap<String, Keep>,
  non_null: &'k mut Option<Vec<String>>,
  past_bail: bool,
}

impl<'k, 's, 'p, 'a> Visit<'a> for BailCollector<'k, 's, 'p, 'a> {
  // Babel compiles `defaultMarker()` before props() folds, so no member is left to evaluate.
  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    if it.arguments.is_empty() && self.scope.imports.api(&it.callee) == Some("defaultMarker") {
      return;
    }
    walk::walk_call_expression(self, it);
  }

  fn visit_member_expression(&mut self, it: &MemberExpression<'a>) {
    // Babel sees a static atom as an object literal, not a member expression.
    if self.is_static_atom(it) {
      return;
    }
    self.member(it);
    walk::walk_member_expression(self, it);
  }

  // Babel visits only the part of a chain before its first `?.` (`x.y` in `x.y?.()`).
  fn visit_chain_expression(&mut self, it: &ChainExpression<'a>) {
    // Whether a link is an optional one in Babel's AST: it or a link below it has `?.`.
    fn in_chain(e: &Expression<'_>) -> bool {
      match e {
        Expression::StaticMemberExpression(m) => m.optional || in_chain(&m.object),
        Expression::ComputedMemberExpression(m) => m.optional || in_chain(&m.object),
        Expression::PrivateFieldExpression(m) => m.optional || in_chain(&m.object),
        Expression::CallExpression(c) => c.optional || in_chain(&c.callee),
        _ => false,
      }
    }
    fn walk_link<'a>(c: &mut BailCollector<'_, '_, '_, 'a>, e: &Expression<'a>) {
      if !in_chain(e) {
        c.visit_expression(e);
        return;
      }
      match e {
        Expression::StaticMemberExpression(m) => walk_link(c, &m.object),
        Expression::ComputedMemberExpression(m) => {
          walk_link(c, &m.object);
          c.visit_expression(&m.expression);
        },
        Expression::PrivateFieldExpression(m) => walk_link(c, &m.object),
        Expression::CallExpression(call) => {
          walk_link(c, &call.callee);
          for a in &call.arguments {
            c.visit_argument(a);
          }
        },
        e => c.visit_expression(e),
      }
    }
    match &it.expression {
      ChainElement::CallExpression(call) => {
        walk_link(self, &call.callee);
        for a in &call.arguments {
          self.visit_argument(a);
        }
      },
      ChainElement::TSNonNullExpression(t) => self.visit_expression(&t.expression),
      e => {
        if let Some(m) = e.as_member_expression() {
          walk_link(self, m.object());
          if let MemberExpression::ComputedMemberExpression(cm) = m {
            self.visit_expression(&cm.expression);
          }
        }
      },
    }
  }
}

impl<'k, 's, 'p, 'a> BailCollector<'k, 's, 'p, 'a> {
  fn is_static_atom(&self, it: &MemberExpression<'a>) -> bool {
    !self.atoms.statics.is_empty()
      && self
        .atoms
        .statics
        .contains_key(&(it.span().start, it.span().end))
  }

  /// Babel's bail-out `MemberExpression` handler for one member expression.
  fn member(&mut self, it: &MemberExpression<'a>) {
    if self.is_static_atom(it) {
      return;
    }
    let obj = match it.object() {
      Expression::Identifier(o) if self.style_vars.contains_key(o.name.as_str()) => {
        Some(o.name.to_string())
      },
      _ => None,
    };
    let prop = match it {
      MemberExpression::StaticMemberExpression(m) => Some(m.property.name.to_string()),
      MemberExpression::ComputedMemberExpression(m) => match &m.expression {
        Expression::StringLiteral(s) => s.value.as_str().map(String::from),
        Expression::NumericLiteral(n) => Some(to_js_string(n.value)),
        _ => None,
      },
      _ => None,
    };
    if self.past_bail {
      *self.non_null = None;
    }
    // A computed key Babel's evaluate resolves, used only for the dynamic namespace check below.
    let evaluated_key = match it {
      MemberExpression::ComputedMemberExpression(m) if prop.is_none() && obj.is_some() => {
        let mut ev = Eval::new(self.scope, self.opts);
        ev.disable_imports = true;
        match ev.eval(&m.expression) {
          Ok(Some(Val::Str(s))) => Some(s),
          Ok(Some(Val::Num(n))) => Some(to_js_string(n)),
          _ => None,
        }
      },
      _ => None,
    };
    // Babel cannot evaluate a dynamic namespace or a styles object read before its declaration.
    if let Some(o) = &obj
      && let Some(sv) = self.style_vars.get(o.as_str())
      && (it.span().start < sv.call.end
        || prop
          .as_ref()
          .or(evaluated_key.as_ref())
          .is_some_and(|p| sv.created.dyn_text.contains_key(p.as_str())))
    {
      *self.non_null = None;
    }
    if let Expression::Identifier(o) = it.object()
      && self
        .scope
        .consts
        .get(o.name.as_str())
        .is_some_and(|init| o.span.start < init.span().end)
    {
      *self.non_null = None;
    }
    let style_nn: Option<Vec<String>> = match self.non_null.as_mut() {
      None => None,
      Some(nn) => {
        let mut ev = Eval::new(self.scope, self.opts);
        ev.disable_imports = true;
        // Babel adds `Object.keys(value)` for any evaluated value that is not null or undefined.
        let keys: Option<Vec<String>> = match ev.eval_member(it) {
          Ok(Some(Val::Obj(o))) => Some(
            o.iter()
              .filter(|(_, v)| **v != Val::Null)
              .map(|(k, _)| k.clone())
              .collect(),
          ),
          Ok(Some(Val::Arr(a))) => Some(
            a.indexed()
              .filter(|(_, v)| **v != Val::Null)
              .map(|(i, _)| i.to_string())
              .collect(),
          ),
          Ok(Some(Val::Str(t))) => Some(
            (0..t.encode_utf16().count())
              .map(|i| i.to_string())
              .collect(),
          ),
          Ok(Some(Val::Bool(_) | Val::Num(_) | Val::JsFn(_) | Val::Closure(..))) => Some(vec![]),
          _ => None,
        };
        match keys {
          Some(keys) => {
            let before = nn.clone();
            nn.extend(keys);
            Some(before)
          },
          None => {
            *self.non_null = None;
            None
          },
        }
      },
    };
    if let Some(obj) = obj {
      let k = self.keep.entry(obj).or_default();
      match prop {
        Some(p) => k.add(p, style_nn.map(|v| v.into_iter().collect())),
        None => k.all = true,
      }
    }
  }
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
