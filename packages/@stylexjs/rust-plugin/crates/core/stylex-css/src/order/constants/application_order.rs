use crate::structures::order::Expansion::{self, Resets, Unsupported};

/// The expansion of `property` under `application-order`
/// (babel-plugin/src/shared/preprocess-rules/application-order.js): the shorthand keeps its
/// value, and every longhand it covers is reset, in Babel's order.
#[rustfmt::skip]
pub fn expansion(property: &str) -> Option<Expansion> {
  Some(match property {
    "all" => Unsupported("all is not supported"),
    "animation" => Resets(&[
      "animation", "animationComposition", "animationName", "animationDuration",
      "animationTimingFunction", "animationDelay", "animationIterationCount", "animationDirection",
      "animationFillMode", "animationPlayState", "animationRange", "animationRangeEnd",
      "animationRangeStart", "animationTimeline",
    ]),
    "animationRange" => Resets(&["animationRange", "animationRangeEnd", "animationRangeStart"]),
    "background" => Resets(&[
      "background", "backgroundAttachment", "backgroundClip", "backgroundColor", "backgroundImage",
      "backgroundOrigin", "backgroundPosition", "backgroundPositionX", "backgroundPositionY",
      "backgroundRepeat", "backgroundSize",
    ]),
    "backgroundPosition" => Resets(&[
      "backgroundPosition", "backgroundPositionX", "backgroundPositionY",
    ]),
    "border" => Resets(&[
      "border", "borderWidth", "borderInlineWidth", "borderInlineStartWidth", "borderLeftWidth",
      "borderInlineEndWidth", "borderRightWidth", "borderBlockWidth", "borderTopWidth",
      "borderBottomWidth", "borderStyle", "borderInlineStyle", "borderInlineStartStyle",
      "borderLeftStyle", "borderInlineEndStyle", "borderRightStyle", "borderBlockStyle",
      "borderTopStyle", "borderBottomStyle", "borderColor", "borderInlineColor",
      "borderInlineStartColor", "borderLeftColor", "borderInlineEndColor", "borderRightColor",
      "borderBlockColor", "borderTopColor", "borderBottomColor",
    ]),
    "borderInline" => Resets(&[
      "borderInline", "borderInlineWidth", "borderInlineStartWidth", "borderLeftWidth",
      "borderInlineEndWidth", "borderRightWidth", "borderInlineStyle", "borderInlineStartStyle",
      "borderLeftStyle", "borderInlineEndStyle", "borderRightStyle", "borderInlineColor",
      "borderInlineStartColor", "borderLeftColor", "borderInlineEndColor", "borderRightColor",
    ]),
    "borderBlock" => Resets(&[
      "borderBlock", "borderBlockWidth", "borderTopWidth", "borderBottomWidth", "borderBlockStyle",
      "borderTopStyle", "borderBottomStyle", "borderBlockColor", "borderTopColor",
      "borderBottomColor",
    ]),
    "borderTop" => Resets(&["borderTop", "borderTopWidth", "borderTopStyle", "borderTopColor"]),
    "borderInlineEnd" => Resets(&[
      "borderInlineEnd", "borderInlineEndWidth", "borderLeftWidth", "borderRightWidth",
      "borderInlineEndStyle", "borderLeftStyle", "borderRightStyle", "borderInlineEndColor",
      "borderLeftColor", "borderRightColor",
    ]),
    "borderRight" => Resets(&[
      "borderRight", "borderRightWidth", "borderInlineStartWidth", "borderInlineEndWidth",
      "borderRightStyle", "borderInlineStartStyle", "borderInlineEndStyle", "borderRightColor",
      "borderInlineStartColor", "borderInlineEndColor",
    ]),
    "borderBottom" => Resets(&[
      "borderBottom", "borderBottomWidth", "borderBottomStyle", "borderBottomColor",
    ]),
    "borderInlineStart" => Resets(&[
      "borderInlineStart", "borderInlineStartWidth", "borderLeftWidth", "borderRightWidth",
      "borderInlineStartStyle", "borderLeftStyle", "borderRightStyle", "borderInlineStartColor",
      "borderLeftColor", "borderRightColor",
    ]),
    "borderLeft" => Resets(&[
      "borderLeft", "borderLeftWidth", "borderInlineStartWidth", "borderInlineEndWidth",
      "borderLeftStyle", "borderInlineStartStyle", "borderInlineEndStyle", "borderLeftColor",
      "borderInlineStartColor", "borderInlineEndColor",
    ]),
    "borderInlineWidth" => Resets(&[
      "borderInlineWidth", "borderInlineStartWidth", "borderLeftWidth", "borderInlineEndWidth",
      "borderRightWidth",
    ]),
    "borderInlineStyle" => Resets(&[
      "borderInlineStyle", "borderInlineStartStyle", "borderLeftStyle", "borderInlineEndStyle",
      "borderRightStyle",
    ]),
    "borderInlineColor" => Resets(&[
      "borderInlineColor", "borderInlineStartColor", "borderLeftColor", "borderInlineEndColor",
      "borderRightColor",
    ]),
    "borderBlockWidth" => Resets(&["borderBlockWidth", "borderTopWidth", "borderBottomWidth"]),
    "borderBlockStyle" => Resets(&["borderBlockStyle", "borderTopStyle", "borderBottomStyle"]),
    "borderBlockColor" => Resets(&["borderBlockColor", "borderTopColor", "borderBottomColor"]),
    "borderColor" => Resets(&[
      "borderColor", "borderInlineColor", "borderInlineStartColor", "borderLeftColor",
      "borderInlineEndColor", "borderRightColor", "borderBlockColor", "borderTopColor",
      "borderBottomColor",
    ]),
    "borderStyle" => Resets(&[
      "borderStyle", "borderInlineStyle", "borderInlineStartStyle", "borderLeftStyle",
      "borderInlineEndStyle", "borderRightStyle", "borderBlockStyle", "borderTopStyle",
      "borderBottomStyle",
    ]),
    "borderWidth" => Resets(&[
      "borderWidth", "borderInlineWidth", "borderInlineStartWidth", "borderLeftWidth",
      "borderInlineEndWidth", "borderRightWidth", "borderBlockWidth", "borderTopWidth",
      "borderBottomWidth",
    ]),
    "borderInlineStartColor" => Resets(&[
      "borderInlineStartColor", "borderLeftColor", "borderRightColor",
    ]),
    "borderInlineEndColor" => Resets(&[
      "borderInlineEndColor", "borderLeftColor", "borderRightColor",
    ]),
    "borderInlineStartStyle" => Resets(&[
      "borderInlineStartStyle", "borderLeftStyle", "borderRightStyle",
    ]),
    "borderInlineEndStyle" => Resets(&[
      "borderInlineEndStyle", "borderLeftStyle", "borderRightStyle",
    ]),
    "borderInlineStartWidth" => Resets(&[
      "borderInlineStartWidth", "borderLeftWidth", "borderRightWidth",
    ]),
    "borderInlineEndWidth" => Resets(&[
      "borderInlineEndWidth", "borderLeftWidth", "borderRightWidth",
    ]),
    "borderLeftColor" => Resets(&[
      "borderLeftColor", "borderInlineStartColor", "borderInlineEndColor",
    ]),
    "borderRightColor" => Resets(&[
      "borderRightColor", "borderInlineStartColor", "borderInlineEndColor",
    ]),
    "borderLeftStyle" => Resets(&[
      "borderLeftStyle", "borderInlineStartStyle", "borderInlineEndStyle",
    ]),
    "borderRightStyle" => Resets(&[
      "borderRightStyle", "borderInlineStartStyle", "borderInlineEndStyle",
    ]),
    "borderLeftWidth" => Resets(&[
      "borderLeftWidth", "borderInlineStartWidth", "borderInlineEndWidth",
    ]),
    "borderRightWidth" => Resets(&[
      "borderRightWidth", "borderInlineStartWidth", "borderInlineEndWidth",
    ]),
    "borderRadius" => Resets(&[
      "borderRadius", "borderStartStartRadius", "borderStartEndRadius", "borderEndStartRadius",
      "borderEndEndRadius", "borderTopLeftRadius", "borderTopRightRadius", "borderBottomLeftRadius",
      "borderBottomRightRadius",
    ]),
    "borderStartStartRadius" => Resets(&[
      "borderStartStartRadius", "borderTopLeftRadius", "borderTopRightRadius",
    ]),
    "borderStartEndRadius" => Resets(&[
      "borderStartEndRadius", "borderTopLeftRadius", "borderTopRightRadius",
    ]),
    "borderEndStartRadius" => Resets(&[
      "borderEndStartRadius", "borderBottomLeftRadius", "borderBottomRightRadius",
    ]),
    "borderEndEndRadius" => Resets(&[
      "borderEndEndRadius", "borderBottomLeftRadius", "borderBottomRightRadius",
    ]),
    "borderTopLeftRadius" => Resets(&[
      "borderTopLeftRadius", "borderStartStartRadius", "borderStartEndRadius",
    ]),
    "borderTopRightRadius" => Resets(&[
      "borderTopRightRadius", "borderStartStartRadius", "borderStartEndRadius",
    ]),
    "borderBottomLeftRadius" => Resets(&[
      "borderBottomLeftRadius", "borderEndStartRadius", "borderEndEndRadius",
    ]),
    "borderBottomRightRadius" => Resets(&[
      "borderBottomRightRadius", "borderEndStartRadius", "borderEndEndRadius",
    ]),
    "cornerShape" => Resets(&[
      "cornerShape", "cornerStartStartShape", "cornerStartEndShape", "cornerEndStartShape",
      "cornerEndEndShape", "cornerTopLeftShape", "cornerTopRightShape", "cornerBottomLeftShape",
      "cornerBottomRightShape",
    ]),
    "cornerStartStartShape" => Resets(&[
      "cornerStartStartShape", "cornerTopLeftShape", "cornerTopRightShape",
    ]),
    "cornerStartEndShape" => Resets(&[
      "cornerStartEndShape", "cornerTopLeftShape", "cornerTopRightShape",
    ]),
    "cornerEndStartShape" => Resets(&[
      "cornerEndStartShape", "cornerBottomLeftShape", "cornerBottomRightShape",
    ]),
    "cornerEndEndShape" => Resets(&[
      "cornerEndEndShape", "cornerBottomLeftShape", "cornerBottomRightShape",
    ]),
    "cornerTopLeftShape" => Resets(&[
      "cornerTopLeftShape", "cornerStartStartShape", "cornerStartEndShape",
    ]),
    "cornerTopRightShape" => Resets(&[
      "cornerTopRightShape", "cornerStartStartShape", "cornerStartEndShape",
    ]),
    "cornerBottomLeftShape" => Resets(&[
      "cornerBottomLeftShape", "cornerEndStartShape", "cornerEndEndShape",
    ]),
    "cornerBottomRightShape" => Resets(&[
      "cornerBottomRightShape", "cornerEndStartShape", "cornerEndEndShape",
    ]),
    "borderImage" => Resets(&[
      "borderImage", "borderImageOutset", "borderImageRepeat", "borderImageSlice",
      "borderImageSource", "borderImageWidth",
    ]),
    "columnRule" => Resets(&[
      "columnRule", "columnRuleColor", "columnRuleStyle", "columnRuleWidth",
    ]),
    "columns" => Resets(&["columns", "columnCount", "columnWidth"]),
    "container" => Resets(&["container", "containerName", "containerType"]),
    "containIntrinsicSize" => Resets(&[
      "containIntrinsicSize", "containIntrinsicWidth", "containIntrinsicHeight",
    ]),
    "flex" => Resets(&["flex", "flexGrow", "flexShrink", "flexBasis"]),
    "flexFlow" => Resets(&["flexFlow", "flexDirection", "flexWrap"]),
    "font" => Resets(&[
      "font", "fontFamily", "fontSize", "fontStretch", "fontStyle", "fontVariant",
      "fontVariantAlternates", "fontVariantCaps", "fontVariantEastAsian", "fontVariantEmoji",
      "fontVariantLigatures", "fontVariantNumeric", "fontVariantPosition", "fontWeight",
      "lineHeight",
    ]),
    "fontVariant" => Resets(&[
      "fontVariant", "fontVariantAlternates", "fontVariantCaps", "fontVariantEastAsian",
      "fontVariantEmoji", "fontVariantLigatures", "fontVariantNumeric", "fontVariantPosition",
    ]),
    "gap" => Resets(&["gap", "rowGap", "columnGap"]),
    "grid" => Resets(&[
      "grid", "gridTemplate", "gridTemplateAreas", "gridTemplateColumns", "gridTemplateRows",
      "gridAutoRows", "gridAutoColumns", "gridAutoFlow",
    ]),
    "gridArea" => Resets(&[
      "gridArea", "gridRow", "gridRowStart", "gridRowEnd", "gridColumn", "gridColumnStart",
      "gridColumnEnd",
    ]),
    "gridRow" => Resets(&["gridRow", "gridRowStart", "gridRowEnd"]),
    "gridColumn" => Resets(&["gridColumn", "gridColumnStart", "gridColumnEnd"]),
    "gridTemplate" => Resets(&[
      "gridTemplate", "gridTemplateAreas", "gridTemplateColumns", "gridTemplateRows",
    ]),
    "inset" => Resets(&[
      "inset", "insetInline", "insetInlineStart", "insetInlineEnd", "left", "right", "insetBlock",
      "top", "bottom",
    ]),
    "insetInline" => Resets(&[
      "insetInline", "insetInlineStart", "insetInlineEnd", "left", "right",
    ]),
    "insetBlock" => Resets(&["insetBlock", "top", "bottom"]),
    "insetInlineStart" => Resets(&["insetInlineStart", "left", "right"]),
    "insetInlineEnd" => Resets(&["insetInlineEnd", "left", "right"]),
    "left" => Resets(&["left", "insetInlineStart", "insetInlineEnd"]),
    "right" => Resets(&["right", "insetInlineStart", "insetInlineEnd"]),
    "listStyle" => Resets(&["listStyle", "listStyleImage", "listStylePosition", "listStyleType"]),
    "margin" => Resets(&[
      "margin", "marginInline", "marginInlineStart", "marginLeft", "marginInlineEnd", "marginRight",
      "marginBlock", "marginTop", "marginBottom",
    ]),
    "marginInline" => Resets(&[
      "marginInline", "marginInlineStart", "marginLeft", "marginInlineEnd", "marginRight",
    ]),
    "marginBlock" => Resets(&["marginBlock", "marginTop", "marginBottom"]),
    "marginInlineStart" => Resets(&["marginInlineStart", "marginLeft", "marginRight"]),
    "marginInlineEnd" => Resets(&["marginInlineEnd", "marginLeft", "marginRight"]),
    "marginLeft" => Resets(&["marginLeft", "marginInlineStart", "marginInlineEnd"]),
    "marginRight" => Resets(&["marginRight", "marginInlineStart", "marginInlineEnd"]),
    "mask" => Resets(&[
      "mask", "maskClip", "maskComposite", "maskImage", "maskMode", "maskOrigin", "maskPosition",
      "maskRepeat", "maskSize",
    ]),
    "maskBorder" => Resets(&[
      "maskBorder", "maskBorderMode", "maskBorderOutset", "maskBorderRepeat", "maskBorderSlice",
      "maskBorderSource", "maskBorderWidth",
    ]),
    "offset" => Resets(&[
      "offset", "offsetAnchor", "offsetDistance", "offsetPath", "offsetPosition", "offsetRotate",
    ]),
    "outline" => Resets(&[
      "outline", "outlineColor", "outlineOffset", "outlineStyle", "outlineWidth",
    ]),
    "overflow" => Resets(&["overflow", "overflowX", "overflowY"]),
    "padding" => Resets(&[
      "padding", "paddingInline", "paddingStart", "paddingLeft", "paddingEnd", "paddingRight",
      "paddingBlock", "paddingTop", "paddingBottom",
    ]),
    "paddingInline" => Resets(&[
      "paddingInline", "paddingStart", "paddingLeft", "paddingEnd", "paddingRight",
    ]),
    "paddingBlock" => Resets(&["paddingBlock", "paddingTop", "paddingBottom"]),
    "paddingInlineStart" => Resets(&["paddingInlineStart", "paddingLeft", "paddingRight"]),
    "paddingInlineEnd" => Resets(&["paddingInlineEnd", "paddingLeft", "paddingRight"]),
    "paddingLeft" => Resets(&["paddingLeft", "paddingInlineStart", "paddingInlineEnd"]),
    "paddingRight" => Resets(&["paddingRight", "paddingInlineStart", "paddingInlineEnd"]),
    "placeContent" => Resets(&["placeContent", "alignContent", "justifyContent"]),
    "placeItems" => Resets(&["placeItems", "alignItems", "justifyItems"]),
    "placeSelf" => Resets(&["placeSelf", "alignSelf", "justifySelf"]),
    "scrollMargin" => Resets(&[
      "scrollMargin", "scrollMarginBlock", "scrollMarginTop", "scrollMarginBottom",
      "scrollMarginInline", "scrollMarginInlineStart", "scrollMarginInlineEnd", "scrollMarginLeft",
      "scrollMarginRight",
    ]),
    "scrollMarginBlock" => Resets(&["scrollMarginBlock", "scrollMarginTop", "scrollMarginBottom"]),
    "scrollMarginInline" => Resets(&[
      "scrollMarginInline", "scrollMarginInlineStart", "scrollMarginInlineEnd", "scrollMarginLeft",
      "scrollMarginRight",
    ]),
    "scrollMarginInlineStart" => Resets(&[
      "scrollMarginInlineStart", "scrollMarginLeft", "scrollMarginRight",
    ]),
    "scrollMarginInlineEnd" => Resets(&[
      "scrollMarginInlineEnd", "scrollMarginLeft", "scrollMarginRight",
    ]),
    "scrollMarginLeft" => Resets(&[
      "scrollMarginLeft", "scrollMarginInlineStart", "scrollMarginInlineEnd",
    ]),
    "scrollMarginRight" => Resets(&[
      "scrollMarginRight", "scrollMarginInlineStart", "scrollMarginInlineEnd",
    ]),
    "scrollPadding" => Resets(&[
      "scrollPadding", "scrollPaddingBlock", "scrollPaddingTop", "scrollPaddingBottom",
      "scrollPaddingInline", "scrollPaddingInlineStart", "scrollPaddingInlineEnd",
      "scrollPaddingLeft", "scrollPaddingRight",
    ]),
    "scrollPaddingBlock" => Resets(&[
      "scrollPaddingBlock", "scrollPaddingTop", "scrollPaddingBottom",
    ]),
    "scrollPaddingInline" => Resets(&[
      "scrollPaddingInline", "scrollPaddingInlineStart", "scrollPaddingInlineEnd",
      "scrollPaddingLeft", "scrollPaddingRight",
    ]),
    "scrollPaddingInlineStart" => Resets(&[
      "scrollPaddingInlineStart", "scrollPaddingLeft", "scrollPaddingRight",
    ]),
    "scrollPaddingInlineEnd" => Resets(&[
      "scrollPaddingInlineEnd", "scrollPaddingLeft", "scrollPaddingRight",
    ]),
    "scrollPaddingLeft" => Resets(&[
      "scrollPaddingLeft", "scrollPaddingInlineStart", "scrollPaddingInlineEnd",
    ]),
    "scrollPaddingRight" => Resets(&[
      "scrollPaddingRight", "scrollPaddingInlineStart", "scrollPaddingInlineEnd",
    ]),
    "scrollSnapType" => Resets(&["scrollSnapType", "scrollSnapTypeX", "scrollSnapTypeY"]),
    "scrollTimeline" => Resets(&["scrollTimeline", "scrollTimelineName", "scrollTimelineAxis"]),
    "textDecoration" => Resets(&[
      "textDecoration", "textDecorationColor", "textDecorationLine", "textDecorationStyle",
      "textDecorationThickness",
    ]),
    "textEmphasis" => Resets(&["textEmphasis", "textEmphasisColor", "textEmphasisStyle"]),
    "transition" => Resets(&[
      "transition", "transitionBehavior", "transitionDelay", "transitionDuration",
      "transitionProperty", "transitionTimingFunction",
    ]),
    "borderHorizontal" => Resets(&[
      "borderInline", "borderInlineWidth", "borderInlineStartWidth", "borderLeftWidth",
      "borderInlineEndWidth", "borderRightWidth", "borderInlineStyle", "borderInlineStartStyle",
      "borderLeftStyle", "borderInlineEndStyle", "borderRightStyle", "borderInlineColor",
      "borderInlineStartColor", "borderLeftColor", "borderInlineEndColor", "borderRightColor",
    ]),
    "borderVertical" => Resets(&[
      "borderBlock", "borderBlockWidth", "borderTopWidth", "borderBottomWidth", "borderBlockStyle",
      "borderTopStyle", "borderBottomStyle", "borderBlockColor", "borderTopColor",
      "borderBottomColor",
    ]),
    "borderBlockStart" => Resets(&[
      "borderTop", "borderTopWidth", "borderTopStyle", "borderTopColor",
    ]),
    "borderEnd" => Resets(&[
      "borderInlineEnd", "borderInlineEndWidth", "borderLeftWidth", "borderRightWidth",
      "borderInlineEndStyle", "borderLeftStyle", "borderRightStyle", "borderInlineEndColor",
      "borderLeftColor", "borderRightColor",
    ]),
    "borderBlockEnd" => Resets(&[
      "borderBottom", "borderBottomWidth", "borderBottomStyle", "borderBottomColor",
    ]),
    "borderStart" => Resets(&[
      "borderInlineStart", "borderInlineStartWidth", "borderLeftWidth", "borderRightWidth",
      "borderInlineStartStyle", "borderLeftStyle", "borderRightStyle", "borderInlineStartColor",
      "borderLeftColor", "borderRightColor",
    ]),
    "blockSize" => Resets(&["height"]),
    "inlineSize" => Resets(&["width"]),
    "minBlockSize" => Resets(&["minHeight"]),
    "minInlineSize" => Resets(&["minWidth"]),
    "maxBlockSize" => Resets(&["maxHeight"]),
    "maxInlineSize" => Resets(&["maxWidth"]),
    "borderHorizontalWidth" => Resets(&[
      "borderInlineWidth", "borderInlineStartWidth", "borderLeftWidth", "borderInlineEndWidth",
      "borderRightWidth",
    ]),
    "borderHorizontalStyle" => Resets(&[
      "borderInlineStyle", "borderInlineStartStyle", "borderLeftStyle", "borderInlineEndStyle",
      "borderRightStyle",
    ]),
    "borderHorizontalColor" => Resets(&[
      "borderInlineColor", "borderInlineStartColor", "borderLeftColor", "borderInlineEndColor",
      "borderRightColor",
    ]),
    "borderVerticalWidth" => Resets(&["borderBlockWidth", "borderTopWidth", "borderBottomWidth"]),
    "borderVerticalStyle" => Resets(&["borderBlockStyle", "borderTopStyle", "borderBottomStyle"]),
    "borderVerticalColor" => Resets(&["borderBlockColor", "borderTopColor", "borderBottomColor"]),
    "borderBlockStartColor" => Resets(&["borderTopColor"]),
    "borderBlockEndColor" => Resets(&["borderBottomColor"]),
    "borderBlockStartStyle" => Resets(&["borderTopStyle"]),
    "borderBlockEndStyle" => Resets(&["borderBottomStyle"]),
    "borderBlockStartWidth" => Resets(&["borderTopWidth"]),
    "borderBlockEndWidth" => Resets(&["borderBottomWidth"]),
    "borderStartColor" => Resets(&[
      "borderInlineStartColor", "borderLeftColor", "borderRightColor",
    ]),
    "borderEndColor" => Resets(&["borderInlineEndColor", "borderLeftColor", "borderRightColor"]),
    "borderStartStyle" => Resets(&[
      "borderInlineStartStyle", "borderLeftStyle", "borderRightStyle",
    ]),
    "borderEndStyle" => Resets(&["borderInlineEndStyle", "borderLeftStyle", "borderRightStyle"]),
    "borderStartWidth" => Resets(&[
      "borderInlineStartWidth", "borderLeftWidth", "borderRightWidth",
    ]),
    "borderEndWidth" => Resets(&["borderInlineEndWidth", "borderLeftWidth", "borderRightWidth"]),
    "borderTopStartRadius" => Resets(&["borderStartStartRadius"]),
    "borderTopEndRadius" => Resets(&["borderStartEndRadius"]),
    "borderBottomStartRadius" => Resets(&["borderEndStartRadius"]),
    "borderBottomEndRadius" => Resets(&["borderEndEndRadius"]),
    "containIntrinsicBlockSize" => Resets(&["containIntrinsicHeight"]),
    "containIntrinsicInlineSize" => Resets(&["containIntrinsicWidth"]),
    "gridGap" => Resets(&["gap", "rowGap", "columnGap"]),
    "gridRowGap" => Resets(&["rowGap"]),
    "gridColumnGap" => Resets(&["columnGap"]),
    "marginBlockStart" => Resets(&["marginTop"]),
    "marginBlockEnd" => Resets(&["marginBottom"]),
    "marginStart" => Resets(&["marginInlineStart", "marginLeft", "marginRight"]),
    "marginEnd" => Resets(&["marginInlineEnd", "marginLeft", "marginRight"]),
    "marginHorizontal" => Resets(&[
      "marginInline", "marginInlineStart", "marginLeft", "marginInlineEnd", "marginRight",
    ]),
    "marginVertical" => Resets(&["marginBlock", "marginTop", "marginBottom"]),
    "overflowBlock" => Resets(&["overflowY"]),
    "overflowInline" => Resets(&["overflowX"]),
    "paddingBlockStart" => Resets(&["paddingTop"]),
    "paddingBlockEnd" => Resets(&["paddingBottom"]),
    "paddingStart" => Resets(&["paddingInlineStart", "paddingLeft", "paddingRight"]),
    "paddingEnd" => Resets(&["paddingInlineEnd", "paddingLeft", "paddingRight"]),
    "paddingHorizontal" => Resets(&[
      "paddingInline", "paddingStart", "paddingLeft", "paddingEnd", "paddingRight",
    ]),
    "paddingVertical" => Resets(&["paddingBlock", "paddingTop", "paddingBottom"]),
    "scrollMarginBlockStart" => Resets(&["scrollMarginTop"]),
    "scrollMarginBlockEnd" => Resets(&["scrollMarginBottom"]),
    "insetBlockStart" => Resets(&["top"]),
    "insetBlockEnd" => Resets(&["bottom"]),
    "start" => Resets(&["insetInlineStart", "left", "right"]),
    "end" => Resets(&["insetInlineEnd", "left", "right"]),
    _ => return None,
  })
}
