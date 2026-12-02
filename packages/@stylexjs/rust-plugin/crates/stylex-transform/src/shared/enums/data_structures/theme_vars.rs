use stylex_state::theme_ref::ThemeRef;
use stylex_values::KeyValue;

/// Where a theme reads its overridden variable names from: a same-module `defineVars` object or
/// an imported variable group.
pub(crate) enum ThemeVars {
  Object(Vec<KeyValue>),
  Group(ThemeRef),
}
