//! Compiler callbacks a JavaScript host may call while a transform runs.
//!
//! The evaluator hands the host a function for a compiler callback (an arrow
//! the code under compilation passes to a host function). The host holds it
//! as a `'static` function, but the callback borrows the transform's arena
//! (its body, its captured scope and the states it runs in). A
//! [`CallbackScope`] makes that sound:
//!
//! - [`with_callback_scope`] opens a scope for the duration of a closure that
//!   borrows the arena (`'a`), and ends it when the closure returns or
//!   unwinds. Nothing can keep a scope open past that point.
//! - [`CallbackScope::register`] takes a callback that lives at least as long
//!   as the arena (`+ 'a`) and keeps it in the scope. The host gets a
//!   `'static` function that holds only the scope's id and the callback's
//!   index.
//! - Calling that function looks the scope up first. While the scope is open
//!   the callback runs; once it has ended (the transform returned) the call
//!   fails with [`CALLBACK_SCOPE_ENDED`] and nothing borrowed is touched.
//! - Ending a scope drops its callbacks, inside the closure, so their
//!   destructors run while the arena is still alive.
//!
//! Scopes are per thread (the host calls compiler functions on the compiler
//! thread) and nest: a transform started by a host callback opens its own.

use std::{
  cell::RefCell,
  marker::PhantomData,
  rc::Rc,
  sync::atomic::{AtomicU64, Ordering},
};

use stylex_oxc_ast::allocator::Allocator;
use stylex_structures::stylex_env::{
  HostCallbackFailure, HostCausalFunction, HostError, HostValue,
};

/// The message a compiler callback refuses with once its transform returned.
pub const CALLBACK_SCOPE_ENDED: &str =
  "A StyleX compiler callback cannot be called after its transform has returned.";

type Callback<'a> = dyn Fn(&HostValue, &[HostValue]) -> Result<HostValue, HostCallbackFailure> + 'a;

struct Scope {
  id: u64,
  /// Callbacks with their lifetime erased to `'static` (see [`CallbackScope::register`]).
  callbacks: Vec<Rc<Callback<'static>>>,
}

thread_local! {
  static SCOPES: RefCell<Vec<Scope>> = const { RefCell::new(Vec::new()) };
}

static NEXT_SCOPE: AtomicU64 = AtomicU64::new(1);

/// An open callback scope over an arena that lives for `'a`. Copy it freely;
/// registering through it after the scope ended gives a refusing function.
#[derive(Clone, Copy, Debug)]
pub struct CallbackScope<'a> {
  id: u64,
  /// Invariant in `'a`, so a scope for one arena is never taken for a longer one.
  _arena: PhantomData<fn(&'a ()) -> &'a ()>,
}

/// Runs `work` with a callback scope open over `arena`. The scope ends, and its callbacks are
/// dropped, when `work` returns or unwinds.
pub fn with_callback_scope<'a, R>(
  _arena: &'a Allocator,
  work: impl FnOnce(CallbackScope<'a>) -> R,
) -> R {
  struct End(u64);
  impl Drop for End {
    fn drop(&mut self) {
      let ended = SCOPES.with(|scopes| {
        let mut scopes = scopes.borrow_mut();
        scopes
          .iter()
          .position(|scope| scope.id == self.0)
          .map(|index| scopes.remove(index))
      });
      // Dropped outside the borrow: a callback's destructor may reach the scopes.
      drop(ended);
    }
  }

  let id = NEXT_SCOPE.fetch_add(1, Ordering::Relaxed);
  SCOPES.with(|scopes| {
    scopes.borrow_mut().push(Scope {
      id,
      callbacks: Vec::new(),
    })
  });
  let _end = End(id);
  work(CallbackScope {
    id,
    _arena: PhantomData,
  })
}

fn refusal(message: &str) -> HostCallbackFailure {
  HostCallbackFailure {
    error: HostError {
      message: message.to_owned(),
    },
    cause: None,
  }
}

impl<'a> CallbackScope<'a> {
  /// Whether the scope is still open.
  pub fn is_open(self) -> bool {
    SCOPES.with(|scopes| scopes.borrow().iter().any(|scope| scope.id == self.id))
  }

  /// A `'static` function the host may hold for `callback`: it runs `callback` while the
  /// scope is open and refuses with [`CALLBACK_SCOPE_ENDED`] after.
  pub fn register(self, callback: Rc<Callback<'a>>) -> HostCausalFunction {
    // SAFETY: only the lifetime changes. The erased callback is reachable in two places: the
    // scope's list, which `with_callback_scope` empties (dropping it) before its closure
    // returns or unwinds, and a clone a call below takes from that list and drops before the
    // call returns. Calls find the callback through the open scope only, so it never runs and
    // is never dropped after the scope ended. The scope is open only during
    // `with_callback_scope`'s closure, which runs within `'a` (the closure borrows the arena
    // for `'a`), and `callback` lives at least as long as `'a`.
    let callback: Rc<Callback<'static>> =
      unsafe { std::mem::transmute::<Rc<Callback<'a>>, Rc<Callback<'static>>>(callback) };
    let id = self.id;
    let index = SCOPES.with(|scopes| {
      let mut scopes = scopes.borrow_mut();
      let scope = scopes.iter_mut().find(|scope| scope.id == id)?;
      scope.callbacks.push(callback);
      Some(scope.callbacks.len() - 1)
    });
    let Some(index) = index else {
      // The scope ended already: the callback was dropped above (still within `'a`).
      return Rc::new(|_this, _args| Err(refusal(CALLBACK_SCOPE_ENDED)));
    };
    Rc::new(move |this, args| {
      let callback = SCOPES.with(|scopes| {
        scopes
          .borrow()
          .iter()
          .find(|scope| scope.id == id)
          .map(|scope| Rc::clone(&scope.callbacks[index]))
      });
      match callback {
        Some(callback) => callback(this, args),
        None => Err(refusal(CALLBACK_SCOPE_ENDED)),
      }
    })
  }
}

#[cfg(test)]
#[path = "tests/callback_scope_test.rs"]
mod tests;
