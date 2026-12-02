use stylex_state::types::FlatCompiledStyles;

/// What one `stylex`-family call is replaced by: a class name string or a set of compiled values.
#[derive(Debug, Clone)]
pub(crate) enum FnResult<'a> {
  /// The class name string the call is replaced by (as a string literal).
  ClassName(String),
  Values(FlatCompiledStyles<'a>),
}
