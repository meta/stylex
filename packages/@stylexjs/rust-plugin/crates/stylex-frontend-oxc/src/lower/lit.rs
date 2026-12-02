//! Lowering: literals.

use oxc_ast::ast;
use swc_core::ecma::ast as ir;
use swc_core::ecma::atoms::{Atom, Wtf8Atom, wtf8::Wtf8};

use super::{LResult, Lowerer};

/// A `Wtf8Atom` from oxc's canonical WTF-8 bytes. Lone surrogates survive.
pub(crate) fn wtf8_atom(value: &oxc_str::JSStr<'_>) -> Wtf8Atom {
  match Wtf8::from_bytes(value.as_bytes()) {
    Ok(wtf8) => Wtf8Atom::from(wtf8),
    Err(bytes) => Wtf8Atom::from(String::from_utf8_lossy(bytes).as_ref()),
  }
}

impl Lowerer<'_> {
  pub(crate) fn lower_str(&self, lit: &ast::StringLiteral<'_>) -> ir::Str {
    ir::Str {
      span: self.span(lit.span),
      value: wtf8_atom(&lit.value),
      raw: Some(Atom::from(self.text(lit.span))),
    }
  }

  pub(crate) fn lower_number(&self, lit: &ast::NumericLiteral<'_>) -> ir::Number {
    ir::Number {
      span: self.span(lit.span),
      value: lit.value,
      raw: Some(Atom::from(self.text(lit.span))),
    }
  }

  pub(crate) fn lower_bigint(&self, lit: &ast::BigIntLiteral<'_>) -> LResult<ir::BigInt> {
    let raw = self.text(lit.span);
    Ok(ir::BigInt {
      span: self.span(lit.span),
      value: Box::new(
        parse_bigint(raw).ok_or_else(|| self.unsupported("bigint literal", lit.span))?,
      ),
      raw: Some(Atom::from(raw)),
    })
  }

  pub(crate) fn lower_regex(&self, lit: &ast::RegExpLiteral<'_>) -> ir::Regex {
    let text = self.text(lit.span);
    let slash = text.rfind('/').unwrap_or(text.len());
    ir::Regex {
      span: self.span(lit.span),
      exp: Atom::from(lit.regex.pattern.text.as_str()),
      flags: Atom::from(&text[(slash + 1).min(text.len())..]),
    }
  }

  pub(crate) fn lower_bool(&self, lit: &ast::BooleanLiteral) -> ir::Bool {
    ir::Bool {
      span: self.span(lit.span),
      value: lit.value,
    }
  }

  pub(crate) fn lower_tpl_element(&self, element: &ast::TemplateElement<'_>) -> ir::TplElement {
    ir::TplElement {
      span: self.span(element.span),
      tail: element.tail,
      cooked: element.value.cooked.as_ref().map(wtf8_atom),
      raw: Atom::from(element.value.raw.as_str()),
    }
  }

  pub(crate) fn lower_tpl(&mut self, tpl: &ast::TemplateLiteral<'_>) -> LResult<ir::Tpl> {
    let mut exprs = Vec::with_capacity(tpl.expressions.len());
    for expr in &tpl.expressions {
      exprs.push(Box::new(self.lower_expr(expr)?));
    }
    Ok(ir::Tpl {
      span: self.span(tpl.span),
      exprs,
      quasis: tpl
        .quasis
        .iter()
        .map(|q| self.lower_tpl_element(q))
        .collect(),
    })
  }
}

/// The value of a bigint literal from its source text (`0x1Fn`, `1_000n`).
fn parse_bigint(raw: &str) -> Option<ir::BigIntValue> {
  let digits = raw.strip_suffix('n')?;
  let digits: String = digits.chars().filter(|c| *c != '_').collect();
  let lower = digits.to_ascii_lowercase();
  let (radix, body) = if let Some(rest) = lower.strip_prefix("0x") {
    (16, rest.to_owned())
  } else if let Some(rest) = lower.strip_prefix("0o") {
    (8, rest.to_owned())
  } else if let Some(rest) = lower.strip_prefix("0b") {
    (2, rest.to_owned())
  } else {
    (10, lower)
  };
  ir::BigIntValue::parse_bytes(body.as_bytes(), radix)
}
