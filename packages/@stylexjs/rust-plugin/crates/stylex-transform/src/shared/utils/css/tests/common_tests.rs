use stylex_state::state_manager::StateManager;
use stylex_structures::raw_value::TRawValue;

use super::{cache_key_capacity, transform_value_cached};
use crate::shared::utils::memo::MAX_SCRATCH_BYTES;

/// A hit on a long value does not leave the thread holding a key buffer that large.
#[test]
fn a_long_key_buffer_is_not_kept() {
  let mut state = StateManager::leaked_default();
  let value = TRawValue::String("a".repeat(MAX_SCRATCH_BYTES * 4));
  let first = transform_value_cached("content", &value, &mut state);
  let hit = transform_value_cached("content", &value, &mut state);
  assert_eq!(first, hit);
  assert!(
    cache_key_capacity() <= MAX_SCRATCH_BYTES,
    "kept {} bytes",
    cache_key_capacity()
  );
}

/// A hit on a short value keeps the buffer for the next lookup.
#[test]
fn a_short_key_buffer_is_reused() {
  let mut state = StateManager::leaked_default();
  let value = TRawValue::String("red".to_owned());
  transform_value_cached("color", &value, &mut state);
  transform_value_cached("color", &value, &mut state);
  assert!(cache_key_capacity() > 0);
}
