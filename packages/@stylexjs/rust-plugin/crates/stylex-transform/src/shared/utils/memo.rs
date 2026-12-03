//! A per-thread memo of pure compile results, bounded in entries and bytes.

use std::cell::RefCell;

use rustc_hash::FxHashMap;

/// Past this many entries the memo starts over.
pub(crate) const MAX_ENTRIES: usize = 1 << 16;
/// Past this many bytes of keys and values the memo starts over.
pub(crate) const MAX_BYTES: usize = 32 << 20;
/// An entry larger than this is not kept.
pub(crate) const MAX_ENTRY_BYTES: usize = 16 << 10;
/// A key buffer that grew past this is dropped instead of reused.
const MAX_SCRATCH_BYTES: usize = 64 << 10;

/// Answers keyed by byte strings, with a reusable key buffer.
pub(crate) struct BoundedMemo<V> {
  inner: RefCell<Inner<V>>,
}

struct Inner<V> {
  entries: FxHashMap<Box<[u8]>, V>,
  bytes: usize,
  scratch: Vec<u8>,
}

impl<V> Default for BoundedMemo<V> {
  fn default() -> Self {
    Self {
      inner: RefCell::new(Inner {
        entries: FxHashMap::default(),
        bytes: 0,
        scratch: Vec::new(),
      }),
    }
  }
}

impl<V: Clone> BoundedMemo<V> {
  /// The answer kept under the key `write` spells, else that key, to [`Self::keep`] an answer
  /// under.
  pub(crate) fn lookup(&self, write: impl FnOnce(&mut Vec<u8>)) -> Result<V, Vec<u8>> {
    let mut inner = self.inner.borrow_mut();
    let mut key = std::mem::take(&mut inner.scratch);
    write(&mut key);
    match inner.entries.get(key.as_slice()) {
      Some(answer) => {
        let answer = answer.clone();
        inner.scratch = key;
        Ok(answer)
      },
      None => Err(key),
    }
  }

  /// Keeps `answer` (about `answer_bytes` long) under `key`, unless the entry is too large.
  pub(crate) fn keep(&self, key: Vec<u8>, answer: V, answer_bytes: usize) {
    let mut inner = self.inner.borrow_mut();
    let entry_bytes = key.len().saturating_add(answer_bytes);
    if entry_bytes <= MAX_ENTRY_BYTES {
      if inner.entries.len() >= MAX_ENTRIES || inner.bytes + entry_bytes > MAX_BYTES {
        inner.entries.clear();
        inner.bytes = 0;
      }
      if inner
        .entries
        .insert(key.as_slice().into(), answer)
        .is_none()
      {
        inner.bytes += entry_bytes;
      }
    }
    if key.capacity() <= MAX_SCRATCH_BYTES {
      inner.scratch = key;
    }
  }

  /// Entries kept.
  #[cfg(test)]
  pub(crate) fn len(&self) -> usize {
    self.inner.borrow().entries.len()
  }

  /// Bytes kept.
  #[cfg(test)]
  pub(crate) fn bytes(&self) -> usize {
    self.inner.borrow().bytes
  }
}
