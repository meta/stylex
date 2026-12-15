/*!
CSS `calc()` expression parsing with operator precedence.
*/

use stylex_css::stylex_unreachable;
use stylex_css::utils::number::write_js_number;

use crate::perr;
use crate::{
  CssParseError,
  css_types::{calc_constant::CalcConstant, common_types::Percentage, length::Length},
  token_parser::TokenParser,
  token_types::{SimpleToken, TokenList},
};
use std::fmt::{self, Display};

/// The two sides of `+`, `-`, `*` or `/`.
#[derive(Debug, Clone, PartialEq)]
pub struct Operands {
  pub left: Box<CalcValue>,
  pub right: Box<CalcValue>,
}

impl Operands {
  pub fn new(left: CalcValue, right: CalcValue) -> Self {
    Self {
      left: Box::new(left),
      right: Box::new(right),
    }
  }
}

/// Group (parenthesized expression): { type: 'group', expr: CalcValue }
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
  pub expr: Box<CalcValue>,
}

impl Group {
  pub fn new(expr: CalcValue) -> Self {
    Self {
      expr: Box::new(expr),
    }
  }
}

/// Union type for calc values and operators during parsing
#[derive(Debug, Clone, PartialEq)]
pub enum CalcValueOrOperator {
  Value(CalcValue),
  Operator(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CalcValue {
  Number(f64),
  Dimension(Length),
  Percentage(Percentage),
  Constant(CalcConstant),
  Addition(Operands),
  Subtraction(Operands),
  Multiplication(Operands),
  Division(Operands),
  Group(Group),
}

fn skip_whitespace(tokens: &mut TokenList) -> bool {
  let mut consumed = false;
  while let Ok(Some(SimpleToken::Whitespace)) = tokens.peek() {
    tokens.consume_next_token_infallible();
    consumed = true;
  }
  consumed
}

impl CalcValue {
  /// Parse a basic calc value: number, dimension, percentage, or constant.
  fn parse_calc_value(tokens: &mut TokenList) -> Result<CalcValue, CssParseError> {
    let token = tokens.consume_next_token_infallible().ok_or(perr(
      "Expected Number, Dimension, Percentage, or Constant token",
    ))?;

    match token {
      SimpleToken::Number(value) => Ok(CalcValue::Number(value)),
      SimpleToken::Dimension { value, unit } => Ok(CalcValue::Dimension(Length::new(value, unit))),
      SimpleToken::Percentage(value) => {
        // The token already carries the authored percent: `50%` is `50`.
        Ok(CalcValue::Percentage(Percentage::new(value)))
      },
      SimpleToken::Ident(name) => {
        // Calc constant: pi, e, infinity, -infinity, NaN
        match CalcConstant::parse(&name) {
          Some(constant) => Ok(CalcValue::Constant(constant)),
          None => Err(perr(format!("Unknown calc constant: {}", name))),
        }
      },
      SimpleToken::Function(name) if name == "calc" => {
        let value = Self::parse_calc_expression(tokens)?;
        let close_token = tokens
          .consume_next_token_infallible()
          .ok_or(perr("Expected closing parenthesis"))?;

        if matches!(close_token, SimpleToken::RightParen) {
          Ok(value)
        } else {
          Err(perr("Expected closing parenthesis"))
        }
      },
      _ => Err(CssParseError::ParseError {
        message: format!(
          "Expected Number, Dimension, Percentage, or Constant token, got {:?}",
          token
        ),
      }),
    }
  }

  /// Parse calc expression with operator precedence
  fn parse_calc_expression(tokens: &mut TokenList) -> Result<CalcValue, CssParseError> {
    skip_whitespace(tokens);

    let first_value = match Self::try_parse_parenthesized_group(tokens) {
      Ok(grouped) => CalcValue::Group(grouped),
      Err(_) => Self::parse_calc_value(tokens)?,
    };

    let mut values_and_operators = vec![CalcValueOrOperator::Value(first_value)];

    loop {
      let had_ws_before = skip_whitespace(tokens);

      // RightParen ends the expression; the parent parser consumes it.
      if let Ok(Some(SimpleToken::RightParen)) = tokens.peek() {
        break;
      }

      let checkpoint = tokens.current_index;
      match Self::try_parse_operator(tokens) {
        Ok(operator) => {
          let requires_surrounding_ws = matches!(operator.as_str(), "+" | "-");
          values_and_operators.push(CalcValueOrOperator::Operator(operator));

          let had_ws_after = skip_whitespace(tokens);
          if requires_surrounding_ws && (!had_ws_before || !had_ws_after) {
            return Err(perr(
              "calc '+' and '-' operators require whitespace on both sides",
            ));
          }

          let next_value = match Self::try_parse_parenthesized_group(tokens) {
            Ok(grouped) => CalcValue::Group(grouped),
            Err(_) => Self::parse_calc_value(tokens)?,
          };
          values_and_operators.push(CalcValueOrOperator::Value(next_value));
        },
        Err(_) => {
          tokens.set_current_index(checkpoint);
          break;
        },
      }
    }

    if values_and_operators.len() == 1 {
      Self::extract_single_calc_value(&values_and_operators[0])
    } else {
      Self::split_by_multiplication_or_division(values_and_operators)
    }
  }

  /// The `CalcValue` of the first element, which the parser guarantees is a `Value`.
  fn extract_single_calc_value(item: &CalcValueOrOperator) -> Result<CalcValue, CssParseError> {
    if let CalcValueOrOperator::Value(value) = item {
      Ok(value.clone())
    } else {
      stylex_unreachable!("First element should always be a value")
    }
  }

  /// Apply operator precedence: `*` and `/` first, then `+` and `-`.
  fn split_by_multiplication_or_division(
    values_and_operators: Vec<CalcValueOrOperator>,
  ) -> Result<CalcValue, CssParseError> {
    if values_and_operators.len() == 1 {
      match &values_and_operators[0] {
        CalcValueOrOperator::Value(value) => return Ok(value.clone()),
        CalcValueOrOperator::Operator(_) => {
          return Err(perr("Invalid operator"));
        },
      }
    }

    let first_operator = values_and_operators
      .iter()
      .position(|item| matches!(item, CalcValueOrOperator::Operator(op) if op == "*" || op == "/"));

    match first_operator {
      None => {
        // No `*` or `/`: handle `+` and `-`
        Self::compose_add_and_subtraction(values_and_operators)
      },
      Some(op_index) => {
        let left_slice = values_and_operators[..op_index].to_vec();
        let right_slice = values_and_operators[op_index + 1..].to_vec();

        let left = Self::compose_add_and_subtraction(left_slice)?;
        let right = Self::split_by_multiplication_or_division(right_slice)?;

        Self::apply_operator(&values_and_operators[op_index], left, right)
      },
    }
  }

  /// Apply the operator `position()` found to two parsed values.
  fn apply_operator(
    op: &CalcValueOrOperator,
    left: CalcValue,
    right: CalcValue,
  ) -> Result<CalcValue, CssParseError> {
    match op {
      CalcValueOrOperator::Operator(operator) => match operator.as_str() {
        "*" => Ok(CalcValue::Multiplication(Operands::new(left, right))),
        "/" => Ok(CalcValue::Division(Operands::new(left, right))),
        "+" => Ok(CalcValue::Addition(Operands::new(left, right))),
        "-" => Ok(CalcValue::Subtraction(Operands::new(left, right))),
        _ => stylex_unreachable!(
          "position() only matches arithmetic operators; got '{}'",
          operator
        ),
      },
      CalcValueOrOperator::Value(_) => {
        stylex_unreachable!("position() guarantees a CalcValueOrOperator::Operator at op_index")
      },
    }
  }

  /// Handle addition and subtraction operations
  fn compose_add_and_subtraction(
    values_and_operators: Vec<CalcValueOrOperator>,
  ) -> Result<CalcValue, CssParseError> {
    if values_and_operators.len() == 1 {
      match &values_and_operators[0] {
        CalcValueOrOperator::Value(value) => return Ok(value.clone()),
        CalcValueOrOperator::Operator(op) => {
          return Err(perr(format!("Invalid operator: {}", op)));
        },
      }
    }

    let first_operator = values_and_operators
      .iter()
      .position(|item| matches!(item, CalcValueOrOperator::Operator(op) if op == "+" || op == "-"));

    match first_operator {
      None => Err(perr("No valid operator found")),
      Some(op_index) => {
        let left_slice = values_and_operators[..op_index].to_vec();
        let right_slice = values_and_operators[op_index + 1..].to_vec();

        let left = Self::compose_add_and_subtraction(left_slice)?;
        let right = Self::compose_add_and_subtraction(right_slice)?;

        Self::apply_operator(&values_and_operators[op_index], left, right)
      },
    }
  }

  /// Try to parse a parenthesized group
  fn try_parse_parenthesized_group(tokens: &mut TokenList) -> Result<Group, CssParseError> {
    let checkpoint = tokens.current_index;

    let open_paren_token = tokens
      .consume_next_token_infallible()
      .ok_or(perr("Expected opening parenthesis"))?;

    if !matches!(open_paren_token, SimpleToken::LeftParen) {
      tokens.set_current_index(checkpoint);
      return Err(perr("Expected '(' token"));
    }

    skip_whitespace(tokens);

    // Leaves the position at the closing parenthesis.
    let inner_expr = Self::parse_calc_expression(tokens)?;

    let close_paren_token = tokens
      .consume_next_token_infallible()
      .ok_or(perr("Expected closing parenthesis"))?;

    if !matches!(close_paren_token, SimpleToken::RightParen) {
      return Err(perr("Expected ')' token"));
    }

    Ok(Group::new(inner_expr))
  }

  /// Try to parse an operator token
  fn try_parse_operator(tokens: &mut TokenList) -> Result<String, CssParseError> {
    let token = tokens
      .consume_next_token_infallible()
      .ok_or(perr("Expected operator token"))?;

    match token {
      SimpleToken::Delim('+') => Ok("+".to_string()),
      SimpleToken::Delim('-') => Ok("-".to_string()),
      SimpleToken::Delim('*') => Ok("*".to_string()),
      SimpleToken::Delim('/') => Ok("/".to_string()),
      _ => Err(perr(format!(
        "Expected operator (+, -, *, /), got {:?}",
        token
      ))),
    }
  }
}

impl Display for CalcValue {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      CalcValue::Number(n) => write_js_number(f, *n),
      CalcValue::Dimension(d) => write!(f, "{}", d),
      CalcValue::Percentage(p) => write!(f, "{}", p),
      CalcValue::Constant(c) => write!(f, "{}", c),
      CalcValue::Addition(op) => write!(f, "{} + {}", op.left, op.right),
      CalcValue::Subtraction(op) => write!(f, "{} - {}", op.left, op.right),
      CalcValue::Multiplication(op) => write!(f, "{} * {}", op.left, op.right),
      CalcValue::Division(op) => write!(f, "{} / {}", op.left, op.right),
      CalcValue::Group(group) => write!(f, "({})", group.expr),
    }
  }
}

/// Calc expression container
#[derive(Debug, Clone, PartialEq)]
pub struct Calc {
  pub value: CalcValue,
}

impl Calc {
  /// Create a new calc expression
  pub fn new(value: CalcValue) -> Self {
    Calc { value }
  }

  /// Parser for calc() expressions
  pub fn parser() -> TokenParser<Calc> {
    TokenParser::new(Self::parse_calc, "calc_parser")
  }

  /// Parse a `calc(...)` token stream.
  fn parse_calc(tokens: &mut TokenList) -> Result<Calc, CssParseError> {
    let token = tokens
      .consume_next_token_infallible()
      .ok_or(perr("Expected calc function"))?;

    if let SimpleToken::Function(fn_name) = token {
      if fn_name != "calc" {
        return Err(perr(format!("Expected calc function, got {}", fn_name)));
      }
    } else {
      return Err(perr("Expected function token"));
    }

    let calc_value = CalcValue::parse_calc_expression(tokens)?;

    let close_token = tokens
      .consume_next_token_infallible()
      .ok_or(perr("Expected closing parenthesis"))?;

    if !matches!(close_token, SimpleToken::RightParen) {
      return Err(perr("Expected closing parenthesis"));
    }

    Ok(Calc::new(calc_value))
  }
}

impl Display for Calc {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "calc({})", self.value)
  }
}

#[cfg(test)]
#[path = "../tests/css_types/calc_test.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/css_types/calc_coverage_test.rs"]
mod calc_coverage_test;
