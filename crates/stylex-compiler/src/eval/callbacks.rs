//! Bridge between the evaluator and optional host callbacks.

use super::*;

/// Calls a JS function by id with evaluated arguments. Built by the host from the napi callback.
pub type JsCaller<'a> = dyn Fn(u32, &[Val]) -> Result<Val, String> + 'a;

thread_local! {
  static JS_CALLER: std::cell::Cell<Option<*const JsCaller<'static>>> =
    const { std::cell::Cell::new(None) };
}

/// Runs `f` with `caller` installed for this thread. Restores the previous one, even on unwind.
pub fn with_js_caller<R>(caller: &JsCaller<'_>, f: impl FnOnce() -> R) -> R {
  struct Reset(Option<*const JsCaller<'static>>);
  impl Drop for Reset {
    fn drop(&mut self) {
      JS_CALLER.with(|c| c.set(self.0));
    }
  }
  // SAFETY: the pointer is only dereferenced inside `f`, which `caller` outlives.
  let ptr: *const JsCaller<'static> = unsafe { std::mem::transmute(caller as *const JsCaller<'_>) };
  let _reset = Reset(JS_CALLER.with(|c| c.replace(Some(ptr))));
  f()
}

thread_local! {
  /// Evaluators waiting on a JS callback, innermost last, by id.
  static LIVE: RefCell<Vec<(u32, *mut ())>> = const { RefCell::new(Vec::new()) };
}

pub(super) struct Live;

impl Live {
  pub(super) fn push(id: u32, eval: *mut ()) -> Live {
    LIVE.with(|l| l.borrow_mut().push((id, eval)));
    Live
  }
}

impl Drop for Live {
  fn drop(&mut self) {
    LIVE.with(|l| l.borrow_mut().pop());
  }
}

/// Runs closure `idx` of evaluator `owner` for a JS callback. The evaluator waits up the stack.
pub fn call_closure(owner: u32, idx: u32, args: Vec<Val>) -> Result<Val, String> {
  let Some(ptr) = LIVE.with(|l| {
    l.borrow()
      .iter()
      .rev()
      .find(|(id, _)| *id == owner)
      .map(|&(_, p)| p)
  }) else {
    return Err("A function from a StyleX file can only be called while the file compiles.".into());
  };
  // SAFETY: the evaluator is suspended in `call_value`, waiting on the callback that runs
  // this, and touches nothing of its own until the callback returns. Only lifetimes change.
  let eval = unsafe { &mut *ptr.cast::<Eval<'static, 'static, 'static>>() };
  eval
    .call_value(&Val::Closure(owner, idx), args)
    .map_err(|e| e.msg)
}

/// The id js/main.js reads as a request on a host value, not a function to call.
pub const HOST_OP: u32 = u32::MAX;

/// A request on host values, answered by js/main.js: `["get", id, key]`, `["string", id]`,
/// or `["static", "Object", name, ...args]` with the live values.
pub fn host_op(args: &[Val]) -> Res<Val> {
  match call_js(HOST_OP, args) {
    Some(Ok(v)) => Ok(v),
    Some(Err(msg)) => Err(builtins::thrown(msg)),
    None => Err(builtins::thrown(
      "host values need the JS host callback (js/main.js callJs)".into(),
    )),
  }
}

/// `String(value)` for a host value.
pub fn host_string(id: u32) -> String {
  match host_op(&[Val::Str("string".into()), Val::Num(f64::from(id))]) {
    Ok(Val::Str(s)) => s,
    _ => "[object Object]".into(),
  }
}

/// Calls JS function `id`. `None` when no caller is installed.
pub fn call_js(id: u32, args: &[Val]) -> Option<Result<Val, String>> {
  let ptr = JS_CALLER.with(std::cell::Cell::get)?;
  // SAFETY: see `with_js_caller`.
  Some(unsafe { (*ptr)(id, args) })
}
