// Using MDN data as a source of truth to populate the above sets
// by group in alphabetical order:

pub static ROOT_FONT_SIZE: i8 = 16;

pub static CSS_CONTENT_FUNCTIONS: [&str; 7] = [
  "attr(",
  "counter(",
  "counters(",
  "url(",
  "linear-gradient(",
  "image-set(",
  "var(--",
];

pub static CSS_CONTENT_KEYWORDS: [&str; 11] = [
  "normal",
  "none",
  "open-quote",
  "close-quote",
  "no-open-quote",
  "no-close-quote",
  "inherit",
  "initial",
  "revert",
  "revert-layer",
  "unset",
];

/// Custom property for the logical float/clear polyfill's start direction (`left` in LTR).
pub static LOGICAL_FLOAT_START_VAR: &str = "--stylex-logical-start";

/// Custom property for the logical float/clear polyfill's end direction (`right` in LTR).
pub static LOGICAL_FLOAT_END_VAR: &str = "--stylex-logical-end";
