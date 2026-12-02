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
  if let Some((low, high)) = ACTIVE.with(Cell::get) {
    let at = psm::stack_pointer() as usize;
    if (low..high).contains(&at) {
      return Some(at - low);
    }
  }
  stacker::remaining_stack()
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

#[cfg(all(unix, not(miri)))]
mod kept {
  use std::cell::RefCell;

  use super::{ACTIVE, WARM};

  thread_local! {
      /// The stack this thread keeps between runs, when it is not in use.
      static SPARE: RefCell<Option<Mapping>> = const { RefCell::new(None) };
  }

  /// An anonymous mapping with a guard page at each end.
  struct Mapping {
    start: *mut u8,
    len: usize,
    page: usize,
  }

  impl Mapping {
    fn new(size: usize) -> Self {
      let page = page_size();
      let pages = size.div_ceil(page).max(1) + 2;
      let len = pages.checked_mul(page).expect("stack size");
      // SAFETY: a fresh private anonymous mapping, checked below.
      let start = unsafe {
        libc::mmap(
          std::ptr::null_mut(),
          len,
          libc::PROT_NONE,
          libc::MAP_PRIVATE | libc::MAP_ANON,
          -1,
          0,
        )
      };
      assert_ne!(
        start,
        libc::MAP_FAILED,
        "could not map a stack: {}",
        std::io::Error::last_os_error()
      );
      let start = start.cast::<u8>();
      // SAFETY: inside the mapping just made; the first and last page stay guards.
      let protected = unsafe {
        libc::mprotect(
          start.add(page).cast(),
          len - 2 * page,
          libc::PROT_READ | libc::PROT_WRITE,
        )
      };
      assert_ne!(
        protected,
        -1,
        "could not map a stack: {}",
        std::io::Error::last_os_error()
      );
      Self { start, len, page }
    }

    /// The usable stack, between the guard pages.
    fn area(&self) -> (*mut u8, usize) {
      // SAFETY: the mapping holds `len` bytes, two of its pages are guards.
      (
        unsafe { self.start.add(self.page) },
        self.len - 2 * self.page,
      )
    }

    /// Returns the pages below the top [`WARM`] bytes to the system (the
    /// stack grows down); they read as zeros when touched again.
    fn release_cold(&self) {
      let (low, size) = self.area();
      if size > WARM {
        // SAFETY: a page-aligned range inside the mapping, no frame on it.
        unsafe {
          libc::madvise(low.cast(), size - WARM, libc::MADV_DONTNEED);
        }
      }
    }
  }

  impl Drop for Mapping {
    fn drop(&mut self) {
      // SAFETY: the mapping this value made, no longer in use.
      unsafe {
        libc::munmap(self.start.cast(), self.len);
      }
    }
  }

  fn page_size() -> usize {
    static PAGE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    // SAFETY: sysconf has no preconditions.
    *PAGE.get_or_init(|| unsafe { libc::sysconf(libc::_SC_PAGESIZE) as usize })
  }

  pub(super) fn run<R>(stack_size: usize, work: impl FnOnce() -> R) -> R {
    let spare = SPARE
      .try_with(|spare| spare.borrow_mut().take())
      .ok()
      .flatten()
      .filter(|mapping| mapping.area().1 >= stack_size);
    let mapping = spare.unwrap_or_else(|| Mapping::new(stack_size));
    let (low, size) = mapping.area();

    struct Restore(Option<(usize, usize)>);
    impl Drop for Restore {
      fn drop(&mut self) {
        let _ = ACTIVE.try_with(|active| active.set(self.0));
      }
    }
    let restore =
      Restore(ACTIVE.with(|active| active.replace(Some((low as usize, low as usize + size)))));

    let mut work = Some(work);
    let mut result = None;
    // SAFETY: `low..low + size` is a writable stack nothing else uses, and no
    // unwind leaves the callback (`catch_unwind` stops it, and it resumes
    // here, on this thread's own stack).
    let panic = unsafe {
      psm::on_stack(low, size, || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
          if let Some(work) = work.take() {
            result = Some(work());
          }
        }))
        .err()
      })
    };
    drop(restore);
    mapping.release_cold();
    let _ = SPARE.try_with(|spare| {
      let mut spare = spare.borrow_mut();
      if spare.is_none() {
        *spare = Some(mapping);
      }
    });
    if let Some(panic) = panic {
      std::panic::resume_unwind(panic);
    }
    result.expect("the work ran")
  }
}

#[cfg(not(all(unix, not(miri))))]
mod kept {
  pub(super) fn run<R>(stack_size: usize, work: impl FnOnce() -> R) -> R {
    stacker::grow(stack_size, work)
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
        maybe_grow(RED_ZONE, SIZE, || remaining_stack().unwrap() >= RED_ZONE);
        psm::stack_pointer() as usize / (SIZE * 2)
      });
      let second = with_large_stack(RED_ZONE, SIZE, || {
        psm::stack_pointer() as usize / (SIZE * 2)
      });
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
