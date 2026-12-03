//! Large stacks for the compiler's recursive passes.
//!
//! The transform runs on a stack large enough for the deepest input the
//! parser accepts. `stacker::maybe_grow` maps a fresh stack for every call on
//! a thread that has less room, and the first touch of each of its pages
//! faults, which costs more than a small file's whole transform. Here a
//! thread keeps the stack it mapped and runs the next transform on it again
//! (its pages stay mapped; those below the top [`WARM`] bytes are returned to
//! the system after each run).
//!
//! `stacker` measures the room left from a per-thread limit only it can set,
//! and that limit is wrong on a stack mapped here. Every stack check of the
//! compiler goes through [`remaining_stack`] and [`maybe_grow`], which know
//! this crate's stacks and defer to `stacker` everywhere else.
use std::cell::Cell;

/// The top of a kept stack that stays resident between runs.
pub const WARM: usize = 1 << 20;

thread_local! {
    /// The bounds `[low, high)` of the stack this crate switched this thread to.
    static ACTIVE: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

/// The bytes of stack left below the current frame, as
/// `stacker::remaining_stack` measures them, also on the stacks of this crate.
#[inline]
pub fn remaining_stack() -> Option<usize> {
  if let Some((low, high)) = ACTIVE.try_with(Cell::get).ok().flatten()
    && let Some(at) = stack_pointer().filter(|at| (low..high).contains(at))
  {
    return Some(at - low);
  }
  stacker::remaining_stack()
}

psm::psm_stack_information! {
  yes {
    #[inline]
    fn stack_pointer() -> Option<usize> {
      Some(psm::stack_pointer() as usize)
    }
  }
  no {
    #[inline]
    fn stack_pointer() -> Option<usize> {
      None
    }
  }
}

/// `stacker::maybe_grow`, with the room left measured by [`remaining_stack`]:
/// runs `work` here when `red_zone` bytes are left, else on a fresh stack of
/// `stack_size` bytes.
#[inline]
pub fn maybe_grow<R>(red_zone: usize, stack_size: usize, work: impl FnOnce() -> R) -> R {
  if remaining_stack().is_some_and(|left| left >= red_zone) {
    work()
  } else {
    stacker::grow(stack_size, work)
  }
}

/// Runs `work` with at least `red_zone` bytes of stack: here when there is that
/// much room, else on this thread's kept stack of `stack_size` bytes (mapped
/// on first use, and again when a nested call finds it in use).
pub fn with_large_stack<R>(red_zone: usize, stack_size: usize, work: impl FnOnce() -> R) -> R {
  if remaining_stack().is_some_and(|left| left >= red_zone) {
    return work();
  }
  kept::run(stack_size, work)
}

/// A fresh stack from `stacker`, where this crate does not switch stacks itself.
#[allow(dead_code)]
fn fresh<R>(stack_size: usize, work: impl FnOnce() -> R) -> R {
  stacker::grow(stack_size, work)
}

psm::psm_stack_manipulation! {
  yes {
    #[cfg(unix)]
    #[path = "kept.rs"]
    mod kept;
    #[cfg(not(unix))]
    mod kept {
      pub(super) use super::fresh as run;
    }
  }
  no {
    mod kept {
      pub(super) use super::fresh as run;
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const RED_ZONE: usize = 64 << 20;
  const SIZE: usize = 128 << 20;

  fn small_thread<R: Send + 'static>(work: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::Builder::new()
      .stack_size(256 << 10)
      .spawn(work)
      .unwrap()
      .join()
      .unwrap()
  }

  #[test]
  fn a_small_thread_runs_on_a_kept_stack_and_measures_it() {
    small_thread(|| {
      let first = with_large_stack(RED_ZONE, SIZE, || {
        let left = remaining_stack().unwrap();
        assert!((RED_ZONE..=SIZE).contains(&left), "{left}");
        // Nested checks see this stack's room, not the thread's.
        assert!(maybe_grow(RED_ZONE, SIZE, || remaining_stack().unwrap() >= RED_ZONE));
        stack_pointer().unwrap() / (SIZE * 2)
      });
      let second = with_large_stack(RED_ZONE, SIZE, || stack_pointer().unwrap() / (SIZE * 2));
      assert_eq!(first, second, "the second run reuses the kept stack");
      assert!(remaining_stack().unwrap() < RED_ZONE);
    });
  }

  #[test]
  fn nested_runs_and_panics_restore_the_measure() {
    small_thread(|| {
      let outer = remaining_stack();
      let caught = std::panic::catch_unwind(|| {
        with_large_stack(RED_ZONE, SIZE, || {
          // Room enough here: runs in place.
          with_large_stack(RED_ZONE, SIZE, || {
            assert!(remaining_stack().unwrap() >= RED_ZONE)
          });
          // Deeper than the room left: a fresh stack from stacker.
          maybe_grow(SIZE, SIZE, || {
            assert!(remaining_stack().unwrap() >= SIZE / 2)
          });
          panic!("unwinds through the kept stack");
        })
      });
      assert!(caught.is_err());
      let after = remaining_stack();
      assert_eq!(outer.map(|left| left / 4096), after.map(|left| left / 4096));
      with_large_stack(RED_ZONE, SIZE, || {
        assert!(remaining_stack().unwrap() >= RED_ZONE)
      });
    });
  }
}
