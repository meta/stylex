use std::{
  collections::hash_map::DefaultHasher,
  hash::{Hash, Hasher},
  mem::discriminant,
};

use xxhash_rust::xxh3::{Xxh3Default, xxh3_64, xxh3_128};

use stylex_oxc_ast::{
  ast::{
    Argument, ArrayExpression, ArrayExpressionElement, ArrowFunctionBody, ArrowFunctionExpression,
    BigIntLiteral, BinaryExpression, BindingIdentifier, BindingPattern, CallExpression,
    ChainElement, ChainExpression, ComputedMemberExpression, ConditionalExpression, Expression,
    Function, IdentifierName, IdentifierReference, LogicalExpression, MemberExpression,
    NewExpression, NumericLiteral, ObjectExpression, ObjectPropertyKind, PrivateFieldExpression,
    PropertyKey, PropertyKind, RegExpLiteral, SequenceExpression, SimpleAssignmentTarget,
    StaticMemberExpression, StringLiteral, TaggedTemplateExpression, TemplateElement,
    TemplateLiteral, UnaryExpression, UpdateExpression, VariableDeclarator, YieldExpression,
  },
  ctxt::CtxtCarrier,
  print::expression_text,
  visit::{Visit, walk},
};

const MAX_UNSPANNED_HASH_COLLECTION_LEN: usize = 128;
const BASE36_DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
const BASE62_DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// Hashes a float value by converting to its bit representation first.
pub fn hash_f64(value: f64) -> u64 {
  let bits = value.to_bits();
  let mut hasher = DefaultHasher::new();
  bits.hash(&mut hasher);
  hasher.finish()
}

/// Runs murmur2 over the string's UTF-16 code units, each masked to its low byte, to match JS.
/// A lone surrogate from a JS string literal cannot survive into a `&str`, so it is not hashed.
#[inline]
fn murmur2_code_units(value: &str) -> u32 {
  // ASCII code units already equal their UTF-8 bytes.
  if value.is_ascii() {
    return murmur2::murmur2(value.as_bytes(), 1);
  }

  // The UTF-8 length is an upper bound on the UTF-16 length, so this reserves once.
  let mut code_units = Vec::with_capacity(value.len());
  code_units.extend(value.encode_utf16().map(|unit| (unit & 0xff) as u8));

  murmur2::murmur2(&code_units, 1)
}

/// Creates a base-36 hash of a string using murmur2.
#[inline]
pub fn create_hash(value: &str) -> String {
  to_base36(murmur2_code_units(value))
}

/// Creates a StyleX key hash without allocating through `format!`.
#[inline]
pub fn create_key_hash(namespace: &str, key: &str) -> String {
  let mut value = String::with_capacity(namespace.len() + 1 + key.len());
  value.push_str(namespace);
  value.push('.');
  value.push_str(key);

  create_hash(&value)
}

/// Returns an authored `--name` without its dashes, or else `prefix` plus the key hash.
/// Shared by `defineConsts` and `defineVars`.
#[inline]
pub fn create_authored_or_hashed_key(prefix: &str, namespace: &str, key: &str) -> String {
  match key.strip_prefix("--") {
    Some(authored) => authored.to_string(),
    None => {
      let hash = create_key_hash(namespace, key);
      let mut name = String::with_capacity(prefix.len() + hash.len());
      name.push_str(prefix);
      name.push_str(&hash);
      name
    },
  }
}

/// Writes `value` in the radix of `digits`; zero writes no digits, leaving it to the caller.
/// Panics if `buf` is too narrow for `value`.
fn to_radix<const RADIX: usize>(mut value: u32, digits: &[u8; RADIX], buf: &mut [u8]) -> String {
  let radix = RADIX as u32;
  let mut idx = buf.len();

  debug_assert!(
    u64::from(radix)
      .checked_pow(buf.len() as u32)
      .is_none_or(|capacity| capacity > u64::from(value))
  );

  while value > 0 {
    idx -= 1;
    buf[idx] = digits[(value % radix) as usize];
    value /= radix;
  }

  // `digits` is ASCII, so this never fails and avoids `unsafe` and `expect`.
  std::str::from_utf8(&buf[idx..])
    .map(str::to_owned)
    .unwrap_or_default()
}

/// Formats as base-36 in 7 digits, which covers `u32::MAX`.
fn to_base36(value: u32) -> String {
  if value == 0 {
    return "0".to_owned();
  }

  to_radix(value, BASE36_DIGITS, &mut [0u8; 7])
}

/// Formats as base-62 in 5 digits; zero yields `""`, kept because changing it renames classes.
fn to_base62(value: u32) -> String {
  to_radix(value, BASE62_DIGITS, &mut [0u8; 5])
}

/// Deterministic hash using `DefaultHasher` (SipHash-based).
pub fn stable_hash<T: Hash>(t: &T) -> u64 {
  let mut hasher = DefaultHasher::new();
  t.hash(&mut hasher);
  hasher.finish()
}

/// The structural key's hasher: xxh3 with a 128-bit digest.
/// The width matters because some consumers act on a key hit without confirming it.
///
/// Writes are gathered in a stack buffer and hashed in one shot, which gives the digest the
/// streaming state gives for the same bytes. Keys longer than the buffer spill into a streaming
/// state made on first need.
struct WideHasher {
  buf: [u8; WIDE_HASHER_BUFFER],
  len: usize,
  stream: Option<Box<Xxh3Default>>,
}

const WIDE_HASHER_BUFFER: usize = 512;

impl WideHasher {
  #[inline]
  fn new() -> Self {
    Self {
      buf: [0; WIDE_HASHER_BUFFER],
      len: 0,
      stream: None,
    }
  }

  fn spill(&mut self, bytes: &[u8]) {
    let stream = self
      .stream
      .get_or_insert_with(|| Box::new(Xxh3Default::new()));
    stream.update(&self.buf[..self.len]);
    self.len = 0;
    if bytes.len() > WIDE_HASHER_BUFFER {
      stream.update(bytes);
    } else {
      self.buf[..bytes.len()].copy_from_slice(bytes);
      self.len = bytes.len();
    }
  }

  fn finish_wide(&self) -> u128 {
    match &self.stream {
      None => xxh3_128(&self.buf[..self.len]),
      Some(stream) => {
        let mut stream = stream.clone();
        stream.update(&self.buf[..self.len]);
        stream.digest128()
      },
    }
  }
}

impl Hasher for WideHasher {
  #[inline]
  fn write(&mut self, bytes: &[u8]) {
    let end = self.len + bytes.len();
    if end <= WIDE_HASHER_BUFFER {
      self.buf[self.len..end].copy_from_slice(bytes);
      self.len = end;
    } else {
      self.spill(bytes);
    }
  }

  /// The 64-bit xxh3 digest, which is unrelated to the low half of `finish_wide`.
  fn finish(&self) -> u64 {
    match &self.stream {
      None => xxh3_64(&self.buf[..self.len]),
      Some(stream) => {
        let mut stream = stream.clone();
        stream.update(&self.buf[..self.len]);
        stream.digest()
      },
    }
  }
}

/// [`stable_hash`] over 128 bits, for caches that act on a hit without confirming it.
pub fn stable_hash_wide<T: Hash>(t: &T) -> u128 {
  let mut hasher = WideHasher::new();
  t.hash(&mut hasher);
  hasher.finish_wide()
}

/// Hashes an expression into a 128-bit structural key that ignores spans.
///
/// Two expressions get one key exactly when they are the same code with the
/// same binding contexts, wherever they are written. The shapes the walk
/// below covers are hashed in place; anything else (functions, classes, JSX,
/// TypeScript, assignments) is hashed through [`hash_expression_fallback`].
#[inline]
pub fn stable_hash_unspanned(path: &Expression<'_>) -> u128 {
  let mut hasher = WideHasher::new();

  if hash_expr_unspanned(path, &mut hasher) {
    hasher.finish_wide()
  } else {
    fallback_key(path)
  }
}

/// Same as `stable_hash_unspanned` of the call as an expression, without building one.
#[inline]
pub fn stable_hash_unspanned_call(call: &CallExpression<'_>) -> u128 {
  let mut hasher = WideHasher::new();

  CALL_TAG.hash(&mut hasher);

  if hash_call_expr_unspanned(call, &mut hasher) {
    hasher.finish_wide()
  } else {
    call_fallback_key(call)
  }
}

/// Same as `stable_hash_unspanned` of the member expression as an expression, without building one.
#[inline]
pub fn stable_hash_unspanned_member(member: &MemberExpression<'_>) -> u128 {
  let mut hasher = WideHasher::new();

  if hash_member_expr_unspanned(member, &mut hasher) {
    hasher.finish_wide()
  } else {
    fallback_key(member.as_expression())
  }
}

/// The key of an expression the in-place walk does not cover: its printed
/// text, then the context of every identifier and function scope in it, in
/// source order. Replaces SWC's `stable_hash_wide(&drop_span(expr))`, which
/// hashed the whole node through its derived `Hash`.
fn fallback_key(expr: &Expression<'_>) -> u128 {
  let mut hasher = WideHasher::new();
  hash_expression_fallback(expr, &mut hasher);
  hasher.finish_wide()
}

/// [`fallback_key`] for a call, written as the expression it is.
fn call_fallback_key(call: &CallExpression<'_>) -> u128 {
  let mut hasher = WideHasher::new();
  FALLBACK_TAG.hash(&mut hasher);
  stylex_oxc_ast::print::expression_node_text(call).hash(&mut hasher);
  let mut contexts = ContextHasher { state: &mut hasher };
  contexts.visit_call_expression(call);
  hasher.finish_wide()
}

/// Hashes `expr` by its printed text and the contexts it carries; see [`fallback_key`].
pub fn hash_expression_fallback<H: Hasher>(expr: &Expression<'_>, state: &mut H) {
  FALLBACK_TAG.hash(state);
  expression_text(expr).hash(state);
  let mut contexts = ContextHasher { state };
  contexts.visit_expression(expr);
}

/// Feeds every context of a subtree to a hasher, in source order.
struct ContextHasher<'h, H: Hasher> {
  state: &'h mut H,
}

impl<'a, H: Hasher> Visit<'a> for ContextHasher<'_, H> {
  fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
    it.ctxt().hash(self.state);
  }

  fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
    it.ctxt().hash(self.state);
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    it.ctxt().hash(self.state);
    walk::walk_arrow_function_expression(self, it);
  }

  fn visit_function(
    &mut self,
    it: &Function<'a>,
    flags: stylex_oxc_ast::syntax::scope::ScopeFlags,
  ) {
    it.ctxt().hash(self.state);
    walk::walk_function(self, it, flags);
  }
}

/// A 128-bit key that is equal for two expressions exactly when SWC's derived `Eq` (which
/// compares spans too) would call them equal: the [`stable_hash_unspanned`] key plus the span of
/// every node, in source order.
pub fn stable_hash_spanned(expr: &Expression<'_>) -> u128 {
  let mut hasher = WideHasher::new();
  stable_hash_unspanned(expr).hash(&mut hasher);
  let mut spans = SpanHasher { state: &mut hasher };
  spans.visit_expression(expr);
  hasher.finish_wide()
}

/// Feeds the span of every node of a subtree to a hasher, in source order.
struct SpanHasher<'h, H: Hasher> {
  state: &'h mut H,
}

impl<'a, H: Hasher> Visit<'a> for SpanHasher<'_, H> {
  fn enter_node(&mut self, kind: stylex_oxc_ast::oxc::AstKind<'a>) {
    let span = stylex_oxc_ast::span::GetSpan::span(&kind);
    span.start.hash(self.state);
    span.end.hash(self.state);
  }
}

/// [`stable_hash_spanned`] for an arrow held outside an expression: its printed text, every
/// context and every span, in source order.
pub fn stable_hash_spanned_arrow(arrow: &ArrowFunctionExpression<'_>) -> u128 {
  let mut hasher = WideHasher::new();
  FALLBACK_TAG.hash(&mut hasher);
  stylex_oxc_ast::print::expression_node_text(arrow).hash(&mut hasher);
  let mut contexts = ContextHasher { state: &mut hasher };
  contexts.visit_arrow_function_expression(arrow);
  let mut spans = SpanHasher { state: &mut hasher };
  spans.visit_arrow_function_expression(arrow);
  hasher.finish_wide()
}

/// An expression held by reference that compares and hashes the way SWC's owned `Expr` did:
/// structurally, spans and contexts included. For keys and `PartialEq` of values that hold an
/// arena node.
#[derive(Clone, Copy)]
pub struct ExprKey<'a> {
  pub expr: &'a Expression<'a>,
  key: u128,
}

impl<'a> ExprKey<'a> {
  pub fn new(expr: &'a Expression<'a>) -> Self {
    Self {
      expr,
      key: stable_hash_spanned(expr),
    }
  }

  /// The 128-bit key.
  pub fn key(&self) -> u128 {
    self.key
  }
}

impl PartialEq for ExprKey<'_> {
  fn eq(&self, other: &Self) -> bool {
    self.key == other.key
  }
}

impl Eq for ExprKey<'_> {}

impl Hash for ExprKey<'_> {
  fn hash<H: Hasher>(&self, state: &mut H) {
    self.key.hash(state);
  }
}

impl std::fmt::Debug for ExprKey<'_> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    std::fmt::Debug::fmt(self.expr, f)
  }
}

/// SWC's `Expr == Expr` for two arena references: the same node, or the same code at the same
/// positions with the same contexts.
pub fn expr_eq(left: &Expression<'_>, right: &Expression<'_>) -> bool {
  std::ptr::eq(left, right) || stable_hash_spanned(left) == stable_hash_spanned(right)
}

/// SWC's `VarDeclarator::eq_ignore_span` as a key: the pattern (a plain binding by name and
/// context, any other pattern by its printed text and contexts), the type annotation, the
/// initializer's [`stable_hash_unspanned`] key and `definite`.
pub fn stable_hash_unspanned_declarator(declarator: &VariableDeclarator<'_>) -> u128 {
  stable_hash_unspanned_declarator_with_init(
    declarator,
    declarator.init.as_ref().map(stable_hash_unspanned),
  )
}

/// [`stable_hash_unspanned_declarator`] given the initializer's [`stable_hash_unspanned`] key,
/// for a caller that already holds it. A call initializer's key is its
/// [`stable_hash_unspanned_call`].
pub fn stable_hash_unspanned_declarator_with_init(
  declarator: &VariableDeclarator<'_>,
  init_key: Option<u128>,
) -> u128 {
  let mut hasher = WideHasher::new();
  match &declarator.id {
    BindingPattern::BindingIdentifier(binding) => {
      0u8.hash(&mut hasher);
      binding.name.as_str().hash(&mut hasher);
      binding.ctxt().hash(&mut hasher);
    },
    pattern => {
      1u8.hash(&mut hasher);
      let mut codegen = stylex_oxc_ast::codegen::Codegen::new();
      stylex_oxc_ast::codegen::Gen::print(
        pattern,
        &mut codegen,
        stylex_oxc_ast::codegen::Context::empty(),
      );
      codegen.into_source_text().hash(&mut hasher);
      let mut contexts = ContextHasher { state: &mut hasher };
      contexts.visit_binding_pattern(pattern);
    },
  }
  declarator.type_annotation.is_some().hash(&mut hasher);
  if let Some(annotation) = &declarator.type_annotation {
    let mut codegen = stylex_oxc_ast::codegen::Codegen::new();
    stylex_oxc_ast::codegen::Gen::print(
      annotation.as_ref(),
      &mut codegen,
      stylex_oxc_ast::codegen::Context::empty(),
    );
    codegen.into_source_text().hash(&mut hasher);
  }
  debug_assert_eq!(init_key.is_some(), declarator.init.is_some());
  init_key.hash(&mut hasher);
  declarator.definite.hash(&mut hasher);
  hasher.finish_wide()
}

/// Tags for the nodes whose hash must not depend on which enum holds them.
const CALL_TAG: u8 = 0xC0;
const STATIC_MEMBER_TAG: u8 = 0xC1;
const COMPUTED_MEMBER_TAG: u8 = 0xC2;
const PRIVATE_MEMBER_TAG: u8 = 0xC3;
const FALLBACK_TAG: u8 = 0xCF;

/// Creates a short base-62 hash of a string using murmur2.
pub fn create_short_hash(value: &str) -> String {
  let hash = murmur2_code_units(value) % (62u32.pow(5));
  to_base62(hash)
}

fn hash_expr_unspanned<H: Hasher>(expr: &Expression<'_>, state: &mut H) -> bool {
  match expr {
    Expression::StaticMemberExpression(member) => {
      return hash_static_member_unspanned(member, state);
    },
    Expression::ComputedMemberExpression(member) => {
      return hash_computed_member_unspanned(member, state);
    },
    Expression::PrivateFieldExpression(member) => {
      return hash_private_member_unspanned(member, state);
    },
    Expression::CallExpression(call) => {
      CALL_TAG.hash(state);
      return hash_call_expr_unspanned(call, state);
    },
    _ => {},
  }

  discriminant(expr).hash(state);

  match expr {
    Expression::ThisExpression(_) | Expression::Super(_) => true,
    Expression::ArrayExpression(array) => hash_array_lit_unspanned(array, state),
    Expression::ObjectExpression(object) => hash_object_lit_unspanned(object, state),
    Expression::UnaryExpression(unary) => hash_unary_expr_unspanned(unary, state),
    Expression::UpdateExpression(update) => hash_update_expr_unspanned(update, state),
    Expression::BinaryExpression(bin) => hash_bin_expr_unspanned(bin, state),
    Expression::LogicalExpression(logical) => hash_logical_expr_unspanned(logical, state),
    Expression::ConditionalExpression(cond) => hash_cond_expr_unspanned(cond, state),
    Expression::NewExpression(new_expr) => hash_new_expr_unspanned(new_expr, state),
    Expression::SequenceExpression(seq) => hash_seq_expr_unspanned(seq, state),
    Expression::Identifier(ident) => hash_ident_unspanned(ident, state),
    Expression::StringLiteral(str_lit) => hash_str_unspanned(str_lit, state),
    Expression::BooleanLiteral(bool_lit) => {
      bool_lit.value.hash(state);
      true
    },
    Expression::NullLiteral(_) => true,
    Expression::NumericLiteral(number) => hash_number_unspanned(number, state),
    Expression::BigIntLiteral(big_int) => hash_big_int_unspanned(big_int, state),
    Expression::RegExpLiteral(regex) => hash_regex_unspanned(regex, state),
    Expression::TemplateLiteral(tpl) => hash_tpl_unspanned(tpl, state),
    Expression::TaggedTemplateExpression(tagged_tpl) => {
      hash_tagged_tpl_unspanned(tagged_tpl, state)
    },
    Expression::ArrowFunctionExpression(arrow) => hash_arrow_expr_unspanned(arrow, state),
    Expression::YieldExpression(yield_expr) => hash_yield_expr_unspanned(yield_expr, state),
    Expression::ImportMeta(_) | Expression::NewTarget(_) => true,
    Expression::AwaitExpression(await_expr) => hash_expr_unspanned(&await_expr.argument, state),
    Expression::ParenthesizedExpression(paren) => hash_expr_unspanned(&paren.expression, state),
    Expression::ChainExpression(chain) => hash_chain_expr_unspanned(chain, state),
    Expression::StaticMemberExpression(_)
    | Expression::ComputedMemberExpression(_)
    | Expression::PrivateFieldExpression(_)
    | Expression::CallExpression(_) => true,
    Expression::AssignmentExpression(_)
    | Expression::FunctionExpression(_)
    | Expression::ClassExpression(_)
    | Expression::ImportExpression(_)
    | Expression::PrivateInExpression(_)
    | Expression::JSXElement(_)
    | Expression::JSXFragment(_)
    | Expression::TSAsExpression(_)
    | Expression::TSSatisfiesExpression(_)
    | Expression::TSTypeAssertion(_)
    | Expression::TSNonNullExpression(_)
    | Expression::TSInstantiationExpression(_)
    | Expression::V8IntrinsicExpression(_) => false,
  }
}

fn hash_array_lit_unspanned<H: Hasher>(array: &ArrayExpression<'_>, state: &mut H) -> bool {
  if array.elements.len() > MAX_UNSPANNED_HASH_COLLECTION_LEN {
    return false;
  }

  array.elements.len().hash(state);

  array.elements.iter().all(|element| match element {
    // A hole is SWC's `None` element.
    ArrayExpressionElement::Elision(_) => {
      false.hash(state);
      true
    },
    ArrayExpressionElement::SpreadElement(spread) => {
      true.hash(state);
      true.hash(state);
      hash_expr_unspanned(&spread.argument, state)
    },
    element => {
      true.hash(state);
      false.hash(state);
      hash_expr_unspanned(element.to_expression(), state)
    },
  })
}

fn hash_object_lit_unspanned<H: Hasher>(object: &ObjectExpression<'_>, state: &mut H) -> bool {
  if object.properties.len() > MAX_UNSPANNED_HASH_COLLECTION_LEN {
    return false;
  }

  object.properties.len().hash(state);

  object
    .properties
    .iter()
    .all(|prop| hash_prop_or_spread_unspanned(prop, state))
}

fn hash_unary_expr_unspanned<H: Hasher>(unary: &UnaryExpression<'_>, state: &mut H) -> bool {
  unary.operator.hash(state);
  hash_expr_unspanned(&unary.argument, state)
}

fn hash_update_expr_unspanned<H: Hasher>(update: &UpdateExpression<'_>, state: &mut H) -> bool {
  update.operator.hash(state);
  update.prefix.hash(state);

  match &update.argument {
    SimpleAssignmentTarget::AssignmentTargetIdentifier(ident) => {
      discriminant(&update.argument).hash(state);
      hash_ident_unspanned(ident, state)
    },
    SimpleAssignmentTarget::StaticMemberExpression(member) => {
      hash_static_member_unspanned(member, state)
    },
    SimpleAssignmentTarget::ComputedMemberExpression(member) => {
      hash_computed_member_unspanned(member, state)
    },
    SimpleAssignmentTarget::PrivateFieldExpression(member) => {
      hash_private_member_unspanned(member, state)
    },
    _ => false,
  }
}

fn hash_bin_expr_unspanned<H: Hasher>(bin: &BinaryExpression<'_>, state: &mut H) -> bool {
  bin.operator.hash(state);
  hash_expr_unspanned(&bin.left, state) && hash_expr_unspanned(&bin.right, state)
}

fn hash_logical_expr_unspanned<H: Hasher>(logical: &LogicalExpression<'_>, state: &mut H) -> bool {
  (logical.operator as u8).hash(state);
  hash_expr_unspanned(&logical.left, state) && hash_expr_unspanned(&logical.right, state)
}

fn hash_member_expr_unspanned<H: Hasher>(member: &MemberExpression<'_>, state: &mut H) -> bool {
  match member {
    MemberExpression::StaticMemberExpression(member) => hash_static_member_unspanned(member, state),
    MemberExpression::ComputedMemberExpression(member) => {
      hash_computed_member_unspanned(member, state)
    },
    MemberExpression::PrivateFieldExpression(member) => {
      hash_private_member_unspanned(member, state)
    },
  }
}

fn hash_static_member_unspanned<H: Hasher>(
  member: &StaticMemberExpression<'_>,
  state: &mut H,
) -> bool {
  STATIC_MEMBER_TAG.hash(state);
  member.optional.hash(state);
  hash_expr_unspanned(&member.object, state) && hash_ident_name_unspanned(&member.property, state)
}

fn hash_computed_member_unspanned<H: Hasher>(
  member: &ComputedMemberExpression<'_>,
  state: &mut H,
) -> bool {
  COMPUTED_MEMBER_TAG.hash(state);
  member.optional.hash(state);
  hash_expr_unspanned(&member.object, state) && hash_expr_unspanned(&member.expression, state)
}

fn hash_private_member_unspanned<H: Hasher>(
  member: &PrivateFieldExpression<'_>,
  state: &mut H,
) -> bool {
  PRIVATE_MEMBER_TAG.hash(state);
  member.optional.hash(state);
  member.field.name.as_str().hash(state);
  hash_expr_unspanned(&member.object, state)
}

fn hash_cond_expr_unspanned<H: Hasher>(cond: &ConditionalExpression<'_>, state: &mut H) -> bool {
  hash_expr_unspanned(&cond.test, state)
    && hash_expr_unspanned(&cond.consequent, state)
    && hash_expr_unspanned(&cond.alternate, state)
}

fn hash_call_expr_unspanned<H: Hasher>(call: &CallExpression<'_>, state: &mut H) -> bool {
  call.optional.hash(state);

  hash_expr_unspanned(&call.callee, state)
    && hash_arguments_unspanned(&call.arguments, state)
    && hash_none(&call.type_arguments, state)
}

fn hash_new_expr_unspanned<H: Hasher>(new_expr: &NewExpression<'_>, state: &mut H) -> bool {
  hash_expr_unspanned(&new_expr.callee, state)
    && hash_arguments_unspanned(&new_expr.arguments, state)
    && hash_none(&new_expr.type_arguments, state)
}

fn hash_arguments_unspanned<H: Hasher>(arguments: &[Argument<'_>], state: &mut H) -> bool {
  arguments.len().hash(state);

  arguments.iter().all(|argument| match argument {
    Argument::SpreadElement(spread) => {
      true.hash(state);
      hash_expr_unspanned(&spread.argument, state)
    },
    argument => {
      false.hash(state);
      hash_expr_unspanned(argument.to_expression(), state)
    },
  })
}

fn hash_seq_expr_unspanned<H: Hasher>(seq: &SequenceExpression<'_>, state: &mut H) -> bool {
  seq.expressions.len().hash(state);

  seq
    .expressions
    .iter()
    .all(|expr| hash_expr_unspanned(expr, state))
}

fn hash_tpl_unspanned<H: Hasher>(tpl: &TemplateLiteral<'_>, state: &mut H) -> bool {
  tpl.expressions.len().hash(state);

  tpl
    .expressions
    .iter()
    .all(|expr| hash_expr_unspanned(expr, state))
    && {
      tpl.quasis.len().hash(state);
      tpl
        .quasis
        .iter()
        .all(|quasi| hash_tpl_element_unspanned(quasi, state))
    }
}

fn hash_tagged_tpl_unspanned<H: Hasher>(
  tagged_tpl: &TaggedTemplateExpression<'_>,
  state: &mut H,
) -> bool {
  hash_expr_unspanned(&tagged_tpl.tag, state)
    && hash_none(&tagged_tpl.type_arguments, state)
    && hash_tpl_unspanned(&tagged_tpl.quasi, state)
}

fn hash_arrow_expr_unspanned<H: Hasher>(
  arrow: &ArrowFunctionExpression<'_>,
  state: &mut H,
) -> bool {
  arrow.ctxt().hash(state);
  arrow.r#async.hash(state);

  let params = &arrow.params;

  if params.rest.is_some() {
    return false;
  }

  params.items.len().hash(state);

  params.items.iter().all(|param| {
    // SWC's `Pat::Ident` with no annotation; any other pattern is left to the fallback.
    let BindingPattern::BindingIdentifier(ident) = &param.pattern else {
      return false;
    };
    ident.name.as_str().hash(state);
    ident.ctxt().hash(state);
    param.optional.hash(state);
    param.decorators.is_empty()
      && param.initializer.is_none()
      && hash_none(&param.type_annotation, state)
  }) && match &arrow.body {
    ArrowFunctionBody::FunctionBody(_) => false,
    body => hash_expr_unspanned(body.to_expression(), state),
  } && hash_none(&arrow.type_parameters, state)
    && hash_none(&arrow.return_type, state)
}

fn hash_yield_expr_unspanned<H: Hasher>(yield_expr: &YieldExpression<'_>, state: &mut H) -> bool {
  yield_expr.delegate.hash(state);
  yield_expr.argument.is_some().hash(state);

  match &yield_expr.argument {
    Some(argument) => hash_expr_unspanned(argument, state),
    None => true,
  }
}

fn hash_chain_expr_unspanned<H: Hasher>(chain: &ChainExpression<'_>, state: &mut H) -> bool {
  match &chain.expression {
    ChainElement::CallExpression(call) => {
      CALL_TAG.hash(state);
      hash_call_expr_unspanned(call, state)
    },
    ChainElement::TSNonNullExpression(_) => false,
    element => hash_member_expr_unspanned(element.to_member_expression(), state),
  }
}

fn hash_ident_unspanned<H: Hasher>(ident: &IdentifierReference<'_>, state: &mut H) -> bool {
  ident.ctxt().hash(state);
  ident.name.as_str().hash(state);
  true
}

fn hash_ident_name_unspanned<H: Hasher>(ident: &IdentifierName<'_>, state: &mut H) -> bool {
  ident.name.as_str().hash(state);
  true
}

fn hash_str_unspanned<H: Hasher>(str_lit: &StringLiteral<'_>, state: &mut H) -> bool {
  str_lit.value.as_bytes().hash(state);
  str_lit.raw.map(|raw| raw.as_str()).hash(state);
  true
}

fn hash_number_unspanned<H: Hasher>(number: &NumericLiteral<'_>, state: &mut H) -> bool {
  number.value.to_bits().hash(state);
  number.raw.map(|raw| raw.as_str()).hash(state);
  true
}

fn hash_big_int_unspanned<H: Hasher>(big_int: &BigIntLiteral<'_>, state: &mut H) -> bool {
  big_int.value.as_str().hash(state);
  big_int.raw.map(|raw| raw.as_str()).hash(state);
  true
}

fn hash_regex_unspanned<H: Hasher>(regex: &RegExpLiteral<'_>, state: &mut H) -> bool {
  regex.regex.pattern.text.as_str().hash(state);
  regex.regex.flags.bits().hash(state);
  true
}

fn hash_tpl_element_unspanned<H: Hasher>(element: &TemplateElement<'_>, state: &mut H) -> bool {
  element.tail.hash(state);
  element
    .value
    .cooked
    .map(|cooked| cooked.as_bytes())
    .hash(state);
  element.value.raw.as_str().hash(state);
  true
}

fn hash_prop_or_spread_unspanned<H: Hasher>(
  prop_or_spread: &ObjectPropertyKind<'_>,
  state: &mut H,
) -> bool {
  discriminant(prop_or_spread).hash(state);

  match prop_or_spread {
    ObjectPropertyKind::SpreadProperty(spread) => hash_expr_unspanned(&spread.argument, state),
    ObjectPropertyKind::ObjectProperty(prop) => {
      // Getters, setters and methods are SWC's `Prop::Getter`/`Setter`/`Method`.
      if prop.kind != PropertyKind::Init || prop.method {
        return false;
      }

      prop.shorthand.hash(state);

      if prop.shorthand {
        return match &prop.value {
          Expression::Identifier(ident) => hash_ident_unspanned(ident, state),
          _ => false,
        };
      }

      hash_prop_name_unspanned(&prop.key, prop.computed, state)
        && hash_expr_unspanned(&prop.value, state)
    },
  }
}

fn hash_prop_name_unspanned<H: Hasher>(
  key: &PropertyKey<'_>,
  computed: bool,
  state: &mut H,
) -> bool {
  computed.hash(state);

  if computed {
    return match key.as_expression() {
      Some(expr) => hash_expr_unspanned(expr, state),
      None => false,
    };
  }

  discriminant(key).hash(state);

  match key {
    PropertyKey::StaticIdentifier(ident) => hash_ident_name_unspanned(ident, state),
    PropertyKey::StringLiteral(str_lit) => hash_str_unspanned(str_lit, state),
    PropertyKey::NumericLiteral(number) => hash_number_unspanned(number, state),
    PropertyKey::BigIntLiteral(big_int) => hash_big_int_unspanned(big_int, state),
    _ => false,
  }
}

fn hash_none<T, H: Hasher>(value: &Option<T>, state: &mut H) -> bool {
  value.is_some().hash(state);
  value.is_none()
}

#[cfg(test)]
#[path = "tests/hash_test.rs"]
mod tests;
