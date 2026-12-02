use std::rc::Rc;

use rustc_hash::FxHashSet;
use stylex_oxc_ast::{AstBuilder, allocator::Allocator, ast::Expression as Expr};

use stylex_state::functions::FunctionMap;

/// The confidence of one fold and what it refused on.
///
/// A refusal's path is an arena clone owned by no tree, so the state carries the arena it
/// clones into.
#[derive(Clone)]
pub struct EvaluationState<'a> {
  pub confident: bool,
  pub deopt_path: Option<&'a Expr<'a>>,
  pub added_imports: FxHashSet<String>,
  pub functions: Rc<FunctionMap<'a>>,
  /// Lazily retained static inventory.
  pub memo_inventory: Option<stylex_state::seen_value::StaticMemoInventory<'a>>,
  pub deopt_reason: Option<String>,
  /// The arena of the file being compiled.
  pub allocator: &'a Allocator,
}

impl std::fmt::Debug for EvaluationState<'_> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("EvaluationState")
      .field("confident", &self.confident)
      .field("deopt_path", &self.deopt_path)
      .field("added_imports", &self.added_imports)
      .field("functions", &self.functions)
      .field("memo_inventory", &self.memo_inventory)
      .field("deopt_reason", &self.deopt_reason)
      .finish_non_exhaustive()
  }
}

impl<'a> EvaluationState<'a> {
  /// A fresh, confident state with no functions registered.
  pub fn new(allocator: &'a Allocator) -> Self {
    Self::with_functions(Rc::new(FunctionMap::default()), allocator)
  }

  pub fn static_memo_inventory(&mut self) -> stylex_state::seen_value::StaticMemoInventory<'a> {
    if let Some(inventory) = &self.memo_inventory
      && Rc::ptr_eq(inventory.owner(), &self.functions)
    {
      return inventory.clone();
    }
    let inventory = stylex_state::seen_value::StaticMemoInventory::new(Rc::clone(&self.functions))
      .expect("memo inventory must be a validated static context");
    self.memo_inventory = Some(inventory.clone());
    inventory
  }

  /// A fresh, confident state folding under `functions`.
  pub fn with_functions(functions: Rc<FunctionMap<'a>>, allocator: &'a Allocator) -> Self {
    EvaluationState {
      confident: true,
      deopt_path: None,
      added_imports: FxHashSet::default(),
      deopt_reason: None,
      functions,
      memo_inventory: None,
      allocator,
    }
  }

  /// A builder over the state's arena.
  #[inline]
  pub fn builder(&self) -> AstBuilder<'a> {
    AstBuilder::new(self.allocator)
  }
}
