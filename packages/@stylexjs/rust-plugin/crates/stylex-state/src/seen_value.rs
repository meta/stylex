use crate::{evaluate_result_value::EvaluateResultValue, functions::FunctionMap};
use std::{
  hash::{Hash, Hasher},
  rc::Rc,
};
use stylex_oxc_ast::{ast::Expression, span::Span};

/// A retained, exact static inventory.
#[derive(Clone, Debug)]
pub struct StaticMemoInventory<'a>(Rc<FunctionMap<'a>>);
impl<'a> StaticMemoInventory<'a> {
  pub fn new(functions: Rc<FunctionMap<'a>>) -> Option<Self> {
    functions
      .is_static_memo_context()
      .then_some(Self(functions))
  }
  pub fn owner(&self) -> &Rc<FunctionMap<'a>> {
    &self.0
  }
}
impl PartialEq for StaticMemoInventory<'_> {
  fn eq(&self, other: &Self) -> bool {
    Rc::ptr_eq(&self.0, &other.0) || self.0.same_memo_inventory(&other.0)
  }
}
impl Eq for StaticMemoInventory<'_> {}
impl Hash for StaticMemoInventory<'_> {
  fn hash<H: Hasher>(&self, state: &mut H) {
    self.0.disable_imports.hash(state);
    self.0.identifiers.len().hash(state);
    self.0.member_expressions.len().hash(state);
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemoExpressionKey {
  SubtreeHash(u128),
  /// Logical id assigned independently of addresses, with an immutable witness.
  RetainedInitializer(u64),
}

/// Exact semantic context, not a compressed fingerprint.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MemoContext<'a> {
  pub inventory: StaticMemoInventory<'a>,
  pub characters: usize,
  pub entries: usize,
  pub depth: usize,
  pub span: Span,
  pub execution_position: Option<u32>,
  pub host_epoch: u64,
  pub host_revision: u64,
  pub model_epoch: u64,
  pub rule_epoch: u64,
  pub input_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SeenKey<'a> {
  pub subtree: MemoExpressionKey,
  pub context: MemoContext<'a>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeenValue<'a> {
  /// Structural confirmation for fallback hashes.
  /// An arena clone owned by no tree.
  pub expression: Option<ExprRef<'a>>,
  pub value: Option<EvaluateResultValue<'a>>,
  pub resolved: bool,
}

/// An expression held by reference, compared as SWC's owned `Rc<Expr>` was: as a node, spans
/// and contexts included.
#[derive(Clone, Copy, Debug)]
pub struct ExprRef<'a>(pub &'a Expression<'a>);

impl PartialEq for ExprRef<'_> {
  fn eq(&self, other: &Self) -> bool {
    stylex_utils::hash::expr_eq(self.0, other.0)
  }
}

impl<'a> std::ops::Deref for ExprRef<'a> {
  type Target = Expression<'a>;

  fn deref(&self) -> &Self::Target {
    self.0
  }
}
