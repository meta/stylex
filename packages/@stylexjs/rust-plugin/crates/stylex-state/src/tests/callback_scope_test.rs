use std::{cell::Cell, rc::Rc};

use stylex_oxc_ast::allocator::Allocator;
use stylex_structures::stylex_env::HostValue;

use super::with_callback_scope;

#[test]
fn a_callback_runs_during_and_after_its_transform() {
  let arena = Rc::new(Allocator::default());
  let calls = Rc::new(Cell::new(0));
  let registered = with_callback_scope(&arena, |allocator, scope| {
    let text: &str = allocator.alloc_str("borrowed from the arena");
    let seen = Rc::clone(&calls);
    let function = scope.register(Rc::new(move |_this, _args| {
      seen.set(seen.get() + 1);
      Ok(HostValue::String(text.to_owned()))
    }));
    // During the transform.
    let result = function(&HostValue::Undefined, &[]).expect("callable");
    assert_eq!(
      result,
      HostValue::String("borrowed from the arena".to_owned())
    );
    function
  });
  // After the transform, even with the caller's handle on the arena gone.
  drop(arena);
  let result = registered(&HostValue::Undefined, &[]).expect("still callable");
  assert_eq!(
    result,
    HostValue::String("borrowed from the arena".to_owned())
  );
  assert_eq!(calls.get(), 2);
}

#[test]
fn the_arena_is_freed_once_every_function_is_dropped() {
  let arena = Rc::new(Allocator::default());
  let weak = Rc::downgrade(&arena);
  let (first, second) = with_callback_scope(&arena, |allocator, scope| {
    let value: &u32 = allocator.alloc(7);
    let first = scope.register(Rc::new(move |_this, _args| {
      Ok(HostValue::Number(*value as f64))
    }));
    let second = scope.register(Rc::new(|_this, _args| Ok(HostValue::Null)));
    (first, second)
  });
  drop(arena);
  // The functions keep the arena.
  assert!(weak.upgrade().is_some());
  assert_eq!(
    first(&HostValue::Undefined, &[]).ok(),
    Some(HostValue::Number(7.0))
  );
  drop(first);
  assert!(weak.upgrade().is_some());
  drop(second);
  // Every holder is gone: the arena is freed.
  assert!(weak.upgrade().is_none());
}

#[test]
fn an_arena_nothing_escaped_from_can_be_reset_for_reuse() {
  let mut arena = Rc::new(Allocator::default());
  with_callback_scope(&arena, |allocator, _scope| {
    allocator.alloc_str("scratch");
  });
  // No function holds it: the caller gets it back to reset.
  Rc::get_mut(&mut arena).expect("unique").reset();
  // A function that escaped makes it shared: no reset.
  let kept = with_callback_scope(&arena, |_allocator, scope| {
    scope.register(Rc::new(|_this, _args| Ok(HostValue::Null)))
  });
  assert!(Rc::get_mut(&mut arena).is_none());
  drop(kept);
  assert!(Rc::get_mut(&mut arena).is_some());
}

#[test]
fn nested_transforms_keep_their_own_arenas() {
  let outer = Rc::new(Allocator::default());
  let inner = Rc::new(Allocator::default());
  let inner_weak = Rc::downgrade(&inner);
  let (outer_function, inner_function) = with_callback_scope(&outer, |allocator, scope| {
    let outer_text: &str = allocator.alloc_str("outer");
    let inner_function = with_callback_scope(&inner, |allocator, scope| {
      let inner_text: &str = allocator.alloc_str("inner");
      scope.register(Rc::new(move |_this, _args| {
        Ok(HostValue::String(inner_text.into()))
      }))
    });
    let outer_function = scope.register(Rc::new(move |_this, _args| {
      Ok(HostValue::String(outer_text.into()))
    }));
    (outer_function, inner_function)
  });
  drop((outer, inner));
  assert_eq!(
    inner_function(&HostValue::Undefined, &[]).ok(),
    Some(HostValue::String("inner".into()))
  );
  assert_eq!(
    outer_function(&HostValue::Undefined, &[]).ok(),
    Some(HostValue::String("outer".into()))
  );
  drop(inner_function);
  assert!(inner_weak.upgrade().is_none());
}
