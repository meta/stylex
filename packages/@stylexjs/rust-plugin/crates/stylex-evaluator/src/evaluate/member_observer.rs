use super::*;
use rustc_hash::FxHashMap;
use std::{cell::RefCell, rc::Rc};
use stylex_oxc_ast::visit::{Visit, walk};
/// Told of each member read off a value. The native engine's observer slot is `'static`, so the
/// observer is too, and it takes values of any arena.
pub type MemberReadObserver = Rc<dyn for<'v, 'a> Fn(&'v EvaluateResultValue<'a>, &'v str)>;
struct ObservedReads {
  observer: MemberReadObserver,
  paths: RefCell<FxHashMap<u128, bool>>,
}
pub fn with_member_read_observer<T>(
  observer: MemberReadObserver,
  operation: impl FnOnce() -> T,
) -> T {
  stylex_js::native::with_scoped_read_observer(
    Rc::new(ObservedReads {
      observer,
      paths: RefCell::default(),
    }),
    operation,
  )
}
pub(super) fn active() -> bool {
  stylex_js::native::scoped_read_observer::<ObservedReads>().is_some()
}
pub(super) fn notify(receiver: &EvaluateResultValue<'_>, key: &str) {
  if let Some(reads) = stylex_js::native::scoped_read_observer::<ObservedReads>() {
    (reads.observer)(receiver, key);
  }
}
/// Preserve pure AST memoization.
pub(super) fn needs_events(path: &Expr<'_>, key: u128) -> bool {
  let Some(reads) = stylex_js::native::scoped_read_observer::<ObservedReads>() else {
    return false;
  };
  if let Some(found) = reads.paths.borrow().get(&key).copied() {
    return found;
  }
  struct Gets {
    found: bool,
    depth: usize,
    nodes: usize,
  }
  impl<'a> Visit<'a> for Gets {
    fn visit_expression(&mut self, expr: &Expr<'a>) {
      if self.found {
        return;
      }
      if self.depth >= 96 || self.nodes >= stylex_js::native::MAX_FUEL {
        self.found = true;
        return;
      }
      self.nodes += 1;
      if expr.is_member_expression()
        || matches!(expr, Expr::CallExpression(_) | Expr::ChainExpression(_))
      {
        self.found = true;
        return;
      }
      if matches!(
        expr,
        Expr::ArrowFunctionExpression(_) | Expr::FunctionExpression(_)
      ) {
        return;
      }
      self.depth += 1;
      walk::walk_expression(self, expr);
      self.depth -= 1;
    }
  }
  let mut gets = Gets {
    found: false,
    depth: 0,
    nodes: 0,
  };
  gets.visit_expression(path);
  reads.paths.borrow_mut().insert(key, gets.found);
  gets.found
}
