//! The emitter's preparation of generated nodes before printing
//! (`GeneratedStrings` in the root crate's `source_edits.rs`), on oxc nodes:
//!
//! - grouping parentheses where JavaScript precedence requires them
//!   (generated trees carry no `ParenthesizedExpression`s);
//! - generated strings (dummy span, no `raw`) spelled as Babel's jsesc does
//!   (`js_string_literal`); JSX attribute strings only when they hold no `"`.
//!
//! Authored nodes (real spans, `raw` set) are left as they are.

use oxc_allocator::{Allocator, TakeIn};
use oxc_ast::{ast::*, builder::AstBuilder};
use oxc_ast_visit::{VisitMut, walk_mut};
use oxc_span::SPAN;

use oxc_allocator::GetAddress;

use super::{Reuse, ReuseKind, is_dummy};

/// Prepares a generated expression for printing, as the emitter does
/// before it prints a node: see the module docs.
pub fn prepare_generated_expression<'a>(allocator: &'a Allocator, node: &mut Expression<'a>) {
  Generated::new(allocator).visit_expression(node);
}

/// [`prepare_generated_expression`] for a node printed with `reuse`: the
/// reused subtrees are copied text, so they are not visited and count as
/// atoms (as the placeholder identifiers of today's region printer do).
pub fn prepare_generated_expression_with<'a>(
  allocator: &'a Allocator,
  node: &mut Expression<'a>,
  reuse: &Reuse,
) {
  let mut pass = Generated::new(allocator);
  pass.reuse = Some(reuse);
  pass.visit_expression(node);
}

/// [`prepare_generated_expression_with`] for a statement.
pub fn prepare_generated_statement_with<'a>(
  allocator: &'a Allocator,
  node: &mut Statement<'a>,
  reuse: &Reuse,
) {
  let mut pass = Generated::new(allocator);
  pass.reuse = Some(reuse);
  pass.visit_statement(node);
}

/// [`prepare_generated_expression_with`] for a JSX attribute.
pub fn prepare_generated_jsx_attribute_item_with<'a>(
  allocator: &'a Allocator,
  node: &mut JSXAttributeItem<'a>,
  reuse: &Reuse,
) {
  let mut pass = Generated::new(allocator);
  pass.reuse = Some(reuse);
  pass.visit_jsx_attribute_item(node);
}

/// [`prepare_generated_expression`] for a statement.
pub fn prepare_generated_statement<'a>(allocator: &'a Allocator, node: &mut Statement<'a>) {
  Generated::new(allocator).visit_statement(node);
}

/// [`prepare_generated_expression`] for a JSX attribute.
pub fn prepare_generated_jsx_attribute_item<'a>(
  allocator: &'a Allocator,
  node: &mut JSXAttributeItem<'a>,
) {
  Generated::new(allocator).visit_jsx_attribute_item(node);
}

/// [`prepare_generated_expression`] for an object literal member.
pub fn prepare_generated_object_property<'a>(
  allocator: &'a Allocator,
  node: &mut ObjectPropertyKind<'a>,
) {
  Generated::new(allocator).visit_object_property_kind(node);
}

impl<'a> Generated<'a, '_> {
  fn new(allocator: &'a Allocator) -> Self {
    Self {
      builder: AstBuilder::new(allocator),
      allocator,
      chain: false,
      reuse: None,
    }
  }

  fn atom(&self, e: &Expression<'_>) -> bool {
    self
      .reuse
      .is_some_and(|reuse| reuse.contains(ReuseKind::Expr, e.address()))
  }

  fn prec(&self, e: &Expression<'_>) -> i8 {
    if self.atom(e) { 15 } else { precedence(e) }
  }

  /// `matches!(e, kinds)` for a node that is not a reused atom.
  fn is(&self, e: &Expression<'_>, kinds: fn(&Expression<'_>) -> bool) -> bool {
    !self.atom(e) && kinds(e)
  }

  fn needs_grouping(&self, parent: Parent, child: &Expression<'_>, right: bool) -> bool {
    if self.atom(child) {
      return 15 < parent.prec;
    }
    needs_grouping(parent, child, right)
  }
}

struct Generated<'a, 'r> {
  builder: AstBuilder<'a>,
  allocator: &'a Allocator,
  /// Inside an optional chain, at a member or call (`OptChainExpr` in the IR).
  chain: bool,
  /// Subtrees printed as copied source text: not visited, atoms.
  reuse: Option<&'r Reuse>,
}

/// `generated_expression_precedence`.
fn precedence(e: &Expression<'_>) -> i8 {
  use Expression as E;
  match e {
    E::SequenceExpression(_) => -2,
    E::AssignmentExpression(_) | E::ArrowFunctionExpression(_) | E::YieldExpression(_) => -1,
    E::ConditionalExpression(_) => 0,
    E::BinaryExpression(b) => binary_precedence(b.operator),
    E::PrivateInExpression(_) => binary_precedence(BinaryOperator::In),
    E::LogicalExpression(l) => match l.operator {
      LogicalOperator::Or | LogicalOperator::Coalesce => 1,
      LogicalOperator::And => 2,
    },
    E::UnaryExpression(_) | E::AwaitExpression(_) => 12,
    E::UpdateExpression(_) => 13,
    E::CallExpression(_)
    | E::ImportExpression(_)
    | E::NewExpression(_)
    | E::StaticMemberExpression(_)
    | E::ComputedMemberExpression(_)
    | E::PrivateFieldExpression(_)
    | E::ChainExpression(_) => 14,
    _ => 15,
  }
}

fn binary_precedence(op: BinaryOperator) -> i8 {
  use BinaryOperator as B;
  match op {
    B::Equality | B::Inequality | B::StrictEquality | B::StrictInequality => 6,
    B::LessThan
    | B::LessEqualThan
    | B::GreaterThan
    | B::GreaterEqualThan
    | B::In
    | B::Instanceof => 7,
    B::ShiftLeft | B::ShiftRight | B::ShiftRightZeroFill => 8,
    B::Addition | B::Subtraction => 9,
    B::Multiplication | B::Division | B::Remainder => 10,
    B::Exponential => 11,
    B::BitwiseOR => 3,
    B::BitwiseXOR => 4,
    B::BitwiseAnd => 5,
  }
}

/// A parent operator: precedence, `**`, `??`, `||`/`&&`.
#[derive(Clone, Copy)]
struct Parent {
  prec: i8,
  exp: bool,
  nullish: bool,
  logical: bool,
}

fn child_operator(e: &Expression<'_>) -> Option<Parent> {
  Some(match e {
    Expression::BinaryExpression(b) => Parent {
      prec: binary_precedence(b.operator),
      exp: b.operator == BinaryOperator::Exponential,
      nullish: false,
      logical: false,
    },
    Expression::PrivateInExpression(_) => Parent {
      prec: binary_precedence(BinaryOperator::In),
      exp: false,
      nullish: false,
      logical: false,
    },
    Expression::LogicalExpression(l) => Parent {
      prec: precedence(e),
      exp: false,
      nullish: l.operator == LogicalOperator::Coalesce,
      logical: l.operator != LogicalOperator::Coalesce,
    },
    _ => return None,
  })
}

/// `binary_child_needs_grouping`.
fn needs_grouping(parent: Parent, child: &Expression<'_>, right: bool) -> bool {
  let priority = precedence(child);
  if priority < parent.prec {
    return true;
  }
  if let Some(op) = child_operator(child) {
    let mixed_nullish = parent.nullish && op.logical || op.nullish && parent.logical;
    if mixed_nullish {
      return true;
    }
    if priority == parent.prec {
      return if parent.exp { !right } else { right };
    }
  }
  !right
    && parent.exp
    && matches!(
      child,
      Expression::UnaryExpression(_) | Expression::AwaitExpression(_)
    )
}

fn chain_has_optional(expr: &Expression<'_>) -> bool {
  super::chain_has_optional(expr)
}

impl<'a> Generated<'a, '_> {
  fn group(&self, e: &mut Expression<'a>) {
    let inner = e.take_in(&self.allocator);
    *e = Expression::new_parenthesized_expression(SPAN, inner, &self.builder);
  }

  fn group_member_object(&self, object: &mut Expression<'a>) {
    if self.prec(object) < 14
      || self.is(object, |o| {
        matches!(
          o,
          Expression::ObjectExpression(_)
            | Expression::FunctionExpression(_)
            | Expression::ClassExpression(_)
        )
      })
    {
      self.group(object);
    }
  }
}

impl<'a> VisitMut<'a> for Generated<'a, '_> {
  fn visit_expression(&mut self, it: &mut Expression<'a>) {
    if self.atom(it) {
      return;
    }
    let saved = self.chain;
    if !matches!(
      it,
      Expression::CallExpression(_)
        | Expression::StaticMemberExpression(_)
        | Expression::ComputedMemberExpression(_)
        | Expression::PrivateFieldExpression(_)
        | Expression::TSNonNullExpression(_)
    ) {
      self.chain = false;
    }
    walk_mut::walk_expression(self, it);
    self.chain = saved;
  }

  fn visit_chain_expression(&mut self, it: &mut ChainExpression<'a>) {
    let saved = self.chain;
    self.chain = true;
    walk_mut::walk_chain_expression(self, it);
    self.chain = saved;
  }

  fn visit_arrow_function_expression(&mut self, it: &mut ArrowFunctionExpression<'a>) {
    walk_mut::walk_arrow_function_expression(self, it);
    // `{}` after `=>` is a block, and a comma ends the arrow body.
    if let Some(body) = it.body.as_expression_mut()
      && self.is(body, |b| {
        matches!(
          b,
          Expression::ObjectExpression(_) | Expression::SequenceExpression(_)
        )
      })
    {
      self.group(body);
    }
  }

  fn visit_binary_expression(&mut self, it: &mut BinaryExpression<'a>) {
    walk_mut::walk_binary_expression(self, it);
    let parent = Parent {
      prec: binary_precedence(it.operator),
      exp: it.operator == BinaryOperator::Exponential,
      nullish: false,
      logical: false,
    };
    if self.needs_grouping(parent, &it.left, false) {
      self.group(&mut it.left);
    }
    if self.needs_grouping(parent, &it.right, true) {
      self.group(&mut it.right);
    }
  }

  fn visit_logical_expression(&mut self, it: &mut LogicalExpression<'a>) {
    walk_mut::walk_logical_expression(self, it);
    let parent = Parent {
      prec: match it.operator {
        LogicalOperator::Or | LogicalOperator::Coalesce => 1,
        LogicalOperator::And => 2,
      },
      exp: false,
      nullish: it.operator == LogicalOperator::Coalesce,
      logical: it.operator != LogicalOperator::Coalesce,
    };
    if self.needs_grouping(parent, &it.left, false) {
      self.group(&mut it.left);
    }
    if self.needs_grouping(parent, &it.right, true) {
      self.group(&mut it.right);
    }
  }

  fn visit_private_in_expression(&mut self, it: &mut PrivateInExpression<'a>) {
    walk_mut::walk_private_in_expression(self, it);
    let parent = Parent {
      prec: binary_precedence(BinaryOperator::In),
      exp: false,
      nullish: false,
      logical: false,
    };
    if self.needs_grouping(parent, &it.right, true) {
      self.group(&mut it.right);
    }
  }

  fn visit_conditional_expression(&mut self, it: &mut ConditionalExpression<'a>) {
    walk_mut::walk_conditional_expression(self, it);
    if self.prec(&it.test) <= 0 {
      self.group(&mut it.test);
    }
    if self.is(&it.consequent, |e| {
      matches!(e, Expression::SequenceExpression(_))
    }) {
      self.group(&mut it.consequent);
    }
    if self.is(&it.alternate, |e| {
      matches!(e, Expression::SequenceExpression(_))
    }) {
      self.group(&mut it.alternate);
    }
  }

  fn visit_unary_expression(&mut self, it: &mut UnaryExpression<'a>) {
    walk_mut::walk_unary_expression(self, it);
    if self.prec(&it.argument) < 12 {
      self.group(&mut it.argument);
    }
  }

  fn visit_static_member_expression(&mut self, it: &mut StaticMemberExpression<'a>) {
    let opt = self.chain && (it.optional || chain_has_optional(&it.object));
    let saved = self.chain;
    self.chain = opt;
    self.visit_expression(&mut it.object);
    self.chain = saved;
    if !matches!(it.object, Expression::Super(_)) {
      self.group_member_object(&mut it.object);
    }
  }

  fn visit_computed_member_expression(&mut self, it: &mut ComputedMemberExpression<'a>) {
    let opt = self.chain && (it.optional || chain_has_optional(&it.object));
    let saved = self.chain;
    self.chain = opt;
    self.visit_expression(&mut it.object);
    self.chain = false;
    self.visit_expression(&mut it.expression);
    self.chain = saved;
    if !matches!(it.object, Expression::Super(_)) {
      self.group_member_object(&mut it.object);
    }
  }

  fn visit_private_field_expression(&mut self, it: &mut PrivateFieldExpression<'a>) {
    let opt = self.chain && (it.optional || chain_has_optional(&it.object));
    let saved = self.chain;
    self.chain = opt;
    self.visit_expression(&mut it.object);
    self.chain = saved;
    self.group_member_object(&mut it.object);
  }

  fn visit_call_expression(&mut self, it: &mut CallExpression<'a>) {
    let opt = self.chain && (it.optional || chain_has_optional(&it.callee));
    let saved = self.chain;
    self.chain = opt;
    self.visit_expression(&mut it.callee);
    self.chain = false;
    if let Some(args) = &mut it.type_arguments {
      self.visit_ts_type_parameter_instantiation(args);
    }
    self.visit_arguments(&mut it.arguments);
    self.chain = saved;
    // The IR's optional calls (`OptCall`) are not grouped.
    if !opt
      && !matches!(it.callee, Expression::Super(_))
      && (self.prec(&it.callee) < 14
        || self.is(&it.callee, |c| {
          matches!(
            c,
            Expression::FunctionExpression(_)
              | Expression::ObjectExpression(_)
              | Expression::ClassExpression(_)
          )
        }))
    {
      // Parenthesize only where JavaScript precedence requires it.
      self.group(&mut it.callee);
    }
  }

  fn visit_statement(&mut self, it: &mut Statement<'a>) {
    if self
      .reuse
      .is_some_and(|reuse| reuse.contains(ReuseKind::Stmt, it.address()))
    {
      return;
    }
    walk_mut::walk_statement(self, it);
  }

  fn visit_ts_type(&mut self, it: &mut TSType<'a>) {
    if self
      .reuse
      .is_some_and(|reuse| reuse.contains(ReuseKind::Type, it.address()))
    {
      return;
    }
    walk_mut::walk_ts_type(self, it);
  }

  fn visit_binding_pattern(&mut self, it: &mut BindingPattern<'a>) {
    if self
      .reuse
      .is_some_and(|reuse| reuse.contains(ReuseKind::Pat, it.address()))
    {
      return;
    }
    walk_mut::walk_binding_pattern(self, it);
  }

  fn visit_string_literal(&mut self, it: &mut StringLiteral<'a>) {
    // Only generated literals (dummy span, no raw) are quoted here.
    if is_dummy(it.span)
      && it.raw.is_none()
      && let Some(value) = it.value.as_str()
    {
      it.raw = Some(oxc_str::Str::from_str_in(
        &js_string_literal(value),
        &self.allocator,
      ));
    }
  }

  fn visit_jsx_attribute(&mut self, it: &mut JSXAttribute<'a>) {
    if is_dummy(it.span)
      && let Some(JSXAttributeValue::StringLiteral(value)) = &mut it.value
      && is_dummy(value.span)
      && value.raw.is_none()
      && let Some(text) = value.value.as_str().filter(|text| !text.contains('"'))
    {
      value.raw = Some(oxc_str::Str::from_str_in(
        &js_string_literal(text),
        &self.allocator,
      ));
    }
    // Authored JSX attribute strings are kept exactly.
    self.visit_jsx_attribute_name(&mut it.name);
    if let Some(value) = &mut it.value
      && !matches!(value, JSXAttributeValue::StringLiteral(_))
    {
      self.visit_jsx_attribute_value(value);
    }
  }
}

/// Babel's (jsesc) spelling for generated JavaScript and JSX strings
/// (`js_literal::string_literal` in the root crate).
pub fn js_string_literal(value: &str) -> String {
  const HEX: &[u8; 16] = b"0123456789ABCDEF";
  let mut output = String::with_capacity(value.len() + 2);
  output.push('"');
  let mut units = value.encode_utf16().peekable();
  while let Some(unit) = units.next() {
    match unit {
      0 if !units
        .peek()
        .is_some_and(|next| (b'0' as u16..=b'9' as u16).contains(next)) =>
      {
        output.push_str("\\0")
      },
      8 => output.push_str("\\b"),
      9 => output.push_str("\\t"),
      10 => output.push_str("\\n"),
      12 => output.push_str("\\f"),
      13 => output.push_str("\\r"),
      34 => output.push_str("\\\""),
      92 => output.push_str("\\\\"),
      32..=126 => output.push(unit as u8 as char),
      0..=255 => {
        output.push_str("\\x");
        output.push(HEX[(unit >> 4) as usize] as char);
        output.push(HEX[(unit & 15) as usize] as char);
      },
      _ => {
        output.push_str("\\u");
        for shift in [12, 8, 4, 0] {
          output.push(HEX[((unit >> shift) & 15) as usize] as char);
        }
      },
    }
  }
  output.push('"');
  output
}
