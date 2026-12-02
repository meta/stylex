use stylex_oxc_ast::ast::ObjectProperty as KeyValueProp;

use stylex_state::theme_ref::ThemeRef;

/// Where a theme reads its overridden variable names from: a same-module `defineVars` object or
/// an imported variable group.
pub(crate) enum ThemeVars<'a> {
  Object(Vec<&'a KeyValueProp<'a>>),
  Group(ThemeRef),
}
