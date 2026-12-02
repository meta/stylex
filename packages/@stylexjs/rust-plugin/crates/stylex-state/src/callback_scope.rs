//! Compiler callbacks a JavaScript host holds past the transform.
//!
//! The evaluator hands the host a function for a compiler callback (an arrow
//! the code under compilation passes to a host function). The host keeps it
//! as a `'static` function and may call it during the transform or long
//! after, as the Babel plugin allows. The callback borrows the transform's
//! arena (its body, its captured scope, the states it runs in), so the arena
//! must outlive the function. A [`CallbackScope`] arranges that:
//!
//! - [`with_callback_scope`] runs the transform with the arena (an
//!   `Rc<Allocator>`) under a lifetime `'a` that the closure cannot name
//!   (`for<'a>`). Only the arena's memory, and `'static` data, can be borrowed
//!   for `'a`: nothing on any stack can be proven to outlive it.
//! - [`CallbackScope::register`] takes a callback that lives for `'a` and gives
//!   the host a `'static` function holding the callback and a clone of the
//!   arena's `Rc`. The arena is freed when the transform and every such
//!   function are gone (JavaScript dropped them).
//!
//! # Invariant
//!
//! The arena is never reset or dropped while a function holds it: a caller
//! may reset it only through `Rc::get_mut`, which fails while any clone is
//! alive. The transform does not touch the program after it returns, so the
//! nodes a callback borrows keep their values.

use std::{marker::PhantomData, rc::Rc};

use stylex_oxc_ast::allocator::Allocator;
use stylex_structures::stylex_env::{HostCallbackFailure, HostCausalFunction, HostValue};

type Callback<'a> =
  dyn Fn(&HostValue, &[HostValue]) -> Result<HostValue, HostCallbackFailure> + 'a;

/// Where a transform's compiler callbacks get the arena they keep alive.
#[derive(Clone)]
pub struct CallbackScope<'a> {
  arena: Rc<Allocator>,
  /// Invariant in `'a`, so a scope for one arena lifetime is never taken for another.
  _arena: PhantomData<fn(&'a ()) -> &'a ()>,
}

impl std::fmt::Debug for CallbackScope<'_> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str("CallbackScope")
  }
}

/// Runs `work` over the arena behind `arena`, borrowed for a lifetime `work` cannot name, with
/// a scope that registers callbacks borrowing it.
pub fn with_callback_scope<R>(
  arena: &Rc<Allocator>,
  work: impl for<'a> FnOnce(&'a Allocator, CallbackScope<'a>) -> R,
) -> R {
  let scope = CallbackScope {
    arena: Rc::clone(arena),
    _arena: PhantomData,
  };
  work(arena, scope)
}

/// A registered callback and the arena it borrows. Fields drop in order: the callback first,
/// while the arena is still alive.
struct Held {
  callback: Rc<Callback<'static>>,
  _arena: Rc<Allocator>,
}

impl<'a> CallbackScope<'a> {
  /// A `'static` function the host may hold for `callback`, callable for as long as the host
  /// keeps it. It keeps the arena alive.
  pub fn register(&self, callback: Rc<Callback<'a>>) -> HostCausalFunction {
    // SAFETY: only the lifetime changes. `callback` borrows nothing but the arena and
    // `'static` data: `'a` comes from `with_callback_scope`'s `for<'a>` closure, which no
    // other borrow can be proven to outlive. `Held` keeps the arena's `Rc` alive for as long
    // as the callback exists and drops the callback first. The arena's memory is never reset
    // or freed while that `Rc` is alive (see the module's invariant).
    let callback: Rc<Callback<'static>> =
      unsafe { std::mem::transmute::<Rc<Callback<'a>>, Rc<Callback<'static>>>(callback) };
    let held = Held {
      callback,
      _arena: Rc::clone(&self.arena),
    };
    // The closure must own all of `held`: naming only `held.callback` would
    // capture that field alone (disjoint capture) and drop the arena here.
    Rc::new(move |this, args| {
      let held = &held;
      (held.callback)(this, args)
    })
  }

  /// How many holders the arena has (the transform's own, the scopes and the functions the
  /// host holds), for tests.
  pub fn arena_holders(&self) -> usize {
    Rc::strong_count(&self.arena)
  }
}

#[cfg(test)]
#[path = "tests/callback_scope_test.rs"]
mod tests;
