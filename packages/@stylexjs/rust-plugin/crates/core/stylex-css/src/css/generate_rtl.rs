use crate::constants::{
  cursor_flip::CURSOR_FLIP,
  logical_to_rtl::{INLINE_TO_RTL, LOGICAL_TO_RTL, LOGICAL_VALUE_TO_RTL},
};
use crate::css::generate_ltr::POSITION_DELIMITERS;
use crate::enums::style_resolution::StyleResolution;
use crate::postcss_value_parser::{NodeKind, ValueParser, stringify, unit};
use crate::structures::{
  pair::{Pair, PairCow},
  stylex_state_options::StyleXStateOptions,
};

fn logical_to_physical_rtl(input: &str) -> Option<&'static str> {
  // Only logical keywords flip; physical values yield `None`, leaving `rtl` unset.
  LOGICAL_VALUE_TO_RTL.get(input).copied()
}

fn property_to_rtl<'a>(pair: &'a Pair, options: &StyleXStateOptions) -> Option<PairCow<'a>> {
  if let Some(&ltr_key) = LOGICAL_TO_RTL.get(pair.key.as_str()) {
    return Some(PairCow::new(ltr_key, pair.value.as_str()));
  }

  match pair.key.as_str() {
    "float" | "clear" => logical_to_physical_rtl(pair.value.as_str())
      .map(|value| PairCow::new(pair.key.as_str(), value)),
    "background-position" => {
      // Only a bare `start`/`end` gets an `rtl` rule, and then camel-case inset keys flip too.
      if !pair
        .value
        .split(POSITION_DELIMITERS)
        .any(|word| matches!(word, "start" | "end"))
      {
        return None;
      }

      let mut new_val = String::with_capacity(pair.value.len());
      for part in pair.value.split_inclusive(POSITION_DELIMITERS) {
        let word = part.trim_end_matches(POSITION_DELIMITERS);
        new_val.push_str(match word {
          "start" | "insetInlineStart" => "right",
          "end" | "insetInlineEnd" => "left",
          other => other,
        });
        new_val.push_str(&part[word.len()..]);
      }

      Some(PairCow::new(pair.key.as_str(), new_val))
    },
    "cursor" => {
      if !options.enable_legacy_value_flipping {
        return None;
      }

      CURSOR_FLIP
        .get(pair.value.as_str())
        .map(|&val| PairCow::new(pair.key.as_str(), val))
    },
    _ => shadows_flip(pair.key.as_str(), pair.value.as_str(), options),
  }
}

pub fn generate_rtl<'a>(pair: &'a Pair, options: &StyleXStateOptions) -> Option<PairCow<'a>> {
  let enable_logical_styles_polyfill = options.enable_logical_styles_polyfill;
  let style_resolution = &options.style_resolution;
  let key = pair.key.as_str();

  if style_resolution == &StyleResolution::LegacyExpandShorthands {
    if !enable_logical_styles_polyfill {
      return None;
    }
    if let Some(&inline_to_rtl_value) = INLINE_TO_RTL.get(key) {
      return Some(PairCow::new(inline_to_rtl_value, pair.value.as_str()));
    }
  }

  property_to_rtl(pair, options)
}

fn shadows_flip<'a>(key: &'a str, val: &str, options: &StyleXStateOptions) -> Option<PairCow<'a>> {
  match key {
    "box-shadow" | "text-shadow" => {
      if !options.enable_legacy_value_flipping {
        return None;
      }

      let rtl_val = flip_shadow(val);
      rtl_val.map(|rtl_val| PairCow::new(key, rtl_val))
    },
    _ => None,
  }
}

fn flip_shadow(value: &str) -> Option<String> {
  let ast = ValueParser::new(value);
  let mut groups = Vec::new();
  let mut start = 0;
  // Only top-level dividers separate shadow groups.
  for (index, node) in ast.nodes.iter().enumerate() {
    if node.kind == NodeKind::Div {
      if start < index {
        groups.push(stringify(&ast.nodes[start..index]));
      }
      start = index + 1;
    }
  }
  if start < ast.nodes.len() {
    groups.push(stringify(&ast.nodes[start..]));
  }
  let rtl = groups
    .into_iter()
    .map(|definition| {
      let mut parts: Vec<String> = definition.split(' ').map(str::to_owned).collect();
      // Match postcss-value-parser `unit()`; no CSS length-unit whitelist.
      let flip_index = if parts.first().is_some_and(|first| unit(first).is_some()) {
        0
      } else {
        1
      };
      if let Some(part) = parts.get_mut(flip_index) {
        *part = flip_sign(part);
      }
      parts.join(" ")
    })
    .collect::<Vec<_>>()
    .join(",");
  // Babel: `rtlVal ? [key, rtlVal] : null`, so an empty flip (`,`) gives no RTL rule either.
  if rtl != value && !rtl.is_empty() {
    Some(rtl)
  } else {
    None
  }
}

fn flip_sign(value: &str) -> String {
  if value == "0" {
    value.to_string()
  } else if value.starts_with('-') {
    value.strip_prefix('-').unwrap_or(value).to_string()
  } else {
    let mut flipped = String::with_capacity(value.len() + 1);
    flipped.push('-');
    flipped.push_str(value);
    flipped
  }
}
