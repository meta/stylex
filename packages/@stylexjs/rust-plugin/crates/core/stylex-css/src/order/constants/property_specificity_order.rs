use crate::structures::order::Expansion::{self, Resets, Unsupported};

/// The expansion of `property` under `property-specificity`
/// (babel-plugin/src/shared/preprocess-rules/property-specificity.js): shorthands with several
/// longhands are not supported, and aliases rename.
#[rustfmt::skip]
pub fn expansion(property: &str) -> Option<Expansion> {
  Some(match property {
    "all" => Unsupported("all is not supported"),
    "animation" => Unsupported("animation is not supported"),
    "background" => Unsupported(
      "background is not supported. Use background-color, border-image etc. instead.",
    ),
    "border" => Unsupported(
      "border is not supported. Use border-width, border-style and border-color instead.",
    ),
    "borderInline" => Unsupported(
      "borderInline is not supported. Use borderInlineWidth, borderInlineStyle and \
       borderInlineColor instead.",
    ),
    "borderBlock" => Unsupported(
      "borderBlock is not supported. Use borderBlockWidth, borderBlockStyle and borderBlockColor \
       instead.",
    ),
    "borderTop" => Unsupported(
      "borderTop is not supported. Use borderTopWidth, borderTopStyle and borderTopColor \
       instead.",
    ),
    "borderInlineEnd" => Unsupported(
      "borderInlineEnd is not supported. Use borderInlineEndWidth, borderInlineEndStyle and \
       borderInlineEndColor instead.",
    ),
    "borderRight" => Unsupported(
      "borderRight is not supported. Use borderRightWidth, borderRightStyle and borderRightColor \
       instead.",
    ),
    "borderBottom" => Unsupported(
      "borderBottom is not supported. Use borderBottomWidth, borderBottomStyle and \
       borderBottomColor instead.",
    ),
    "borderInlineStart" => Unsupported(
      "borderInlineStart is not supported. Use borderInlineStartWidth, borderInlineStartStyle \
       and borderInlineStartColor instead.",
    ),
    "borderLeft" => Unsupported(
      "`borderLeft` is not supported. You could use `borderLeftWidth`, `borderLeftStyle` and \
       `borderLeftColor`, but it is preferable to use `borderInlineStartWidth`, \
       `borderInlineStartStyle` and `borderInlineStartColor`.",
    ),
    "borderHorizontal" => Unsupported(
      "borderInline is not supported. Use borderInlineWidth, borderInlineStyle and \
       borderInlineColor instead.",
    ),
    "borderVertical" => Unsupported(
      "borderBlock is not supported. Use borderBlockWidth, borderBlockStyle and borderBlockColor \
       instead.",
    ),
    "borderBlockStart" => Unsupported(
      "borderTop is not supported. Use borderTopWidth, borderTopStyle and borderTopColor \
       instead.",
    ),
    "borderEnd" => Unsupported(
      "borderInlineEnd is not supported. Use borderInlineEndWidth, borderInlineEndStyle and \
       borderInlineEndColor instead.",
    ),
    "borderBlockEnd" => Unsupported(
      "borderBottom is not supported. Use borderBottomWidth, borderBottomStyle and \
       borderBottomColor instead.",
    ),
    "borderStart" => Unsupported(
      "borderInlineStart is not supported. Use borderInlineStartWidth, borderInlineStartStyle \
       and borderInlineStartColor instead.",
    ),
    "blockSize" => Resets(&["height"]),
    "inlineSize" => Resets(&["width"]),
    "minBlockSize" => Resets(&["minHeight"]),
    "minInlineSize" => Resets(&["minWidth"]),
    "maxBlockSize" => Resets(&["maxHeight"]),
    "maxInlineSize" => Resets(&["maxWidth"]),
    "borderHorizontalWidth" => Resets(&["borderInlineWidth"]),
    "borderHorizontalStyle" => Resets(&["borderInlineStyle"]),
    "borderHorizontalColor" => Resets(&["borderInlineColor"]),
    "borderVerticalWidth" => Resets(&["borderBlockWidth"]),
    "borderVerticalStyle" => Resets(&["borderBlockStyle"]),
    "borderVerticalColor" => Resets(&["borderBlockColor"]),
    "borderBlockStartColor" => Resets(&["borderTopColor"]),
    "borderBlockEndColor" => Resets(&["borderBottomColor"]),
    "borderBlockStartStyle" => Resets(&["borderTopStyle"]),
    "borderBlockEndStyle" => Resets(&["borderBottomStyle"]),
    "borderBlockStartWidth" => Resets(&["borderTopWidth"]),
    "borderBlockEndWidth" => Resets(&["borderBottomWidth"]),
    "borderStartColor" => Resets(&["borderInlineStartColor"]),
    "borderEndColor" => Resets(&["borderInlineEndColor"]),
    "borderStartStyle" => Resets(&["borderInlineStartStyle"]),
    "borderEndStyle" => Resets(&["borderInlineEndStyle"]),
    "borderStartWidth" => Resets(&["borderInlineStartWidth"]),
    "borderEndWidth" => Resets(&["borderInlineEndWidth"]),
    "borderTopStartRadius" => Resets(&["borderStartStartRadius"]),
    "borderTopEndRadius" => Resets(&["borderStartEndRadius"]),
    "borderBottomStartRadius" => Resets(&["borderEndStartRadius"]),
    "borderBottomEndRadius" => Resets(&["borderEndEndRadius"]),
    "containIntrinsicBlockSize" => Resets(&["containIntrinsicHeight"]),
    "containIntrinsicInlineSize" => Resets(&["containIntrinsicWidth"]),
    "marginBlockStart" => Resets(&["marginTop"]),
    "marginBlockEnd" => Resets(&["marginBottom"]),
    "marginStart" => Resets(&["marginInlineStart"]),
    "marginEnd" => Resets(&["marginInlineEnd"]),
    "marginHorizontal" => Resets(&["marginInline"]),
    "marginVertical" => Resets(&["marginBlock"]),
    "overflowBlock" => Resets(&["overflowY"]),
    "overflowInline" => Resets(&["overflowX"]),
    "paddingBlockStart" => Resets(&["paddingTop"]),
    "paddingBlockEnd" => Resets(&["paddingBottom"]),
    "paddingStart" => Resets(&["paddingInlineStart"]),
    "paddingEnd" => Resets(&["paddingInlineEnd"]),
    "paddingHorizontal" => Resets(&["paddingInline"]),
    "paddingVertical" => Resets(&["paddingBlock"]),
    "scrollMarginBlockStart" => Resets(&["scrollMarginTop"]),
    "scrollMarginBlockEnd" => Resets(&["scrollMarginBottom"]),
    "insetBlockStart" => Resets(&["top"]),
    "insetBlockEnd" => Resets(&["bottom"]),
    "start" => Resets(&["insetInlineStart"]),
    "end" => Resets(&["insetInlineEnd"]),
    _ => return None,
  })
}
