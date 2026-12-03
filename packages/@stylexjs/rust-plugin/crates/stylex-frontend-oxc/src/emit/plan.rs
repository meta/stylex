//! Planning the text edits of one rewrite (the root crate's
//! `source_typed.rs` `TypedPlanner::expr` and its JSX, template and call
//! helpers), on oxc nodes: the edits rewrite as little of the authored text
//! as the old and new nodes allow, and print what changed.

use std::ops::Range;

use anyhow::{Context, Result, bail};
use oxc_allocator::{Allocator, CloneIn};
use oxc_ast::ast::*;
use oxc_span::{GetSpan, Span};

use super::TextEdit;
use super::reuse::{self, New, Old};
use super::same::{self, same_expr, same_jsx_attr};
use crate::print_oxc::{self, PrintOptions, is_dummy};

pub(crate) struct Planner<'s, 'a> {
  pub(crate) source: &'s str,
  pub(crate) comments: &'s [Range<usize>],
  pub(crate) allocator: &'a Allocator,
  /// The authored ranges whose text was printed rather than kept: each
  /// replaced region less the subtrees copied into it.
  pub(crate) regenerated: std::cell::RefCell<Vec<Range<usize>>>,
  /// [`super::EmitOptions::gaps`].
  pub(crate) gaps: Option<&'s [Range<u32>]>,
}

fn range(span: Span) -> Range<usize> {
  span.start as usize..span.end as usize
}

/// `region` less the `reused` ranges copied into it, as sorted ranges.
fn printed_parts(region: &Range<usize>, reused: &[Range<usize>]) -> Vec<Range<usize>> {
  let mut kept: Vec<Range<usize>> = reused
    .iter()
    .filter(|r| r.start < region.end && region.start < r.end)
    .cloned()
    .collect();
  kept.sort_unstable_by_key(|r| (r.start, r.end));
  let mut parts = Vec::new();
  let mut at = region.start;
  for r in kept {
    if r.start > at {
      parts.push(at..r.start);
    }
    at = at.max(r.end);
  }
  if at < region.end {
    parts.push(at..region.end);
  }
  parts
}

/// `keyword_operands`: a retained `(…)`, `yield …` or `await …` around an
/// operand that is generated or the same authored node.
fn keyword_operands<'b, 'a>(
  before: &'b Expression<'a>,
  after: &'b Expression<'a>,
) -> Option<(&'b Expression<'a>, &'b Expression<'a>)> {
  let pair = match (before, after) {
    (Expression::ParenthesizedExpression(old), Expression::ParenthesizedExpression(new))
      if !is_dummy(old.span) && old.span == new.span =>
    {
      return keyword_operands(&old.expression, &new.expression);
    },
    (Expression::YieldExpression(old), Expression::YieldExpression(new))
      if !is_dummy(old.span) && old.span == new.span && old.delegate == new.delegate =>
    {
      (old.argument.as_ref()?, new.argument.as_ref()?)
    },
    (Expression::AwaitExpression(old), Expression::AwaitExpression(new))
      if !is_dummy(old.span) && old.span == new.span =>
    {
      (&old.argument, &new.argument)
    },
    _ => return None,
  };
  (is_dummy(pair.1.span())
    || pair.0.span() == pair.1.span()
      && std::mem::discriminant(pair.0) == std::mem::discriminant(pair.1))
  .then_some(pair)
}

fn same_type_args(
  a: Option<&TSTypeParameterInstantiation<'_>>,
  b: Option<&TSTypeParameterInstantiation<'_>>,
) -> bool {
  same::same_opt(a, b, |a, b| {
    a.params.len() == b.params.len()
      && a
        .params
        .iter()
        .zip(&b.params)
        .all(|(a, b)| same::same_type(a, b))
      && a.span == b.span
  })
}

fn same_argument(a: &Argument<'_>, b: &Argument<'_>) -> bool {
  match (a, b) {
    (Argument::SpreadElement(a), Argument::SpreadElement(b)) => {
      a.span == b.span && same_expr(&a.argument, &b.argument)
    },
    (Argument::SpreadElement(_), _) | (_, Argument::SpreadElement(_)) => false,
    _ => same_expr(a.to_expression(), b.to_expression()),
  }
}

fn spread(a: &Argument<'_>) -> bool {
  matches!(a, Argument::SpreadElement(_))
}

fn argument_expr<'b, 'a>(a: &'b Argument<'a>) -> &'b Expression<'a> {
  match a {
    Argument::SpreadElement(s) => &s.argument,
    _ => a.to_expression(),
  }
}

fn same_key(a: &PropertyKey<'_>, b: &PropertyKey<'_>) -> bool {
  use oxc_span::ContentEq;
  a.content_eq(b) && same::key_spans(a) == same::key_spans(b)
}

/// Whether `text` holds only whitespace and comments.
pub(crate) fn is_trivia(text: &str) -> bool {
  let mut rest = text.trim_start();
  while !rest.is_empty() {
    if let Some(line) = rest.strip_prefix("//") {
      rest = line.find('\n').map_or("", |end| &line[end..]).trim_start();
    } else if let Some(block) = rest.strip_prefix("/*") {
      match block.find("*/") {
        Some(end) => rest = block[end + 2..].trim_start(),
        None => return false,
      }
    } else {
      return false;
    }
  }
  true
}

/// `retain_comments`: keeps comments inside `range` that `reused` does not
/// already carry, in their original order, ahead of `text`.
pub(crate) fn retain_comments(
  source: &str,
  comments: &[Range<usize>],
  range: &Range<usize>,
  reused: &[Range<usize>],
  text: String,
) -> Result<String> {
  let contained: Vec<_> = comments
    .iter()
    .filter(|c| range.start <= c.start && c.end <= range.end)
    .collect();
  let orphaned: Vec<_> = contained
    .iter()
    .filter(|c| !reused.iter().any(|r| r.start <= c.start && c.end <= r.end))
    .copied()
    .collect();
  let mut order: Vec<_> = orphaned.iter().map(|r| r.start).collect();
  for r in reused {
    order.extend(
      contained
        .iter()
        .filter(|c| r.start <= c.start && c.end <= r.end)
        .map(|c| c.start),
    );
  }
  if order != contained.iter().map(|c| c.start).collect::<Vec<_>>() {
    bail!("cannot preserve the relative order of comments inside this AST replacement");
  }
  let mut output = String::new();
  for comment in orphaned {
    output.push_str(&source[comment.clone()]);
    output.push('\n');
  }
  output.push_str(&text);
  Ok(output)
}

/// `retain_expression_comments`: a retained comment goes inside the
/// expression (parenthesized), never after `return`/`throw`.
pub(crate) fn retain_expression_comments(
  source: &str,
  comments: &[Range<usize>],
  range: &Range<usize>,
  reused: &[Range<usize>],
  text: String,
) -> Result<String> {
  let has_orphan = comments.iter().any(|c| {
    range.start <= c.start
      && c.end <= range.end
      && !reused.iter().any(|r| r.start <= c.start && c.end <= r.end)
  });
  let text = retain_comments(source, comments, range, reused, text)?;
  Ok(if has_orphan {
    format!("({text})")
  } else {
    text
  })
}

impl<'s, 'a> Planner<'s, 'a> {
  fn options<'r>(&self, reuse: Option<&'r print_oxc::Reuse>) -> PrintOptions<'r>
  where
    's: 'r,
  {
    PrintOptions {
      source: Some(self.source),
      reuse,
      comments: Some(self.comments),
      gaps: self.gaps,
    }
  }

  fn has_comments(&self, span: Span) -> bool {
    let r = range(span);
    !is_dummy(span)
      && self
        .comments
        .iter()
        .any(|c| r.start <= c.start && c.end <= r.end)
  }

  fn retain(&self, range: &Range<usize>, text: String) -> Result<String> {
    retain_comments(self.source, self.comments, range, &[], text)
  }

  /// `emit_node` for a generated expression: prepared and printed, no reuse.
  pub(crate) fn emit_expression(&self, e: &Expression<'a>) -> Result<String> {
    let mut copy = e.clone_in(self.allocator);
    print_oxc::prepare_generated_expression(self.allocator, &mut copy);
    self.record_authored(|v| oxc_ast_visit::Visit::visit_expression(v, &copy));
    print_oxc::print_expression_with(&copy, self.options(None))
  }

  /// Records as regenerated what a printed node wrote from the AST in each
  /// authored subtree: its range less its copied descendants. One authored
  /// range can appear twice in a printed node (the transform copies code), and
  /// one copy being copied says nothing of the other.
  fn record_printed(&self, reuse: &print_oxc::Reuse, walk: impl FnOnce(&mut PrintedParts<'_>)) {
    let mut parts = PrintedParts {
      reuse,
      frames: Vec::new(),
      out: Vec::new(),
    };
    walk(&mut parts);
    // The gaps the printer copied are copied in every print of their block.
    let gaps = reuse.gaps_written();
    let out = parts.out.iter().flat_map(|part| printed_parts(part, &gaps));
    self.regenerated.borrow_mut().extend(out);
  }

  /// Records as regenerated the authored subtrees a generated node prints from
  /// the AST (a copy of authored code made by the transform), so the Flow
  /// check sees the syntax they drop.
  fn record_authored(&self, walk: impl FnOnce(&mut AuthoredSpans)) {
    let mut spans = AuthoredSpans(Vec::new());
    walk(&mut spans);
    self
      .regenerated
      .borrow_mut()
      .extend(spans.0.into_iter().map(range));
  }

  /// `emit_node` for a generated statement.
  pub(crate) fn emit_statement(&self, s: &Statement<'a>) -> Result<String> {
    let mut copy = s.clone_in(self.allocator);
    print_oxc::prepare_generated_statement(self.allocator, &mut copy);
    self.record_authored(|v| oxc_ast_visit::Visit::visit_statement(v, &copy));
    print_oxc::print_statement_with(&copy, self.options(None))
  }

  /// `emit_region_from_source_cached` for an expression.
  fn region_expr(
    &self,
    old: Old<'_, 'a>,
    new: &Expression<'a>,
  ) -> Result<(String, Vec<Range<usize>>)> {
    // Planned on the copy that is printed: reuse is keyed by node address.
    // The copy keeps the identifiers' context cells.
    let mut copy = new.clone_in_with_semantic_ids(self.allocator);
    let planned = reuse::plan(self.source, self.comments, old, New::Expr(&copy));
    print_oxc::prepare_generated_expression_with(self.allocator, &mut copy, &planned.reuse);
    let code = print_oxc::print_expression_with(&copy, self.options(Some(&planned.reuse)))?;
    self.record_printed(&planned.reuse, |v| oxc_ast_visit::Visit::visit_expression(v, &copy));
    // Only what the printer wrote was copied; a planned entry it never
    // reached was printed from the AST.
    Ok((code, planned.reuse.written()))
  }

  /// `emit_region_from_source_cached` for a JSX attribute.
  fn region_attr(
    &self,
    old: Old<'_, 'a>,
    new: &JSXAttributeItem<'a>,
  ) -> Result<(String, Vec<Range<usize>>)> {
    let mut copy = new.clone_in_with_semantic_ids(self.allocator);
    let planned = reuse::plan(self.source, self.comments, old, New::Attr(&copy));
    print_oxc::prepare_generated_jsx_attribute_item_with(self.allocator, &mut copy, &planned.reuse);
    let code = print_oxc::print_jsx_attribute_item_with(&copy, self.options(Some(&planned.reuse)))?;
    self.record_printed(&planned.reuse, |v| {
      oxc_ast_visit::Visit::visit_jsx_attribute_item(v, &copy);
    });
    Ok((code, planned.reuse.written()))
  }

  pub(crate) fn expr(
    &mut self,
    before: &Expression<'a>,
    after: &Expression<'a>,
  ) -> Result<Vec<TextEdit>> {
    use Expression as E;
    if same_expr(before, after) {
      return Ok(Vec::new());
    }
    if let Some((old, new)) = keyword_operands(before, after) {
      return self.expr(old, new);
    }
    match (before, after) {
      // A Flow `match`: its case arrows stand for the authored patterns, so
      // only the argument and the case bodies are planned, never an arrow.
      (E::CallExpression(old), E::CallExpression(new))
        if is_match_call(old) && is_match_call(new) && old.span == new.span =>
      {
        self.match_call(old, new)
      },
      (E::ArrowFunctionExpression(old), E::ArrowFunctionExpression(new))
        if !is_dummy(old.span)
          && self.has_comments(old.span)
          && same::same_arrow_header(old, new) =>
      {
        match (&old.body, &new.body) {
          (ArrowFunctionBody::FunctionBody(ob), ArrowFunctionBody::FunctionBody(nb))
            if ob.span == nb.span =>
          {
            self.body_or_whole(ob, nb, before, after)
          },
          (ArrowFunctionBody::FunctionBody(_), _) | (_, ArrowFunctionBody::FunctionBody(_)) => {
            self.legacy_expr(before, after)
          },
          (o, n) => self.expr(o.to_expression(), n.to_expression()),
        }
      },
      (E::FunctionExpression(old), E::FunctionExpression(new))
        if self.has_comments(old.span)
          && same::same_opt(old.id.as_ref(), new.id.as_ref(), |a, b| {
            a.name == b.name && a.span == b.span
          }) =>
      {
        // `function_body`: the header must stay; the body is planned by
        // statement.
        if !same::same_function_header(old, new) {
          bail!("source preserving emission cannot rewrite an unsupported function header");
        }
        match (&old.body, &new.body) {
          (Some(ob), Some(nb)) if ob.span == nb.span => self.body_or_whole(ob, nb, before, after),
          (None, None) => Ok(Vec::new()),
          _ => bail!(
            "source preserving emission cannot replace a function body without a retained source container"
          ),
        }
      },
      (E::JSXElement(old), E::JSXElement(new)) => self.jsx_element(old, new),
      (E::JSXFragment(old), E::JSXFragment(new))
        if old.opening_fragment.span == new.opening_fragment.span
          && old.closing_fragment.span == new.closing_fragment.span =>
      {
        self.jsx_children(&old.children, &new.children)
      },
      (E::TemplateLiteral(old), E::TemplateLiteral(new)) => self.template(old, new),
      (E::TaggedTemplateExpression(old), E::TaggedTemplateExpression(new))
        if same_expr(&old.tag, &new.tag)
          && same_type_args(old.type_arguments.as_deref(), new.type_arguments.as_deref()) =>
      {
        self.template(&old.quasi, &new.quasi)
      },
      (E::CallExpression(old), E::CallExpression(new))
        if same_expr(&old.callee, &new.callee)
          && same_type_args(old.type_arguments.as_deref(), new.type_arguments.as_deref())
          && old.arguments.len() == new.arguments.len()
          && old
            .arguments
            .iter()
            .zip(&new.arguments)
            .all(|(o, n)| spread(o) == spread(n)) =>
      {
        // Rewrites only the arguments, keeping separators and comments.
        let mut edits = Vec::new();
        for (o, n) in old.arguments.iter().zip(&new.arguments) {
          edits.extend(self.expr(argument_expr(o), argument_expr(n))?);
        }
        Ok(edits)
      },
      (E::CallExpression(old), E::CallExpression(new))
        if same_expr(&old.callee, &new.callee)
          && same_type_args(old.type_arguments.as_deref(), new.type_arguments.as_deref())
          && new.arguments.len() > old.arguments.len()
          && old
            .arguments
            .iter()
            .zip(&new.arguments)
            .all(|(o, n)| same_argument(o, n)) =>
      {
        self.append_arguments(old.span, &old.arguments, &new.arguments)
      },
      (E::ChainExpression(old_chain), E::ChainExpression(new_chain)) => {
        match (&old_chain.expression, &new_chain.expression) {
          (ChainElement::CallExpression(old), ChainElement::CallExpression(new))
            if old.optional == new.optional
              && same_expr(&old.callee, &new.callee)
              && same_type_args(old.type_arguments.as_deref(), new.type_arguments.as_deref())
              && new.arguments.len() > old.arguments.len()
              && old
                .arguments
                .iter()
                .zip(&new.arguments)
                .all(|(o, n)| same_argument(o, n)) =>
          {
            self.append_arguments(old.span, &old.arguments, &new.arguments)
          },
          _ => self.legacy_expr(before, after),
        }
      },
      (E::ArrayExpression(old), E::ArrayExpression(new))
        if old.elements.len() == new.elements.len() =>
      {
        let mut edits = Vec::new();
        for (o, n) in old.elements.iter().zip(&new.elements) {
          match (o, n) {
            (ArrayExpressionElement::Elision(_), ArrayExpressionElement::Elision(_)) => {},
            (
              ArrayExpressionElement::SpreadElement(o),
              ArrayExpressionElement::SpreadElement(n),
            ) => edits.extend(self.expr(&o.argument, &n.argument)?),
            (ArrayExpressionElement::Elision(_) | ArrayExpressionElement::SpreadElement(_), _)
            | (_, ArrayExpressionElement::Elision(_) | ArrayExpressionElement::SpreadElement(_)) =>
            {
              return self.legacy_expr(before, after);
            },
            _ => edits.extend(self.expr(o.to_expression(), n.to_expression())?),
          }
        }
        Ok(edits)
      },
      (E::ParenthesizedExpression(old), E::ParenthesizedExpression(new)) => {
        self.expr(&old.expression, &new.expression)
      },
      (E::TSAsExpression(old), E::TSAsExpression(new))
        if same::same_type(&old.type_annotation, &new.type_annotation) =>
      {
        self.expr(&old.expression, &new.expression)
      },
      (E::TSSatisfiesExpression(old), E::TSSatisfiesExpression(new))
        if same::same_type(&old.type_annotation, &new.type_annotation) =>
      {
        self.expr(&old.expression, &new.expression)
      },
      (E::TSNonNullExpression(old), E::TSNonNullExpression(new)) => {
        self.expr(&old.expression, &new.expression)
      },
      (E::ObjectExpression(old), E::ObjectExpression(new))
        if old.properties.len() == new.properties.len() =>
      {
        let mut edits = Vec::new();
        for (o, n) in old.properties.iter().zip(&new.properties) {
          let same_member =
            |o: &ObjectPropertyKind<'_>, n: &ObjectPropertyKind<'_>| same::same_member(o, n);
          match (o, n) {
            (ObjectPropertyKind::ObjectProperty(op), ObjectPropertyKind::ObjectProperty(np))
              if is_key_value(op)
                && is_key_value(np)
                && op.computed == np.computed
                && same_key(&op.key, &np.key) =>
            {
              edits.extend(self.expr(&op.value, &np.value)?)
            },
            _ if same_member(o, n) => {},
            _ => return self.legacy_expr(before, after),
          }
        }
        Ok(edits)
      },
      _ => self.legacy_expr(before, after),
    }
  }

  fn legacy_expr(
    &mut self,
    before: &Expression<'a>,
    after: &Expression<'a>,
  ) -> Result<Vec<TextEdit>> {
    let span = before.span();
    if is_dummy(span) {
      bail!("the replaced expression has no source span");
    }
    let r = range(span);
    let (code, reused) = self.region_expr(Old::Expr(before), after)?;
    self.regenerated.borrow_mut().extend(printed_parts(&r, &reused));
    let text = retain_expression_comments(
      self.source,
      self.comments,
      &r,
      &reused,
      format!("({})", code.trim()),
    )?;
    Ok(vec![TextEdit {
      start: r.start,
      end: r.end,
      new_text: text,
    }])
  }

  fn append_arguments(
    &mut self,
    span: Span,
    old: &[Argument<'a>],
    new: &[Argument<'a>],
  ) -> Result<Vec<TextEdit>> {
    let r = range(span);
    if !self.source[r.clone()].ends_with(')') {
      bail!("call arguments have no owned closing parenthesis");
    }
    let end = r.end - 1;
    let mut trailing_comma = false;
    if let Some(last) = old.last() {
      let mut cursor = argument_expr(last).span().end as usize;
      while cursor < end {
        if let Some(comment) = self
          .comments
          .iter()
          .find(|c| c.start == cursor && c.end <= end)
        {
          cursor = comment.end;
          continue;
        }
        let c = self.source[cursor..end]
          .chars()
          .next()
          .context("call argument trivia")?;
        if c.is_whitespace() {
          cursor += c.len_utf8();
          continue;
        }
        trailing_comma = c == ',';
        break;
      }
    }
    let mut values = Vec::new();
    for argument in &new[old.len()..] {
      let code = self.emit_expression(argument_expr(argument))?;
      values.push(format!(
        "{}({})",
        if spread(argument) { "..." } else { "" },
        code.trim()
      ));
    }
    Ok(vec![TextEdit {
      start: end,
      end,
      new_text: format!(
        "{} {}",
        if old.is_empty() || trailing_comma {
          ""
        } else {
          ","
        },
        values.join(", ")
      ),
    }])
  }

  fn template(
    &mut self,
    before: &TemplateLiteral<'a>,
    after: &TemplateLiteral<'a>,
  ) -> Result<Vec<TextEdit>> {
    if before.expressions.len() != after.expressions.len()
      || before.quasis.len() != after.quasis.len()
      || !before
        .quasis
        .iter()
        .zip(&after.quasis)
        .all(|(o, n)| o.tail == n.tail)
    {
      bail!("template interpolation shape requires an explicit source boundary");
    }
    let mut edits = Vec::new();
    for (o, n) in before.expressions.iter().zip(&after.expressions) {
      edits.extend(self.expr(o, n)?);
    }
    for (o, n) in before.quasis.iter().zip(&after.quasis) {
      if o.value.raw != n.value.raw {
        let r = range(o.span);
        if self.source.get(r.clone()) != Some(o.value.raw.as_str()) {
          bail!("template raw text has no owned original quasi span");
        }
        edits.push(TextEdit {
          start: r.start,
          end: r.end,
          new_text: n.value.raw.to_string(),
        });
      } else if o.value.cooked != n.value.cooked {
        bail!("template cooked value cannot change without its raw source");
      }
    }
    Ok(edits)
  }

  fn jsx_attribute_range(&self, attribute: &JSXAttributeItem<'_>) -> Range<usize> {
    range(attribute.span())
  }

  fn insert_jsx_attributes(
    &self,
    before: &JSXOpeningElement<'a>,
    position: usize,
    attributes: &[&JSXAttributeItem<'a>],
  ) -> Result<TextEdit> {
    let mut text = String::from(" ");
    for attribute in attributes {
      text.push_str(&self.region_attr(Old::Opening(before), attribute)?.0);
      text.push(' ');
    }
    Ok(TextEdit {
      start: position,
      end: position,
      new_text: text,
    })
  }

  fn replace_attribute(
    &self,
    original: &JSXAttributeItem<'a>,
    attribute: &JSXAttributeItem<'a>,
  ) -> Result<TextEdit> {
    let r = self.jsx_attribute_range(original);
    let (code, reused) = self.region_attr(Old::Attr(original), attribute)?;
    self.regenerated.borrow_mut().extend(printed_parts(&r, &reused));
    let text = retain_comments(self.source, self.comments, &r, &reused, code)?;
    Ok(TextEdit {
      start: r.start,
      end: r.end,
      new_text: text,
    })
  }

  pub(crate) fn jsx_attributes(
    &mut self,
    before: &JSXOpeningElement<'a>,
    after: &JSXOpeningElement<'a>,
  ) -> Result<Vec<TextEdit>> {
    let key = |attribute: &JSXAttributeItem<'_>| {
      let spread = matches!(attribute, JSXAttributeItem::SpreadAttribute(_));
      let span = attribute.span();
      (span.start, span.end, spread)
    };
    let old: rustc_hash::FxHashMap<_, _> = before
      .attributes
      .iter()
      .enumerate()
      .map(|(index, attr)| (key(attr), index))
      .collect();
    if old.len() != before.attributes.len() {
      bail!("duplicate source-owned JSX attribute anchor");
    }
    let mut matched = Vec::new();
    let mut previous = None;
    for attribute in &after.attributes {
      if is_dummy(attribute.span()) {
        matched.push(None);
        continue;
      }
      let index = *old
        .get(&key(attribute))
        .context("new JSX attribute has an untrusted source span")?;
      if previous.is_some_and(|old| index <= old) {
        bail!("source attributes cannot be reordered or reused twice");
      }
      previous = Some(index);
      matched.push(Some(index));
    }
    let kept: rustc_hash::FxHashSet<_> = matched.iter().flatten().copied().collect();
    let mut edits = Vec::new();
    for (index, attribute) in before.attributes.iter().enumerate() {
      if !kept.contains(&index) {
        let r = self.jsx_attribute_range(attribute);
        edits.push(TextEdit {
          start: r.start,
          end: r.end,
          new_text: self.retain(&r, String::new())?,
        });
      }
    }
    let bounds = range(before.span);
    let self_closing = self.source[bounds.clone()].ends_with("/>");
    let end = bounds.end - if self_closing { 2 } else { 1 };
    let mut pending = Vec::new();
    for (attribute, matched) in after.attributes.iter().zip(matched) {
      let Some(index) = matched else {
        pending.push(attribute);
        continue;
      };
      if !pending.is_empty() {
        let at = self.jsx_attribute_range(&before.attributes[index]).start;
        edits.push(self.insert_jsx_attributes(before, at, &pending)?);
        pending.clear();
      }
      let original = &before.attributes[index];
      if same_jsx_attr(original, attribute) {
        continue;
      }
      match (original, attribute) {
        (JSXAttributeItem::SpreadAttribute(o), JSXAttributeItem::SpreadAttribute(n))
          if o.span == n.span =>
        {
          edits.extend(self.expr(&o.argument, &n.argument)?)
        },
        (JSXAttributeItem::Attribute(o), JSXAttributeItem::Attribute(n))
          if same::jsx_attr_name_eq(&o.name, &n.name) =>
        {
          match (&o.value, &n.value) {
            (
              Some(JSXAttributeValue::ExpressionContainer(oc)),
              Some(JSXAttributeValue::ExpressionContainer(nc)),
            ) => match (oc.expression.as_expression(), nc.expression.as_expression()) {
              (Some(oe), Some(ne)) => edits.extend(self.expr(oe, ne)?),
              _ => bail!("JSX expression kind changed without a source boundary"),
            },
            _ => edits.push(self.replace_attribute(original, attribute)?),
          }
        },
        _ => edits.push(self.replace_attribute(original, attribute)?),
      }
    }
    if !pending.is_empty() {
      edits.push(self.insert_jsx_attributes(before, end, &pending)?);
    }
    Ok(edits)
  }

  fn jsx_children(
    &mut self,
    before: &[JSXChild<'a>],
    after: &[JSXChild<'a>],
  ) -> Result<Vec<TextEdit>> {
    if before.len() != after.len() {
      bail!("JSX child layout changes require explicit source boundaries");
    }
    let mut edits = Vec::new();
    for (o, n) in before.iter().zip(after) {
      if same::same_jsx_child(o, n) {
        continue;
      }
      match (o, n) {
        (JSXChild::Element(o), JSXChild::Element(n)) => edits.extend(self.jsx_element(o, n)?),
        (JSXChild::Fragment(o), JSXChild::Fragment(n))
          if o.opening_fragment.span == n.opening_fragment.span
            && o.closing_fragment.span == n.closing_fragment.span =>
        {
          edits.extend(self.jsx_children(&o.children, &n.children)?)
        },
        (JSXChild::ExpressionContainer(o), JSXChild::ExpressionContainer(n))
          if o.span == n.span =>
        {
          match (o.expression.as_expression(), n.expression.as_expression()) {
            (Some(oe), Some(ne)) => edits.extend(self.expr(oe, ne)?),
            _ => bail!("JSX child expression kind changed"),
          }
        },
        (JSXChild::Spread(o), JSXChild::Spread(n)) if o.span == n.span => {
          edits.extend(self.expr(&o.expression, &n.expression)?)
        },
        _ => bail!("JSX child changed without an owned matching lexical container"),
      }
    }
    Ok(edits)
  }

  pub(crate) fn jsx_element(
    &mut self,
    before: &JSXElement<'a>,
    after: &JSXElement<'a>,
  ) -> Result<Vec<TextEdit>> {
    if !same::same_opening_header(&before.opening_element, &after.opening_element)
      || !same::same_closing(
        before.closing_element.as_deref(),
        after.closing_element.as_deref(),
      )
    {
      bail!("JSX tag/header changed without an owned lexical edit");
    }
    let mut edits = self.jsx_attributes(&before.opening_element, &after.opening_element)?;
    edits.extend(self.jsx_children(&before.children, &after.children)?);
    Ok(edits)
  }
}

impl<'s, 'a> Planner<'s, 'a> {
  /// The edits inside a Flow `match` (see `expr`): the matched argument, and
  /// each case's guard and result.
  fn match_call(&mut self, old: &CallExpression<'a>, new: &CallExpression<'a>) -> Result<Vec<TextEdit>> {
    const REPRINT: &str = "the compiler would have to reprint a Flow match case";
    if old.arguments.len() != new.arguments.len() {
      bail!(REPRINT);
    }
    let mut edits = Vec::new();
    for (index, (o, n)) in old.arguments.iter().zip(&new.arguments).enumerate() {
      let (Some(o), Some(n)) = (o.as_expression(), n.as_expression()) else {
        bail!(REPRINT);
      };
      if same_expr(o, n) {
        continue;
      }
      match (o, n) {
        (Expression::ArrowFunctionExpression(oa), Expression::ArrowFunctionExpression(na))
          if index > 0 && same::same_arrow_header(oa, na) =>
        {
          match (&oa.body, &na.body) {
            (ArrowFunctionBody::FunctionBody(ob), ArrowFunctionBody::FunctionBody(nb))
              if ob.span == nb.span =>
            {
              edits.extend(self.body(ob, nb)?);
            },
            (ArrowFunctionBody::FunctionBody(_), _) | (_, ArrowFunctionBody::FunctionBody(_)) => {
              bail!(REPRINT)
            },
            (ob, nb) => edits.extend(self.case_result(ob.to_expression(), nb.to_expression())?),
          }
        },
        _ if index == 0 => edits.extend(self.expr(o, n)?),
        _ => bail!(REPRINT),
      }
    }
    Ok(edits)
  }

  /// A match case's concise body: `e`, or `(g, e)` for a guarded case, whose
  /// guard and result are planned apart (the text between them is the
  /// authored `=>`).
  fn case_result(&mut self, old: &Expression<'a>, new: &Expression<'a>) -> Result<Vec<TextEdit>> {
    match (guarded_sequence(old), guarded_sequence(new)) {
      (Some(o), Some(n)) if o.expressions.len() == n.expressions.len() => {
        let mut edits = Vec::new();
        for (a, b) in o.expressions.iter().zip(&n.expressions) {
          edits.extend(self.expr(a, b)?);
        }
        Ok(edits)
      },
      (None, None) => self.expr(old, new),
      _ => bail!("the compiler would have to reprint a Flow match case"),
    }
  }

  /// [`Planner::body`], or the whole function reprinted (comments retained,
  /// as `legacy_expr` does) when the statement planner has no plan for a
  /// change in it.
  fn body_or_whole(
    &mut self,
    old: &FunctionBody<'a>,
    new: &FunctionBody<'a>,
    before: &Expression<'a>,
    after: &Expression<'a>,
  ) -> Result<Vec<TextEdit>> {
    let regenerated = self.regenerated.borrow().len();
    match self.body(old, new) {
      Ok(edits) => Ok(edits),
      Err(error) if error.to_string().starts_with("the emitter does not plan") => {
        self.regenerated.borrow_mut().truncate(regenerated);
        self.legacy_expr(before, after)
      },
      Err(error) => Err(error),
    }
  }

  /// A retained function body: its directives stay, its statements are
  /// planned as a list (`list` over the body).
  fn body(&mut self, old: &FunctionBody<'a>, new: &FunctionBody<'a>) -> Result<Vec<TextEdit>> {
    if old.directives.len() != new.directives.len()
      || !old
        .directives
        .iter()
        .zip(&new.directives)
        .all(|(a, b)| oxc_span::ContentEq::content_eq(a, b) && a.span == b.span)
    {
      bail!("source edits must preserve the original directive prologue");
    }
    self.statements(
      &old.directives,
      &old.statements,
      &new.statements,
      old.span.end as usize - 1,
    )
  }

  /// `list` for a statement list inside a planned node: new statements are
  /// matched to authored ones by span and kind (a dummy span is generated,
  /// a second copy of an authored statement is printed); the rest are
  /// inserted or removed by the list rules, and changed matches are
  /// planned by `root`.
  fn statements(
    &mut self,
    directives: &[Directive<'a>],
    old: &[Statement<'a>],
    new: &[Statement<'a>],
    end: usize,
  ) -> Result<Vec<TextEdit>> {
    let items = super::infos(directives, old);
    let offset = directives.len();
    let mut kept: Vec<Option<usize>> = Vec::with_capacity(new.len());
    let mut used = rustc_hash::FxHashSet::default();
    let mut previous = None;
    for stmt in new {
      let span = stmt.span();
      if is_dummy(span) {
        kept.push(None);
        continue;
      }
      let index = old
        .iter()
        .position(|o| o.span() == span && std::mem::discriminant(o) == std::mem::discriminant(stmt))
        .context("new list item has an untrusted snippet span; mark its root DUMMY_SP")?;
      if !used.insert(index) {
        kept.push(None);
        continue;
      }
      if previous.is_some_and(|p| index <= p) {
        bail!("source-preserving emission does not reorder original statements/attributes");
      }
      previous = Some(index);
      kept.push(Some(index));
    }
    let mut inserts = Vec::new();
    let mut run_start = None;
    for (position, matched) in kept.iter().enumerate() {
      match matched {
        None => {
          run_start.get_or_insert(position);
        },
        Some(index) => {
          if let Some(start) = run_start.take() {
            inserts.push((items[offset + index].span.start, &new[start..position]));
          }
        },
      }
    }
    if let Some(start) = run_start {
      inserts.push((end as u32, &new[start..]));
    }
    let removes = (0..old.len())
      .filter(|i| !used.contains(i))
      .map(|i| old[i].span())
      .collect();
    let list = super::List {
      items,
      end,
      start: None,
    };
    let (mut edits, _) = super::list_edits(self, &list, &super::ListOps { inserts, removes })?;
    for (stmt, matched) in new.iter().zip(&kept) {
      if let Some(index) = matched
        && !same::same_stmt(&old[*index], stmt)
      {
        edits.extend(self.root(&old[*index], stmt)?);
      }
    }
    Ok(edits)
  }

  /// `root` for a changed statement inside a planned node.
  fn root(&mut self, old: &Statement<'a>, new: &Statement<'a>) -> Result<Vec<TextEdit>> {
    match (old, new) {
      (Statement::ExpressionStatement(o), Statement::ExpressionStatement(n)) => {
        self.expr(&o.expression, &n.expression)
      },
      (Statement::ReturnStatement(o), Statement::ReturnStatement(n)) => {
        match (&o.argument, &n.argument) {
          (Some(a), Some(b)) => self.expr(a, b),
          _ => bail!("the emitter does not plan this return statement change"),
        }
      },
      (Statement::ThrowStatement(o), Statement::ThrowStatement(n)) => {
        self.expr(&o.argument, &n.argument)
      },
      (Statement::BlockStatement(o), Statement::BlockStatement(n)) if o.span == n.span => {
        self.statements(&[], &o.body, &n.body, o.span.end as usize - 1)
      },
      _ => bail!("the emitter does not plan this statement change"),
    }
  }
}

fn is_key_value(p: &ObjectProperty<'_>) -> bool {
  p.kind == PropertyKind::Init && !p.method && !p.shorthand
}

/// Whether `call` is the front end's surrogate for a Flow `match` expression.
fn is_match_call(call: &CallExpression<'_>) -> bool {
  matches!(&call.callee, Expression::Identifier(id) if id.name == "%match")
}

/// The sequence a guarded match case's body is (through parentheses).
fn guarded_sequence<'b, 'a>(e: &'b Expression<'a>) -> Option<&'b SequenceExpression<'a>> {
  let mut e = e;
  while let Expression::ParenthesizedExpression(p) = e {
    e = &p.expression;
  }
  match e {
    Expression::SequenceExpression(s) => Some(s),
    _ => None,
  }
}

/// The outermost authored (non-dummy) expressions and statements in a
/// generated node.
struct AuthoredSpans(Vec<Span>);

impl<'a> oxc_ast_visit::Visit<'a> for AuthoredSpans {
  fn visit_expression(&mut self, it: &Expression<'a>) {
    let span = it.span();
    if is_dummy(span) {
      oxc_ast_visit::walk::walk_expression(self, it);
    } else {
      self.0.push(span);
    }
  }

  fn visit_statement(&mut self, it: &Statement<'a>) {
    let span = it.span();
    if is_dummy(span) {
      oxc_ast_visit::walk::walk_statement(self, it);
    } else {
      self.0.push(span);
    }
  }
}

/// [`Planner::record_printed`]: each authored expression or statement printed
/// from the AST opens a frame; copied descendants are holes in it.
struct PrintedParts<'r> {
  reuse: &'r print_oxc::Reuse,
  frames: Vec<(Span, Vec<Range<usize>>)>,
  out: Vec<Range<usize>>,
}

impl PrintedParts<'_> {
  fn hole(&mut self, span: Span) {
    if let Some((_, holes)) = self.frames.last_mut() {
      holes.push(range(span));
    }
  }

  fn framed(&mut self, span: Span, walk: impl FnOnce(&mut Self)) {
    if is_dummy(span) {
      walk(self);
      return;
    }
    self.frames.push((span, Vec::new()));
    walk(self);
    let (span, holes) = self.frames.pop().expect("the frame just pushed");
    self.out.extend(printed_parts(&range(span), &holes));
    if let Some((_, parent)) = self.frames.last_mut() {
      parent.extend(holes);
    }
  }
}

impl<'a> oxc_ast_visit::Visit<'a> for PrintedParts<'_> {
  fn visit_expression(&mut self, it: &Expression<'a>) {
    use oxc_allocator::GetAddress;
    if self.reuse.contains(print_oxc::ReuseKind::Expr, it.address()) {
      self.hole(it.span());
      return;
    }
    self.framed(it.span(), |v| oxc_ast_visit::walk::walk_expression(v, it));
  }

  fn visit_statement(&mut self, it: &Statement<'a>) {
    use oxc_allocator::GetAddress;
    if self.reuse.contains(print_oxc::ReuseKind::Stmt, it.address()) {
      self.hole(it.span());
      return;
    }
    self.framed(it.span(), |v| oxc_ast_visit::walk::walk_statement(v, it));
  }

  fn visit_ts_type(&mut self, it: &TSType<'a>) {
    use oxc_allocator::GetAddress;
    if self.reuse.contains(print_oxc::ReuseKind::Type, it.address()) {
      self.hole(it.span());
      return;
    }
    oxc_ast_visit::walk::walk_ts_type(self, it);
  }

  fn visit_binding_pattern(&mut self, it: &BindingPattern<'a>) {
    use oxc_allocator::GetAddress;
    if self.reuse.contains(print_oxc::ReuseKind::Pat, it.address()) {
      self.hole(it.span());
      return;
    }
    oxc_ast_visit::walk::walk_binding_pattern(self, it);
  }

  fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
    if self.reuse.contains(print_oxc::ReuseKind::Pat, print_oxc::address_of(it)) {
      let end = it.initializer.as_ref().map_or(it.span.end, |init| init.span().end);
      self.hole(Span::new(it.pattern.span().start, end));
      return;
    }
    oxc_ast_visit::walk::walk_formal_parameter(self, it);
  }

  fn visit_ts_type_parameter_declaration(&mut self, it: &TSTypeParameterDeclaration<'a>) {
    if self.reuse.contains(print_oxc::ReuseKind::TypeParams, print_oxc::address_of(it)) {
      self.hole(it.span);
      return;
    }
    oxc_ast_visit::walk::walk_ts_type_parameter_declaration(self, it);
  }
}
