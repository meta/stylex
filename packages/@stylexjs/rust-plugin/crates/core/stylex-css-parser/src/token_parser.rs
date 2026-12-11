/*!
Monadic token parser combinators for building CSS parsers.
*/

use crate::perr;
use crate::{
  CssParseError,
  token_types::{SimpleToken, TokenList},
};
use std::{
  fmt::{Debug, Display},
  rc::Rc,
};

/// Token parsers: `tokens::ident()`, `tokens::number()`, `tokens::dimension()`.
pub mod tokens {
  use super::*;

  pub fn ident() -> TokenParser<SimpleToken> {
    TokenParser::<SimpleToken>::token(SimpleToken::Ident(String::new()), Some("Ident"))
  }

  pub fn number() -> TokenParser<SimpleToken> {
    TokenParser::<SimpleToken>::token(SimpleToken::Number(0.0), Some("Number"))
  }

  pub fn dimension() -> TokenParser<SimpleToken> {
    let unit = String::new();
    TokenParser::<SimpleToken>::token(
      SimpleToken::Dimension { value: 0.0, unit },
      Some("Dimension"),
    )
  }
}

/// A parser function that takes a TokenList and returns T or Error
pub type RunFn<T> = Rc<dyn Fn(&mut TokenList) -> Result<T, CssParseError>>;

#[derive(Clone)]
pub struct TokenParser<T: Clone + Debug> {
  pub run: RunFn<T>,
  pub label: String,
}

impl<T: Clone + Debug + 'static> TokenParser<T> {
  /// Create a new TokenParser
  pub fn new<F>(parser_fn: F, label: impl Into<String>) -> Self
  where
    F: Fn(&mut TokenList) -> Result<T, CssParseError> + 'static,
  {
    Self {
      run: Rc::new(parser_fn),
      label: label.into(),
    }
  }

  /// Parse a CSS string and ensure all input is consumed
  pub fn parse_to_end(&self, css: &str) -> Result<T, CssParseError> {
    let mut tokens = TokenList::new(css);
    let initial_index = tokens.current_index;

    let output = (self.run)(&mut tokens);

    // Error decisions live in non-generic `parse_to_end_error` so they monomorphize once.
    let parse_error = output.as_ref().err().map(ToString::to_string);
    parse_to_end_error(&mut tokens, initial_index, &self.label, parse_error).map_or(output, Err)
  }

  /// Map the output of this parser using a function.
  pub fn map<U, F>(&self, f: F, label: Option<&str>) -> TokenParser<U>
  where
    U: Clone + Debug + 'static,
    F: Fn(T) -> U + 'static,
  {
    let run_fn = self.run.clone();
    let new_label = format!("{}.map({})", self.label, label.unwrap_or(""));

    TokenParser::new(
      move |tokens| {
        let current_index = tokens.current_index;
        let r = (run_fn)(tokens);
        rewind_if_err(tokens, current_index, r.is_err());
        r.map(&f)
      },
      &new_label,
    )
  }

  /// Flat map operation for chaining parsers.
  pub fn flat_map<U, F>(&self, f: F, label: Option<&str>) -> TokenParser<U>
  where
    U: Clone + Debug + 'static,
    F: Fn(T) -> TokenParser<U> + 'static,
  {
    let run_fn = self.run.clone();
    let new_label = format!("{}.flatMap({})", self.label, label.unwrap_or(""));

    TokenParser::new(
      move |tokens| {
        let current_index = tokens.current_index;
        let r1 = (run_fn)(tokens);
        rewind_if_err(tokens, current_index, r1.is_err());
        r1.and_then(|v| {
          let r2 = (f(v).run)(tokens);
          rewind_if_err(tokens, current_index, r2.is_err());
          r2
        })
      },
      &new_label,
    )
  }

  /// Apply a predicate to filter the results
  pub fn where_predicate<F>(&self, predicate: F, label: Option<&str>) -> TokenParser<T>
  where
    F: Fn(&T) -> bool + 'static,
  {
    let description = label.unwrap_or("");
    self.flat_map(
      move |output| {
        if predicate(&output) {
          TokenParser::always(output)
        } else {
          TokenParser::never()
        }
      },
      Some(description),
    )
  }

  /// Parse with prefix and suffix parsers.
  pub fn surrounded_by<P, S>(
    &self,
    prefix: TokenParser<P>,
    suffix: TokenParser<S>,
  ) -> TokenParser<T>
  where
    P: Clone + Debug + 'static,
    S: Clone + Debug + 'static,
  {
    let main_run = self.run.clone();
    let prefix_run = prefix.run.clone();
    let suffix_run = suffix.run.clone();
    let new_label = format!("{}.flatMap(surrounded_prefix)", prefix.label);

    TokenParser::new(
      move |tokens| {
        let current_index = tokens.current_index;
        let r_pre = (prefix_run)(tokens);
        rewind_if_err(tokens, current_index, r_pre.is_err());
        r_pre.and_then(|_| {
          let r_main = (main_run)(tokens);
          rewind_if_err(tokens, current_index, r_main.is_err());
          r_main.and_then(|value| {
            let r_suf = (suffix_run)(tokens);
            rewind_if_err(tokens, current_index, r_suf.is_err());
            r_suf.map(|_| value)
          })
        })
      },
      &new_label,
    )
  }

  /// Parser that always succeeds with the given value.
  pub fn always(value: T) -> TokenParser<T> {
    let label = always_make_label(std::any::type_name::<T>(), &format!("{:?}", value));
    TokenParser::new(move |_| Ok(value.clone()), &label)
  }

  /// Parser that always fails
  pub fn never() -> TokenParser<T> {
    TokenParser::new(|_| Err(perr("Never")), "Never")
  }

  /// Try multiple parsers in order.
  pub fn one_of(parsers: Vec<TokenParser<T>>) -> TokenParser<T> {
    TokenParser::new(
      move |tokens| {
        let mut errors = Vec::new();
        let index = tokens.current_index;

        for parser in &parsers {
          let r = (parser.run)(tokens);
          let failed = r.is_err();
          rewind_if_err(tokens, index, failed);
          if !failed {
            return r;
          }
          errors.extend(r.err());
        }

        Err(one_of_error(errors))
      },
      "oneOf",
    )
  }

  /// Parse a specific token type
  pub fn token(expected_token: SimpleToken, label: Option<&str>) -> TokenParser<SimpleToken> {
    let label_str = label
      .unwrap_or(&format!("{:?}", expected_token))
      .to_string();

    TokenParser::new(
      move |tokens| {
        let current_index = tokens.current_index;

        match_next_token(tokens, current_index, &expected_token)
      },
      &label_str,
    )
  }
}

impl<T: Clone + Debug> Display for TokenParser<T> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}", self.label)
  }
}

impl<T: Clone + Debug + 'static> TokenParser<T> {}

impl<T: Clone + Debug + 'static> TokenParser<T> {}

/// Consume the next token and check its discriminant matches `expected_token`; on mismatch or
/// end of input, rewind to `saved_index` and return `Err`.
pub fn match_next_token(
  tokens: &mut TokenList,
  saved_index: usize,
  expected_token: &SimpleToken,
) -> Result<SimpleToken, CssParseError> {
  // `consume_next_token` cannot fail; `unwrap_or(None)` folds the impossible `Err` into EOF.
  let result_opt = tokens.consume_next_token().ok().unwrap_or(None);
  match result_opt {
    Some(token) => {
      if std::mem::discriminant(&token) == std::mem::discriminant(expected_token) {
        Ok(token)
      } else {
        tokens.set_current_index(saved_index);
        Err(perr(format!(
          "Expected token type {:?}, got {:?}",
          expected_token, token
        )))
      }
    },
    None => {
      tokens.set_current_index(saved_index);
      Err(perr("Expected token, got end of input"))
    },
  }
}

/// The error a `parse_to_end` run surfaces, or `None` if all input was consumed.
/// Non-generic so its branches monomorphize once.
fn parse_to_end_error(
  tokens: &mut TokenList,
  initial_index: usize,
  label: &str,
  parse_error: Option<String>,
) -> Option<CssParseError> {
  if let Some(error) = parse_error {
    let consumed_tokens = tokens.slice(initial_index, Some(tokens.current_index));
    tokens.set_current_index(initial_index);
    return Some(CssParseError::ParseError {
      message: format!(
        "Expected {} but got {}\nConsumed tokens: {:?}",
        label, error, consumed_tokens
      ),
    });
  }

  // No parse error: ensure all input was consumed.
  if let Some(token) = tokens.peek_infallible() {
    let consumed_tokens = tokens.slice(initial_index, Some(tokens.current_index));
    return Some(CssParseError::ParseError {
      message: format!(
        "Expected end of input, got {:?} instead\nConsumed tokens: {:?}",
        token, consumed_tokens
      ),
    });
  }

  None
}

/// Rewind `tokens` to `saved_index` when `failed`; non-generic so it monomorphizes once.
pub fn rewind_if_err(tokens: &mut TokenList, saved_index: usize, failed: bool) {
  if failed {
    tokens.set_current_index(saved_index);
  }
}

/// Build the label string for `TokenParser::always`; non-generic so it monomorphizes once.
pub fn always_make_label(type_name: &str, debug_str: &str) -> String {
  if type_name == "()" {
    "optional".to_string()
  } else {
    format!("Always<{}>", debug_str)
  }
}

/// Build the `TokenParser::one_of` error when all parsers fail; non-generic.
pub fn one_of_error(errors: Vec<CssParseError>) -> CssParseError {
  CssParseError::ParseError {
    message: format!(
      "No parser matched\n{}",
      errors
        .iter()
        .map(|err| format!("- {}", err))
        .collect::<Vec<_>>()
        .join("\n")
    ),
  }
}
