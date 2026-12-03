//! The stack a thread keeps between transforms (unix, where psm can switch
//! stacks).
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
