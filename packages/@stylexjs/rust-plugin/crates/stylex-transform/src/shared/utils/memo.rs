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
pub(crate) const MAX_SCRATCH_BYTES: usize = 64 << 10;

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

#[cfg(test)]
mod tests {
  use super::{BoundedMemo, MAX_BYTES, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_SCRATCH_BYTES};

  fn write_id(key: &mut Vec<u8>, id: u64) {
    key.clear();
    key.extend_from_slice(&id.to_le_bytes());
  }

  /// Keeps an answer of `bytes` bytes under an 8-byte key.
  fn insert(memo: &BoundedMemo<String>, id: u64, bytes: usize) {
    let key = memo.lookup(|key| write_id(key, id)).unwrap_err();
    memo.keep(key, "a".repeat(bytes), bytes);
  }

  #[test]
  fn the_entry_cap_starts_over() {
    let memo = BoundedMemo::<String>::default();
    for id in 0..MAX_ENTRIES as u64 {
      insert(&memo, id, 0);
    }
    assert_eq!(memo.len(), MAX_ENTRIES);
    insert(&memo, MAX_ENTRIES as u64, 0);
    assert_eq!((memo.len(), memo.bytes()), (1, 8));
  }

  #[test]
  fn the_byte_cap_starts_over_and_keeps_the_new_answer() {
    let memo = BoundedMemo::<String>::default();
    let bytes = 8192 - 8;
    let fill = (MAX_BYTES / 8192) as u64;
    for id in 0..fill {
      insert(&memo, id, bytes);
    }
    assert_eq!(memo.bytes(), MAX_BYTES);
    insert(&memo, fill, bytes);
    assert_eq!((memo.len(), memo.bytes()), (1, 8192));
    assert_eq!(
      memo.lookup(|key| write_id(key, fill)),
      Ok("a".repeat(bytes))
    );
  }

  #[test]
  fn an_entry_at_the_limit_is_kept_and_one_past_it_is_not() {
    let memo = BoundedMemo::<String>::default();
    insert(&memo, 0, MAX_ENTRY_BYTES - 8);
    assert_eq!((memo.len(), memo.bytes()), (1, MAX_ENTRY_BYTES));
    insert(&memo, 1, MAX_ENTRY_BYTES - 7);
    assert_eq!((memo.len(), memo.bytes()), (1, MAX_ENTRY_BYTES));
    assert!(memo.lookup(|key| write_id(key, 1)).is_err());
  }

  #[test]
  fn a_grown_key_buffer_is_dropped() {
    let memo = BoundedMemo::<String>::default();
    let large = memo
      .lookup(|key| {
        *key = Vec::with_capacity(MAX_SCRATCH_BYTES + 1);
        key.push(1);
      })
      .unwrap_err();
    memo.keep(large, String::new(), 0);
    let mut capacity = usize::MAX;
    let _ = memo.lookup(|key| {
      capacity = key.capacity();
      key.push(2);
    });
    assert_eq!(capacity, 0);
  }
}
