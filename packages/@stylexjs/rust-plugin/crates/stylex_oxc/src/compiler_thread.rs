//! Each JS thread gets a compiler thread with a 512 MiB stack, since transforms recurse deeply.
//! JS callbacks run on the JS thread while it waits. Nested transforms run on the waiting thread.

use std::cell::RefCell;
use std::sync::{Arc, mpsc};

use napi::sys;
use napi::{Env, Error, Result, Status};
use serde_json::Value;

use crate::fx::HashMap;
use crate::host::{self, TransformOutput};
use crate::options::Opts;
use crate::value::Val;

/// Reserved (not committed) stack of a compiler thread.
pub const COMPILER_STACK_SIZE: usize = 512 * 1024 * 1024;

/// JS stack an operation needs left, else it throws V8's RangeError. V8 misses native frames.
pub const MIN_JS_THREAD_STACK: usize = 256 * 1024;

pub fn ensure_js_stack() -> Result<()> {
  match stacker::remaining_stack() {
    Some(left) if left < MIN_JS_THREAD_STACK => Err(Error::new(
      Status::GenericFailure,
      "Maximum call stack size exceeded",
    )),
    _ => Ok(()),
  }
}

pub enum Outcome {
  Output(TransformOutput),
  Json(Value),
}

/// The work of one operation. Everything in it is `Send`.
pub enum Work {
  /// `Compiler.transform`, with options by compiler id.
  Transform {
    compiler: u64,
    /// Replaces the options' `classNamePrefix` for this file.
    prefix: Option<String>,
    options: Arc<Value>,
    code: String,
    filename: Option<String>,
    syntax_hint: Option<String>,
    input_source_map: Option<String>,
    /// Printed-to-original lines for debug data (`Opts::line_map`), flat triples.
    line_map: Option<Vec<u32>>,
    /// Babel already parsed the text (`Opts::host_parsed`).
    host_parsed: bool,
    /// The input or the options have lone surrogates (`host::run_lone`).
    lone: bool,
    /// The input or the options have characters in the mapped range.
    mapped: bool,
  },
  /// The plain `transformSync(code, options)` export.
  Json { code: String, options: Value },
  /// A JS callback calls a closure from the compiled file. Runs on the waiting compiler thread.
  Closure { owner: u32, idx: u32, args: String },
}

pub enum Job {
  Run {
    work: Work,
    has_callback: bool,
    sender: mpsc::Sender<ToJs>,
  },
  /// A `Compiler` was garbage-collected: drop its parsed options.
  Forget(u64),
}

/// Compiler thread -> JS thread, on the channel of one operation.
pub enum ToJs {
  /// Call JS function `id` with these bridge-JSON arguments and answer on the channel.
  Call(u32, String, mpsc::Sender<Reply>),
  Done(std::result::Result<Outcome, String>),
}

/// JS thread -> compiler thread, while the compiler waits on a callback.
pub enum Reply {
  Value(std::result::Result<String, String>),
  /// An operation JS started inside the callback. Runs before the reply.
  Nested(Job),
}

struct CompilerThread {
  jobs: mpsc::Sender<Job>,
}

impl CompilerThread {
  fn spawn() -> Result<Self> {
    let (jobs, queue) = mpsc::channel::<Job>();
    std::thread::Builder::new()
      .name("stylex-oxc-compiler".to_owned())
      .stack_size(COMPILER_STACK_SIZE)
      .spawn(move || {
        LIVE_THREADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        while let Ok(job) = recv_spinning(&queue, SPIN) {
          run_job(job);
        }
        LIVE_THREADS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
      })
      .map_err(|_| {
        Error::new(
          Status::GenericFailure,
          "could not start the StyleX compiler thread",
        )
      })?;
    Ok(Self { jobs })
  }
}

thread_local! {
  /// JS thread: its compiler thread, started on first use.
  static WORKER: RefCell<Option<CompilerThread>> = const { RefCell::new(None) };
  /// JS thread: reply channels of the callbacks being served, innermost last.
  static PENDING: RefCell<Vec<mpsc::Sender<Reply>>> = const { RefCell::new(Vec::new()) };
  /// Compiler thread: parsed options per compiler. `None` while a transform has them out.
  static OPTS: RefCell<HashMap<u64, Option<Opts>>> = RefCell::new(HashMap::default());
}

/// Starts the compiler thread while the addon loads, so it is ready by the first transform.
#[cfg(not(test))]
#[napi_derive::module_init]
fn prestart() {
  let _ = WORKER.try_with(|w| {
    if let Ok(mut w) = w.try_borrow_mut()
      && w.is_none()
    {
      *w = CompilerThread::spawn().ok();
      if let Some(t) = w.as_ref() {
        warm_up(t);
      }
    }
  });
}

/// Warm-up files compiled while JS loads. Results are dropped and the caches are keyed by value.
#[cfg(not(test))]
fn warm_up(t: &CompilerThread) {
  const STYLES: &str = "import * as stylex from '@stylexjs/stylex';\n\
    const k = stylex.keyframes({ from: { opacity: 0 }, to: { opacity: 1, transform: 'scale(1.5)' } });\n\
    const s = stylex.create({\n\
      r: { color: { default: 'blue', ':hover': 'red', '@media (min-width: 600px)': '#fff' },\n\
        marginInline: 8, padding: '1px 2px', animationName: k, fontSize: 16, lineHeight: 1.5,\n\
        transition: 'opacity .2s ease-in-out', backgroundColor: 'rgb(0 0 0 / 50%)' },\n\
      d: (w) => ({ width: w, '::before': { content: '\"\"' } }),\n\
    });\n\
    export function C(props) { return <div {...stylex.props(s.r, props.on && s.d(4))} />; }\n";
  const VARS: &str = "import * as stylex from '@stylexjs/stylex';\n\
    export const v = stylex.defineVars({ c: 'red', s: { default: '4px', '@media (min-width: 600px)': '8px' } });\n";
  for (code, filename) in [
    (STYLES, "/oxs-warm-up.js"),
    (VARS, "/oxs-warm-up.stylex.js"),
  ] {
    let (sender, _) = mpsc::channel();
    let _ = t.jobs.send(Job::Run {
      work: Work::Json {
        code: code.to_owned(),
        options: serde_json::json!({ "filename": filename, "unstable_moduleResolution": { "type": "haste" } }),
      },
      has_callback: false,
      sender,
    });
  }
}

fn gone() -> Error {
  Error::new(Status::GenericFailure, "the StyleX compiler thread is gone")
}

/// Hands `job` to this JS thread's compiler thread: to the callback it waits on, if any.
pub fn submit(job: Job) -> Result<()> {
  if let Some(reply) = PENDING.with(|p| p.borrow().last().cloned()) {
    return reply.send(Reply::Nested(job)).map_err(|_| gone());
  }
  WORKER.with(|w| {
    let mut w = w.borrow_mut();
    let t = match w.take() {
      Some(t) => t,
      None => CompilerThread::spawn()?,
    };
    let t = match t.jobs.send(job) {
      Ok(()) => t,
      // The thread is gone. Start another.
      Err(mpsc::SendError(job)) => {
        let t = CompilerThread::spawn()?;
        t.jobs.send(job).map_err(|_| gone())?;
        t
      },
    };
    *w = Some(t);
    Ok(())
  })
}

/// Tells the compiler thread, if this JS thread has one, that compiler `id` is gone.
pub fn forget(id: u64) {
  let _ = WORKER.try_with(|w| {
    if let Ok(w) = w.try_borrow()
      && let Some(t) = w.as_ref()
    {
      let _ = t.jobs.send(Job::Forget(id));
    }
  });
}

/// How long a thread spins for a reply or the next file before parking.
const SPIN: std::time::Duration = std::time::Duration::from_micros(50);
/// How long a JS thread spins for its result. Transforms take tens to hundreds of µs.
const RESULT_SPIN: std::time::Duration = std::time::Duration::from_millis(1);

/// Compiler threads alive in the process (one per JS thread that compiled).
static LIVE_THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn cores() -> usize {
  static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
  *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

/// Spins long only while one JS thread compiles, so a worker pool does not slow its compilers.
fn result_spin() -> std::time::Duration {
  if LIVE_THREADS.load(std::sync::atomic::Ordering::Relaxed) <= 1 {
    RESULT_SPIN
  } else {
    SPIN
  }
}

/// Spins up to `spin` before parking, since waking costs more. Only with at least four cores.
fn recv_spinning<T>(
  rx: &mpsc::Receiver<T>,
  spin: std::time::Duration,
) -> std::result::Result<T, mpsc::RecvError> {
  if cores() >= 4 {
    let start = std::time::Instant::now();
    let mut i = 0u32;
    while start.elapsed() < spin {
      match rx.try_recv() {
        Ok(v) => return Ok(v),
        Err(mpsc::TryRecvError::Disconnected) => return Err(mpsc::RecvError),
        Err(mpsc::TryRecvError::Empty) => {
          i += 1;
          if i < 64 {
            std::hint::spin_loop();
          } else {
            std::thread::yield_now();
          }
        },
      }
    }
  }
  rx.recv()
}

fn run_job(job: Job) {
  match job {
    Job::Forget(id) => {
      OPTS.with(|m| m.borrow_mut().remove(&id));
    },
    Job::Run {
      work,
      has_callback,
      sender,
    } => {
      let out = host::quietly(|| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
          if has_callback {
            let caller = |id: u32, args: &[Val]| call_host(&sender, id, args);
            crate::eval::with_js_caller(&caller, || run_work(work))
          } else {
            run_work(work)
          }
        }))
      })
      .unwrap_or_else(|p| Err(host::panic_message(p)));
      let _ = sender.send(ToJs::Done(out));
    },
  }
}

fn run_work(work: Work) -> std::result::Result<Outcome, String> {
  match work {
    Work::Json { code, options } => host::transform_json(&code, &options).map(Outcome::Json),
    Work::Closure { owner, idx, args } => {
      let args = match host::decode_reply(&args)? {
        Val::Arr(a) => a.iter().cloned().collect(),
        _ => vec![],
      };
      let v = crate::eval::call_closure(owner, idx, args)?;
      Ok(Outcome::Json(v.to_bridge_json()))
    },
    Work::Transform {
      compiler,
      prefix,
      options,
      code,
      filename,
      syntax_hint,
      input_source_map,
      line_map,
      host_parsed,
      lone,
      mapped,
    } => {
      // A nested transform with the same compiler finds the slot empty and parses its own.
      let mut opts = OPTS
        .with(|m| m.borrow_mut().get_mut(&compiler).and_then(Option::take))
        .unwrap_or_else(|| Opts::from_json(&options));
      let prefix = prefix.map(|p| opts.set_prefix(p));
      opts.filename = filename;
      opts.syntax_hint = syntax_hint;
      opts.host_parsed = host_parsed;
      // Per-file `inputSourceMap`. A map to compose implies a map out, as in Babel.
      let maps = opts.source_maps;
      opts.source_maps |= input_source_map.is_some();
      opts.input_source_map = input_source_map.map(|t| {
        if t == "true" {
          Value::Bool(true)
        } else {
          Value::String(t)
        }
      });
      opts.line_map = line_map.map(|v| {
        v.as_chunks::<3>()
          .0
          .iter()
          .map(|c| (c[0], c[1], c[2]))
          .collect()
      });
      let (r, lone) = host::run_lone(&code, &opts, lone, mapped);
      opts.line_map = None;
      opts.filename = None;
      opts.syntax_hint = None;
      opts.host_parsed = false;
      opts.input_source_map = None;
      opts.source_maps = maps;
      if let Some(old) = prefix {
        opts.set_prefix(old);
      }
      OPTS.with(|m| {
        let mut m = m.borrow_mut();
        let slot = m.entry(compiler).or_insert(None);
        if slot.is_none() {
          *slot = Some(opts);
        }
      });
      let done = r?;
      let indexed = done.out.rules.len() >= 1024
        && options.get("__oxsIndexedRules") == Some(&Value::Bool(true));
      Ok(Outcome::Output(host::output_for(
        &code, done, lone, indexed,
      )))
    },
  }
}

/// Calls JS function `id` through the JS thread. Runs nested operations while it waits.
fn call_host(
  sender: &mpsc::Sender<ToJs>,
  id: u32,
  args: &[Val],
) -> std::result::Result<Val, String> {
  let host_gone = || "the JavaScript host is gone".to_string();
  let args = host::encode_args(args);
  let (reply, replies) = mpsc::channel();
  sender
    .send(ToJs::Call(id, args, reply))
    .map_err(|_| host_gone())?;
  loop {
    match recv_spinning(&replies, SPIN).map_err(|_| host_gone())? {
      Reply::Value(r) => return host::decode_reply(&r?),
      Reply::Nested(job) => run_job(job),
    }
  }
}

/// An exception that escaped a callback. Kept by reference without running JS, rethrown later.
struct Escaped(Option<(sys::napi_env, sys::napi_ref)>);

impl Escaped {
  unsafe fn keep(&mut self, env: sys::napi_env) {
    let mut exception = std::ptr::null_mut();
    if unsafe { sys::napi_get_and_clear_last_exception(env, &mut exception) }
      != sys::Status::napi_ok
      || exception.is_null()
      || self.0.is_some()
    {
      return;
    }
    let mut r = std::ptr::null_mut();
    if unsafe { sys::napi_create_reference(env, exception, 1, &mut r) } == sys::Status::napi_ok {
      self.0 = Some((env, r));
    }
  }

  fn rethrow(&mut self) -> Result<()> {
    let Some((env, r)) = self.0.take() else {
      return Ok(());
    };
    unsafe {
      let mut exception = std::ptr::null_mut();
      let found = sys::napi_get_reference_value(env, r, &mut exception);
      sys::napi_delete_reference(env, r);
      if found == sys::Status::napi_ok && !exception.is_null() {
        sys::napi_throw(env, exception);
      }
    }
    // napi-rs leaves a pending exception in place for this status.
    Err(Error::new(Status::PendingException, ""))
  }
}

impl Drop for Escaped {
  fn drop(&mut self) {
    if let Some((env, r)) = self.0.take() {
      unsafe { sys::napi_delete_reference(env, r) };
    }
  }
}

struct PendingGuard;
impl Drop for PendingGuard {
  fn drop(&mut self) {
    PENDING.with(|p| p.borrow_mut().pop());
  }
}

/// Runs `work` on this JS thread's compiler thread and serves its callbacks until it finishes.
pub fn run_on_compiler_thread(
  env: &Env,
  work: Work,
  callback: Option<sys::napi_value>,
) -> Result<Outcome> {
  ensure_js_stack()?;
  let (sender, receiver) = mpsc::channel();
  submit(Job::Run {
    work,
    has_callback: callback.is_some(),
    sender,
  })?;
  let mut escaped = Escaped(None);
  let out = loop {
    match recv_spinning(&receiver, result_spin()) {
      Ok(ToJs::Call(id, args, reply)) => {
        PENDING.with(|p| p.borrow_mut().push(reply.clone()));
        let guard = PendingGuard;
        let r = match callback {
          Some(f) => unsafe { call_js_raw(env.raw(), f, id, &args, &mut escaped) },
          None => Err("this transform has no JavaScript callbacks".to_string()),
        };
        drop(guard);
        let _ = reply.send(Reply::Value(r));
      },
      Ok(ToJs::Done(out)) => break out,
      Err(_) => break Err("the StyleX compiler thread stopped unexpectedly".to_string()),
    }
  };
  escaped.rethrow()?;
  out.map_err(|m| Error::new(Status::GenericFailure, m))
}

fn napi_ok(status: sys::napi_status) -> std::result::Result<(), String> {
  if status == sys::Status::napi_ok {
    Ok(())
  } else {
    Err(format!(
      "a JavaScript callback failed (N-API status {status})"
    ))
  }
}

/// Calls `callback` with raw napi. napi-rs would run JS (`toString`) at the stack limit on a throw.
unsafe fn call_js_raw(
  env: sys::napi_env,
  callback: sys::napi_value,
  id: u32,
  args: &str,
  escaped: &mut Escaped,
) -> std::result::Result<String, String> {
  let mut scope = std::ptr::null_mut();
  napi_ok(unsafe { sys::napi_open_handle_scope(env, &mut scope) })?;
  let r = unsafe { call_in_scope(env, callback, id, args, escaped) };
  unsafe { sys::napi_close_handle_scope(env, scope) };
  r
}

unsafe fn call_in_scope(
  env: sys::napi_env,
  callback: sys::napi_value,
  id: u32,
  args: &str,
  escaped: &mut Escaped,
) -> std::result::Result<String, String> {
  unsafe {
    let mut argv = [std::ptr::null_mut(); 2];
    napi_ok(sys::napi_create_uint32(env, id, &mut argv[0]))?;
    napi_ok(sys::napi_create_string_utf8(
      env,
      args.as_ptr().cast(),
      args.len() as isize,
      &mut argv[1],
    ))?;
    let mut this = std::ptr::null_mut();
    napi_ok(sys::napi_get_undefined(env, &mut this))?;
    let mut result = std::ptr::null_mut();
    let status =
      sys::napi_call_function(env, this, callback, argv.len(), argv.as_ptr(), &mut result);
    if status != sys::Status::napi_ok {
      let mut pending = false;
      if sys::napi_is_exception_pending(env, &mut pending) == sys::Status::napi_ok && pending {
        escaped.keep(env);
        return Err("Maximum call stack size exceeded".to_string());
      }
      return napi_ok(status).map(|()| String::new());
    }
    let mut len = 0usize;
    napi_ok(sys::napi_get_value_string_utf8(
      env,
      result,
      std::ptr::null_mut(),
      0,
      &mut len,
    ))?;
    let mut buf = vec![0u8; len + 1];
    let mut written = 0usize;
    napi_ok(sys::napi_get_value_string_utf8(
      env,
      result,
      buf.as_mut_ptr().cast(),
      buf.len(),
      &mut written,
    ))?;
    buf.truncate(written);
    String::from_utf8(buf).map_err(|e| e.to_string())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn spinning_receive_reports_a_dropped_sender() {
    let (tx, rx) = mpsc::channel::<u8>();
    drop(tx);
    assert!(recv_spinning(&rx, std::time::Duration::from_millis(10)).is_err());
  }
}
