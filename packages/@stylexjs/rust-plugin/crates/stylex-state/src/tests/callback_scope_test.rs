use std::{cell::Cell, rc::Rc};

use stylex_oxc_ast::allocator::Allocator;
use stylex_structures::stylex_env::HostValue;

use super::{CALLBACK_SCOPE_ENDED, with_callback_scope};

#[test]
fn a_callback_runs_during_its_scope_and_refuses_after() {
  let allocator = Allocator::default();
  let text: &str = allocator.alloc_str("borrowed from the arena");
  let calls = Rc::new(Cell::new(0));
  let registered = with_callback_scope(&allocator, |scope| {
    let seen = Rc::clone(&calls);
    let function = scope.register(Rc::new(move |_this, _args| {
      seen.set(seen.get() + 1);
      Ok(HostValue::String(text.to_owned()))
    }));
    // During the transform: runs and reads arena memory.
    let result = function(&HostValue::Undefined, &[]).expect("the scope is open");
    assert_eq!(result, HostValue::String("borrowed from the arena".to_owned()));
    function
  });
  assert_eq!(calls.get(), 1);
  // After the transform: refuses without running the callback.
  let failure = registered(&HostValue::Undefined, &[]).expect_err("the scope has ended");
  assert_eq!(failure.error.message, CALLBACK_SCOPE_ENDED);
  assert_eq!(calls.get(), 1);
}

#[test]
fn ending_a_scope_drops_its_callbacks_inside_it() {
  struct Probe(Rc<Cell<bool>>);
  impl Drop for Probe {
    fn drop(&mut self) {
      self.0.set(true);
    }
  }
  let allocator = Allocator::default();
  let dropped = Rc::new(Cell::new(false));
  with_callback_scope(&allocator, |scope| {
    let probe = Probe(Rc::clone(&dropped));
    let _function = scope.register(Rc::new(move |_this, _args| {
      let _ = &probe;
      Ok(HostValue::Undefined)
    }));
    assert!(!dropped.get());
  });
  assert!(dropped.get());
}

#[test]
fn scopes_nest_and_each_refuses_once_it_ends() {
  let allocator = Allocator::default();
  with_callback_scope(&allocator, |outer| {
    let outer_function = outer.register(Rc::new(|_this, _args| Ok(HostValue::Bool(true))));
    let inner_function = with_callback_scope(&allocator, |inner| {
      let function = inner.register(Rc::new(|_this, _args| Ok(HostValue::Bool(false))));
      assert_eq!(function(&HostValue::Undefined, &[]).ok(), Some(HostValue::Bool(false)));
      function
    });
    assert!(inner_function(&HostValue::Undefined, &[]).is_err());
    assert_eq!(
      outer_function(&HostValue::Undefined, &[]).ok(),
      Some(HostValue::Bool(true))
    );
  });
}

#[test]
fn registering_after_the_scope_ended_refuses() {
  let allocator = Allocator::default();
  let scope = with_callback_scope(&allocator, |scope| scope);
  assert!(!scope.is_open());
  let function = scope.register(Rc::new(|_this, _args| Ok(HostValue::Null)));
  assert!(function(&HostValue::Undefined, &[]).is_err());
}

#[test]
fn a_scope_ends_when_its_transform_unwinds() {
  let allocator = Allocator::default();
  let mut kept = None;
  let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    with_callback_scope(&allocator, |scope| {
      kept = Some(scope.register(Rc::new(|_this, _args| Ok(HostValue::Null))));
      panic!("the transform failed");
    })
  }));
  assert!(unwound.is_err());
  let function = kept.expect("registered before the failure");
  assert!(function(&HostValue::Undefined, &[]).is_err());
}
