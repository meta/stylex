use crate::constants::logical_to_ltr::{INLINE_PROPERTY_TO_LTR, PROPERTY_TO_LTR};
use crate::enums::style_resolution::StyleResolution;
use crate::postcss_value_parser::{NodeKind, ValueParser};
use crate::regex::BEFORE_NAME;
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

/// Maps each word of a `background-position` value that can be a keyword. `None` when `map`
/// changes no word.
pub(super) fn map_position_words(
  value: &str,
  mut map: impl FnMut(&str) -> Option<&'static str>,
) -> Option<String> {
  let mut ast = ValueParser::new(value);
  let mut changed = false;
  ast.walk(
    |node, _| {
      let is_function = node.kind == NodeKind::Function;
      if !is_function && node.kind != NodeKind::Word {
        return true;
      }
      // These hold a test or the arguments of a custom function, not a position.
      let name = node.value.rsplit(';').next().unwrap_or_default();
      let is_position = !(is_function
        && (node.value.starts_with("--")
          || name.starts_with("--")
          || name.eq_ignore_ascii_case("style")
          || name.eq_ignore_ascii_case("supports")));
      // `!important` and the `;` after an `if()` branch can touch a keyword. The next branch
      // can touch that `;`, as in `end;style(`.
      let word_end = node.value.find(['!', ';']);
      let is_function_name = is_function && word_end.is_none();
      let len = word_end.unwrap_or(node.value.len());
      if !is_function_name
        && !BEFORE_NAME.is_match(&value[..node.source_index])
        && let Some(mapped) = map(&node.value[..len])
      {
        node.value.replace_range(..len, mapped);
        changed = true;
      }
      is_position
    },
    false,
  );
  changed.then(|| ast.to_string())
}

fn property_to_ltr(pair: &Pair) -> PairCow<'_> {
  match pair.key.as_str() {
    "background-position" => {
      // Only logical keywords flip; otherwise borrow the original value.
      let flipped = map_position_words(&pair.value, |word| match word {
        "start" | "insetInlineStart" => Some("left"),
        "end" | "insetInlineEnd" => Some("right"),
        _ => None,
      });
      match flipped {
        Some(value) => PairCow::new(pair.key.as_str(), value),
        None => PairCow::borrowed(pair),
      }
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
