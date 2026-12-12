use crate::constants::common::{LOGICAL_FLOAT_END_VAR, LOGICAL_FLOAT_START_VAR};
use crate::structures::order::Expansion::{self, Computed, Copies, Resets, Splits};
use crate::structures::{order_pair::OrderPair, raw_value::TRawValue};
use crate::utils::string::json_stringify;
use crate::values::{
  common::{split_value_required, value_parts},
  parser::split_value_parts,
};

/// Whether `part` is spellable as a `list-style-type`.
///
/// Mirrors upstream's `listStyleTypeRegex` `/^([a-z-]+|".*?"|'.*?')$/`
/// (`shared/preprocess-rules/legacy-expand-shorthands.js`); parts keep their authored quote.
pub(crate) fn is_list_style_type(part: &str) -> bool {
  is_quoted_with(part, '"') || is_quoted_with(part, '\'') || is_lowercase_ident(part)
}

/// One alternative of that pattern: `quote`, any run of `.`, then `quote`.
///
/// JS `.` excludes the four line terminators (but not tab), so those reject here too.
fn is_quoted_with(part: &str, quote: char) -> bool {
  let Some(inner) = part
    .strip_prefix(quote)
    .and_then(|rest| rest.strip_suffix(quote))
  else {
    return false;
  };

  !inner.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
}

/// The `[a-z-]+` alternative.
fn is_lowercase_ident(part: &str) -> bool {
  !part.is_empty()
    && part
      .chars()
      .all(|character| character.is_ascii_lowercase() || character == '-')
}

/// The text upstream emits when a `listStyle` value cannot be disambiguated (JSON-quoted).
fn list_style_rejection(raw_value_str: &str) -> String {
  format!(
    "invalid \"listStyle\" value of {}",
    json_stringify(raw_value_str)
  )
}

/// [`list_style_rejection`] with the value wrapped in a second pair of quotes.
///
/// Matches upstream's inconsistent first throw (`legacy-expand-shorthands.js:301`), which
/// double-quotes the `JSON.stringify` result.
fn list_style_rejection_with_doubled_quotes(raw_value_str: &str) -> String {
  format!(
    "invalid \"listStyle\" value of \"{}\"",
    json_stringify(raw_value_str)
  )
}

// The logical inline sides, each resetting both physical ones; the horizontal shorthands
// split into them.
const START: &[&str] = &["insetInlineStart", "left", "right"];
const END: &[&str] = &["insetInlineEnd", "left", "right"];
const MARGIN_START: &[&str] = &["marginInlineStart", "marginLeft", "marginRight"];
const MARGIN_END: &[&str] = &["marginInlineEnd", "marginLeft", "marginRight"];
const PADDING_START: &[&str] = &["paddingInlineStart", "paddingLeft", "paddingRight"];
const PADDING_END: &[&str] = &["paddingInlineEnd", "paddingLeft", "paddingRight"];

#[derive(Debug, PartialEq, Eq, Clone, Hash)]
pub struct Shorthands;

impl Shorthands {
  fn contain_intrinsic_size(raw_value: Option<TRawValue>) -> Result<Vec<OrderPair>, String> {
    // The parts, not the four-sided view, which repeats a missing side.
    let parts = value_parts(raw_value.as_ref());

    let mut coll: Vec<TRawValue> = Vec::with_capacity(parts.len());

    // `auto` qualifies the following size, so the fold joins `auto 1px` into one axis.
    for part in parts {
      let follows_auto = coll
        .last()
        .is_some_and(|last_element| last_element.as_css_text() == "auto");

      // An empty part is joined too (`auto /*` sizes both axes, as upstream does); see
      // `crate::values::parser`.
      if follows_auto {
        let combined = format!("auto {}", part.as_css_text());

        coll.pop();
        coll.push(TRawValue::String(combined));
        continue;
      }

      coll.push(part);
    }

    let mut folded = coll.into_iter();
    let width = folded.next().unwrap_or_default();
    // A single part sizes both axes.
    let height = folded.next().unwrap_or_else(|| width.clone());

    Ok(vec![
      OrderPair("containIntrinsicWidth".into(), Some(width)),
      OrderPair("containIntrinsicHeight".into(), Some(height)),
    ])
  }

  fn inset_inline(raw_value: Option<TRawValue>) -> Result<Vec<OrderPair>, String> {
    let (start, end, _, _) = split_value_required(raw_value.as_ref());

    let mut result = vec![];

    result.extend(Resets(START).apply(Some(start))?);
    result.extend(Resets(END).apply(Some(end))?);

    Ok(result)
  }
  fn margin_horizontal(raw_value: Option<TRawValue>) -> Result<Vec<OrderPair>, String> {
    let (start, end, _, _) = split_value_required(raw_value.as_ref());

    let mut result = vec![];

    result.extend(Resets(MARGIN_START).apply(Some(start))?);
    result.extend(Resets(MARGIN_END).apply(Some(end))?);

    Ok(result)
  }
  fn list_style(raw_value: Option<TRawValue>) -> Result<Vec<OrderPair>, String> {
    let Some(raw_value_str) = raw_value.as_ref().and_then(|value| match value {
      TRawValue::Number(_) => None,
      value => Some(value.as_css_text()),
    }) else {
      return Ok(vec![
        OrderPair("listStyleType".into(), None),
        OrderPair("listStylePosition".into(), None),
        OrderPair("listStyleImage".into(), None),
      ]);
    };

    let parts: Vec<String> = split_value_parts(raw_value_str.as_ref());

    let list_style_global_values = ["inherit", "initial", "revert", "unset"];

    let list_style_position_values = ["inside", "outside"];

    // Global keywords must be the only value.
    if parts.len() == 1 && list_style_global_values.contains(&parts[0].as_str()) {
      let global_value = Some(TRawValue::String(parts[0].clone()));
      return Ok(vec![
        OrderPair("listStyleType".into(), global_value.clone()),
        OrderPair("listStylePosition".into(), global_value.clone()),
        OrderPair("listStyleImage".into(), global_value),
      ]);
    }

    let mut image: Option<TRawValue> = None;
    let mut position: Option<TRawValue> = None;
    let mut list_type: Option<TRawValue> = None;
    let mut remaining_parts: Vec<String> = Vec::new();

    // First pass: assign values that can only belong to one property.
    for part in parts {
      // Global keywords mixed with other values, or `var()`, can't be disambiguated.
      if list_style_global_values.contains(&part.as_str()) || part.contains("var(--") {
        return Err(list_style_rejection_with_doubled_quotes(&raw_value_str));
      }
      // A position value (unambiguous).
      else if list_style_position_values.contains(&part.as_str()) {
        if position.is_some() {
          return Err(list_style_rejection(&raw_value_str));
        }
        position = Some(TRawValue::String(part));
      }
      // A type value other than 'none': a keyword or quoted string.
      else if part != "none" && is_list_style_type(&part) {
        if list_type.is_some() {
          return Err(list_style_rejection(&raw_value_str));
        }
        list_type = Some(TRawValue::String(part));
      }
      // Ambiguous: keep for the second pass. An empty part lands here and takes its slot.
      else {
        remaining_parts.push(part);
      }
    }

    // Second pass: 'none' fills an empty type slot; anything else is the image.
    for part in remaining_parts {
      if part == "none" && list_type.is_none() {
        list_type = Some(TRawValue::String(part));
      }
      // Otherwise assign to image.
      else {
        if image.is_some() {
          return Err(list_style_rejection(&raw_value_str));
        }
        image = Some(TRawValue::String(part));
      }
    }

    Ok(vec![
      OrderPair("listStyleType".into(), list_type),
      OrderPair("listStylePosition".into(), position),
      OrderPair("listStyleImage".into(), image),
    ])
  }

  fn padding_horizontal(raw_value: Option<TRawValue>) -> Result<Vec<OrderPair>, String> {
    let (start, end, _, _) = split_value_required(raw_value.as_ref());

    let mut result = vec![];

    result.extend(Resets(PADDING_START).apply(Some(start))?);
    result.extend(Resets(PADDING_END).apply(Some(end))?);

    Ok(result)
  }
  pub fn get(name: &str) -> Option<Expansion> {
    match name {
      "border" => Some(Copies(&[
        "borderTop",
        "borderInlineEnd",
        "borderBottom",
        "borderInlineStart",
      ])),
      "borderColor" => Some(Splits(&[
        "borderTopColor",
        "borderInlineEndColor",
        "borderBottomColor",
        "borderInlineStartColor",
      ])),
      "borderHorizontal" => Some(Copies(&["borderInlineStart", "borderInlineEnd"])),
      "borderStyle" => Some(Splits(&[
        "borderTopStyle",
        "borderInlineEndStyle",
        "borderBottomStyle",
        "borderInlineStartStyle",
      ])),
      "borderVertical" => Some(Copies(&["borderTop", "borderBottom"])),
      "borderWidth" => Some(Splits(&[
        "borderTopWidth",
        "borderInlineEndWidth",
        "borderBottomWidth",
        "borderInlineStartWidth",
      ])),
      "borderHorizontalColor" => Some(Copies(&["borderInlineStartColor", "borderInlineEndColor"])),
      "borderHorizontalStyle" => Some(Copies(&["borderInlineStartStyle", "borderInlineEndStyle"])),
      "borderHorizontalWidth" => Some(Copies(&["borderInlineStartWidth", "borderInlineEndWidth"])),
      "borderInlineColor" => Some(Copies(&["borderInlineStartColor", "borderInlineEndColor"])),
      "borderInlineStyle" => Some(Copies(&["borderInlineStartStyle", "borderInlineEndStyle"])),
      "borderInlineWidth" => Some(Copies(&["borderInlineStartWidth", "borderInlineEndWidth"])),
      "borderVerticalColor" => Some(Copies(&["borderTopColor", "borderBottomColor"])),
      "borderVerticalStyle" => Some(Copies(&["borderTopStyle", "borderBottomStyle"])),
      "borderVerticalWidth" => Some(Copies(&["borderTopWidth", "borderBottomWidth"])),
      "borderRadius" => Some(Splits(&[
        "borderStartStartRadius",
        "borderStartEndRadius",
        "borderEndEndRadius",
        "borderEndStartRadius",
      ])),
      "containIntrinsicSize" => Some(Computed(Shorthands::contain_intrinsic_size)),
      "inset" => Some(Splits(&[
        "top",
        "insetInlineEnd",
        "bottom",
        "insetInlineStart",
      ])),
      "insetInline" => Some(Computed(Shorthands::inset_inline)),
      "insetBlock" => Some(Splits(&["top", "bottom"])),
      "start" => Some(Resets(START)),
      "end" => Some(Resets(END)),
      "left" => Some(Resets(&["left", "insetInlineStart", "insetInlineEnd"])),
      "right" => Some(Resets(&["right", "insetInlineStart", "insetInlineEnd"])),
      "gap" => Some(Splits(&["rowGap", "columnGap"])),
      "listStyle" => Some(Computed(Shorthands::list_style)),
      "margin" => Some(Splits(&[
        "marginTop",
        "marginInlineEnd",
        "marginBottom",
        "marginInlineStart",
      ])),
      "marginHorizontal" => Some(Computed(Shorthands::margin_horizontal)),
      "marginStart" => Some(Resets(MARGIN_START)),
      "marginEnd" => Some(Resets(MARGIN_END)),
      "marginLeft" => Some(Resets(&[
        "marginLeft",
        "marginInlineStart",
        "marginInlineEnd",
      ])),
      "marginRight" => Some(Resets(&[
        "marginRight",
        "marginInlineStart",
        "marginInlineEnd",
      ])),
      "marginVertical" => Some(Splits(&["marginTop", "marginBottom"])),
      "overflow" => Some(Splits(&["overflowX", "overflowY"])),
      "padding" => Some(Splits(&[
        "paddingTop",
        "paddingInlineEnd",
        "paddingBottom",
        "paddingInlineStart",
      ])),
      "paddingHorizontal" => Some(Computed(Shorthands::padding_horizontal)),
      "paddingStart" => Some(Resets(PADDING_START)),
      "paddingEnd" => Some(Resets(PADDING_END)),
      "paddingLeft" => Some(Resets(&[
        "paddingLeft",
        "paddingInlineStart",
        "paddingInlineEnd",
      ])),
      "paddingRight" => Some(Resets(&[
        "paddingRight",
        "paddingInlineStart",
        "paddingInlineEnd",
      ])),
      "paddingVertical" => Some(Splits(&["paddingTop", "paddingBottom"])),

      _ => None,
    }
  }
}

/// `float` and `clear`: the logical values become the polyfill's variables.
fn logical_float(
  property: &'static str,
  value: Option<TRawValue>,
) -> Result<Vec<OrderPair>, String> {
  let var = match &value {
    Some(v) if v == "inline-start" || v == "start" => Some(LOGICAL_FLOAT_START_VAR),
    Some(v) if v == "inline-end" || v == "end" => Some(LOGICAL_FLOAT_END_VAR),
    _ => None,
  };
  let value = var.map_or(value, |var| Some(format!("var({var})").into()));
  Ok(vec![OrderPair(property.into(), value)])
}

/// The expansion of `property` under `legacy-expand-shorthands`: an alias first, then a
/// shorthand.
pub fn expansion(property: &str) -> Option<Expansion> {
  Some(match property {
    "insetBlockStart" => Resets(&["top"]),
    "insetBlockEnd" => Resets(&["bottom"]),
    "insetInlineStart" => Resets(START),
    "insetInlineEnd" => Resets(END),
    "blockSize" => Resets(&["height"]),
    "inlineSize" => Resets(&["width"]),
    "minBlockSize" => Resets(&["minHeight"]),
    "minInlineSize" => Resets(&["minWidth"]),
    "maxBlockSize" => Resets(&["maxHeight"]),
    "maxInlineSize" => Resets(&["maxWidth"]),
    "borderBlockWidth" => Copies(&["borderTopWidth", "borderBottomWidth"]),
    "borderBlockStyle" => Copies(&["borderTopStyle", "borderBottomStyle"]),
    "borderBlockColor" => Copies(&["borderTopColor", "borderBottomColor"]),
    "borderStart" => Resets(&["borderInlineStart"]),
    "borderEnd" => Resets(&["borderInlineEnd"]),
    "borderBlockStartWidth" => Resets(&["borderTopWidth"]),
    "borderBlockStartStyle" => Resets(&["borderTopStyle"]),
    "borderBlockStartColor" => Resets(&["borderTopColor"]),
    "borderBlockEndWidth" => Resets(&["borderBottomWidth"]),
    "borderBlockEndStyle" => Resets(&["borderBottomStyle"]),
    "borderBlockEndColor" => Resets(&["borderBottomColor"]),
    "borderInlineWidth" => Copies(&["borderInlineStartWidth", "borderInlineEndWidth"]),
    "borderInlineStyle" => Copies(&["borderInlineStartStyle", "borderInlineEndStyle"]),
    "borderInlineColor" => Copies(&["borderInlineStartColor", "borderInlineEndColor"]),
    "borderTopStartRadius" => Resets(&["borderStartStartRadius"]),
    "borderTopEndRadius" => Resets(&["borderStartEndRadius"]),
    "borderBottomStartRadius" => Resets(&["borderEndStartRadius"]),
    "borderBottomEndRadius" => Resets(&["borderEndEndRadius"]),
    "gridGap" => Splits(&["rowGap", "columnGap"]),
    "gridRowGap" => Resets(&["rowGap"]),
    "gridColumnGap" => Resets(&["columnGap"]),
    "marginBlock" => Splits(&["marginTop", "marginBottom"]),
    "marginBlockStart" => Resets(&["marginTop"]),
    "marginBlockEnd" => Resets(&["marginBottom"]),
    "marginInline" => Computed(Shorthands::margin_horizontal),
    "marginInlineStart" => Resets(&["marginInlineStart"]),
    "marginInlineEnd" => Resets(&["marginInlineEnd"]),
    "overflowBlock" => Resets(&["overflowY"]),
    "overflowInline" => Resets(&["overflowX"]),
    "paddingBlock" => Splits(&["paddingTop", "paddingBottom"]),
    "paddingBlockStart" => Resets(&["paddingTop"]),
    "paddingBlockEnd" => Resets(&["paddingBottom"]),
    "paddingInline" => Computed(Shorthands::padding_horizontal),
    "paddingInlineStart" => Resets(&["paddingInlineStart"]),
    "paddingInlineEnd" => Resets(&["paddingInlineEnd"]),
    "scrollMarginBlockStart" => Resets(&["scrollMarginTop"]),
    "scrollMarginBlockEnd" => Resets(&["scrollMarginBottom"]),
    "float" => Computed(|value| logical_float("float", value)),
    "clear" => Computed(|value| logical_float("clear", value)),
    _ => return Shorthands::get(property),
  })
}
