use crate::shared::{style_host::StyleState, utils::memo::MAX_SCRATCH_BYTES};
use stylex_css::css::common::{get_number_suffix, normalize_css_property_value};
use stylex_css::values::content::transform_content_value;
use stylex_structures::raw_value::TRawValue;
use stylex_utils::{math::round_f64, number::to_js_string, string::is_blank_css_text};

/// Converts a CSS value in JS to the final CSS string value.
/// Only numbers get a unit suffix; `gridTemplateColumns: '1'` stays `1`.
pub(crate) fn transform_value(key: &str, raw_value: &TRawValue, state: &dyn StyleState) -> String {
  let value = match raw_value.as_number() {
    Some(number) => {
      let mut value = to_js_string(round_f64(number, 4));
      value.push_str(get_number_suffix(key));
      value
    },
    None => raw_value.as_css_text().into_owned(),
  };

  if key == "content" || key == "hyphenateCharacter" || key == "hyphenate-character" {
    return transform_content_value(value.trim());
  }

  // Blank values skip normalization; `convert_style_to_class_name` then emits no declaration.
  if is_blank_css_text(&value) {
    return value;
  }

  normalize_css_property_value(key, value.as_ref(), state.options())
}

thread_local! {
  /// The key buffer, reused across lookups.
  static CACHE_KEY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// The capacity the key buffer holds on to, for tests.
#[cfg(test)]
pub(crate) fn cache_key_capacity() -> usize {
  CACHE_KEY.with_borrow(String::capacity)
}

pub(crate) fn transform_value_cached(
  key: &str,
  value: &TRawValue,
  state: &mut dyn StyleState,
) -> String {
  // Keyed by JS identity, not CSS text: `width: 1` and `width: '1'` compile differently. A
  // miss takes the buffer: the map keeps it.
  let cache_key = match CACHE_KEY.with_borrow_mut(|cache_key| {
    cache_key.clear();
    cache_key.push_str(key);
    cache_key.push(':');
    value.write_identity_key(cache_key);
    match state.css_property_seen().get(cache_key.as_str()) {
      Some(result) => {
        // A buffer grown by a long value is not kept for the thread.
        if cache_key.capacity() > MAX_SCRATCH_BYTES {
          *cache_key = String::new();
        }
        Ok(result.to_string())
      },
      None => Err(std::mem::take(cache_key)),
    }
  }) {
    Ok(result) => return result,
    Err(cache_key) => cache_key,
  };

  let result = value_memo::transformed(key, value, state.options(), || {
    transform_value(key, value, state)
  });

  state
    .css_property_seen_mut()
    .insert(cache_key, result.clone());

  result
}

/// [`transform_value`] kept per thread across files. Its answer is a pure function of the
/// property, the value by JS identity and `enableFontSizePxToRem`; a refusal keeps nothing. The
/// file's own cache above it keeps its own keys, reads and writes.
pub(crate) mod value_memo {
  use stylex_structures::{raw_value::TRawValue, stylex_state_options::StyleXStateOptions};

  use crate::shared::utils::memo::BoundedMemo;

  thread_local! {
    static MEMO: BoundedMemo<String> = BoundedMemo::default();
  }

  fn write_key(out: &mut Vec<u8>, key: &str, value: &TRawValue, options: &StyleXStateOptions) {
    out.clear();
    out.push(u8::from(options.enable_font_size_px_to_rem));
    out.extend_from_slice(&(key.len() as u64).to_le_bytes());
    out.extend_from_slice(key.as_bytes());
    match value {
      TRawValue::String(text) => {
        out.push(b's');
        out.extend_from_slice(text.as_bytes());
      },
      TRawValue::Number(number) => {
        out.push(b'n');
        out.extend_from_slice(&number.to_bits().to_le_bytes());
      },
    }
  }

  /// Entries and bytes the memo holds on this thread, for tests.
  #[cfg(test)]
  pub(crate) fn size() -> (usize, usize) {
    MEMO.with(|memo| (memo.len(), memo.bytes()))
  }

  /// The kept transform of `value` under `key`, else `transform`'s, which is kept.
  pub(crate) fn transformed(
    key: &str,
    value: &TRawValue,
    options: &StyleXStateOptions,
    transform: impl FnOnce() -> String,
  ) -> String {
    match MEMO.with(|memo| memo.lookup(|out| write_key(out, key, value, options))) {
      Ok(result) => result,
      Err(memo_key) => {
        let result = transform();
        let bytes = result.len();
        MEMO.with(|memo| memo.keep(memo_key, result.clone(), bytes));
        result
      },
    }
  }
}

#[cfg(test)]
#[path = "tests/common_tests.rs"]
mod tests;
