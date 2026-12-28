use crate::constants::logical_to_ltr::{INLINE_PROPERTY_TO_LTR, PROPERTY_TO_LTR};
use crate::enums::style_resolution::StyleResolution;
use crate::structures::{
  pair::{Pair, PairCow},
  stylex_state_options::StyleXStateOptions,
};

pub fn generate_ltr<'a>(pair: &'a Pair, options: &StyleXStateOptions) -> PairCow<'a> {
  let enable_logical_styles_polyfill = options.enable_logical_styles_polyfill;
  let style_resolution = &options.style_resolution;
  let key = pair.key.as_str();

  if style_resolution == &StyleResolution::LegacyExpandShorthands {
    if !enable_logical_styles_polyfill {
      return PairCow::borrowed(pair);
    }

    if let Some(&inline_to_ltr_value) = INLINE_PROPERTY_TO_LTR.get(key) {
      return PairCow::new(inline_to_ltr_value, pair.value.as_str());
    }
  }

  property_to_ltr(pair)
}

fn logical_to_physical_ltr(input: &str) -> Option<&str> {
  match input {
    "start" | "inline-start" => Some("left"),
    "end" | "inline-end" => Some("right"),
    _ => None,
  }
}

/// A `background-position` keyword can also touch a comma, `)` or `!important`.
pub(super) const POSITION_DELIMITERS: [char; 4] = [' ', ',', ')', '!'];

fn property_to_ltr(pair: &Pair) -> PairCow<'_> {
  match pair.key.as_str() {
    "background-position" => {
      // Only logical keywords flip; otherwise borrow the original value.
      if !pair.value.split(POSITION_DELIMITERS).any(|word| {
        matches!(
          word,
          "start" | "end" | "insetInlineStart" | "insetInlineEnd"
        )
      }) {
        return PairCow::borrowed(pair);
      }

      let mut new_val = String::with_capacity(pair.value.len());
      for part in pair.value.split_inclusive(POSITION_DELIMITERS) {
        let word = part.trim_end_matches(POSITION_DELIMITERS);
        new_val.push_str(match word {
          "start" | "insetInlineStart" => "left",
          "end" | "insetInlineEnd" => "right",
          other => other,
        });
        new_val.push_str(&part[word.len()..]);
      }

      PairCow::new(pair.key.as_str(), new_val)
    },
    "float" | "clear" => logical_to_physical_ltr(pair.value.as_str())
      .map(|value| PairCow::new(pair.key.as_str(), value))
      .unwrap_or_else(|| PairCow::borrowed(pair)),
    k => {
      if let Some(&physical) = PROPERTY_TO_LTR.get(k) {
        PairCow::new(physical, pair.value.as_str())
      } else {
        PairCow::borrowed(pair)
      }
    },
  }
}
