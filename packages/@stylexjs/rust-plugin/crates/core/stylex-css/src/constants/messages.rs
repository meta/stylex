// Functions that generate messages with parameters

pub static LINT_UNCLOSED_FUNCTION: &str = "Rule contains an unclosed function";

pub static LINT_UNCLOSED_STRING: &str = "Rule contains an unclosed string";

pub static LINT_VALUE_NESTED_TOO_DEEPLY: &str =
  "Rule contains a value nested more deeply than the compiler supports";

pub static LINT_VALUE_HAS_NO_TOKENS: &str = "Rule contains a value with nothing to normalize";

/// An `!important` Babel's handler cannot remove cleanly (it may be nested, not misplaced).
pub static LINT_IMPORTANT_NOT_LAST: &str =
  "Rule contains an importance annotation the compiler cannot remove from the value";
