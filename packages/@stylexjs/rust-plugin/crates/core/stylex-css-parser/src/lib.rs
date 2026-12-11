//! CSS value parser for StyleX: token parser combinators, parsers for CSS value types, and media
//! query parsing and validation.

pub mod at_queries;
mod css_types;
mod token_parser;
mod token_types;

/// Error type for CSS parsing operations.
#[derive(Debug, Clone)]
pub enum CssParseError {
  ParseError { message: String },
}

impl std::fmt::Display for CssParseError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let Self::ParseError { message } = self;
    write!(f, "Parse error: {message}")
  }
}

impl std::error::Error for CssParseError {}

/// A [`CssParseError`] with `message`.
pub(crate) fn perr(message: impl Into<String>) -> CssParseError {
  CssParseError::ParseError {
    message: message.into(),
  }
}

/// Result type for CSS parsing operations.
pub type CssResult<T> = std::result::Result<T, CssParseError>;
