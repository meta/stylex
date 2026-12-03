use super::*;
/// Scalar text boundary for APIs which require a Rust string.
/// Evaluation itself retains WTF-8/UTF-16; an unpaired unit is a refusal here, never U+FFFD, an empty property, or a panic from the upstream infallible string converter.
pub(super) fn literal_text(literal: &Expr<'_>) -> Option<String> {
  match literal {
    Expr::StringLiteral(text) => text.value.as_str().map(str::to_owned),
    Expr::NumericLiteral(number) => Some(stylex_js::native::number_string(number.value)),
    Expr::BooleanLiteral(value) => Some(value.value.to_string()),
    Expr::NullLiteral(_) => Some("null".into()),
    _ => None,
  }
}
