use stylex_oxc_ast::ast::Expression;
use stylex_utils::hash::expr_eq;

use crate::raw_value::TRawValue;

/// A style value becoming a CSS declaration: `string | number | Array<string | number>`.
/// `Raw` keeps the JS type, which decides units: `width: 1` is `1px`, `width: '1'` is `1`.
/// `Expr` holds an arena clone owned by no tree.
#[derive(Debug, Clone)]
pub enum PreRuleValue<'a> {
  Expr(&'a Expression<'a>),
  Raw(TRawValue),
  Vec(Vec<TRawValue>),
  Null,
}

/// SWC's derived `PartialEq`: an expression compares as a node, spans and contexts included.
impl PartialEq for PreRuleValue<'_> {
  fn eq(&self, other: &Self) -> bool {
    match (self, other) {
      (PreRuleValue::Expr(left), PreRuleValue::Expr(right)) => expr_eq(left, right),
      (PreRuleValue::Raw(left), PreRuleValue::Raw(right)) => left == right,
      (PreRuleValue::Vec(left), PreRuleValue::Vec(right)) => left == right,
      (PreRuleValue::Null, PreRuleValue::Null) => true,
      _ => false,
    }
  }
}

impl PreRuleValue<'_> {
  pub fn string(value: impl Into<String>) -> Self {
    PreRuleValue::Raw(TRawValue::String(value.into()))
  }

  pub fn number(value: f64) -> Self {
    PreRuleValue::Raw(TRawValue::Number(value))
  }
}
