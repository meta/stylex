//! Readers of folded values ([`stylex_values`]) that spell keys, literals and
//! templates the way the compiler's readers of the evaluated AST did, refusals
//! included, so the style transformers behave the same on the plain model.

use std::borrow::Cow;

use stylex_constants::constants::messages::{
  ILLEGAL_PROP_VALUE, INVALID_UTF8, SPREAD_NOT_SUPPORTED,
};
use stylex_macros::{stylex_panic, stylex_unimplemented};
use stylex_utils::number::to_js_string;

use crate::raw_value::TRawValue;
use stylex_values::{ComputedKey, Key, KeyValue, Object, Prop, Template, TemplateText, Value};

/// A key's authored name. Numbers and big integers are spelled out; a computed
/// key must be a string or number literal or a template without substitutions.
pub fn key_name(key: &Key) -> Cow<'_, str> {
  match key {
    Key::Ident(name) | Key::Str(name) => Cow::Borrowed(name),
    Key::IllFormedStr(_) => stylex_panic!("{}", INVALID_UTF8),
    Key::Num(value) => Cow::Owned(to_js_string(*value)),
    Key::BigInt(value) => Cow::Borrowed(value),
    Key::Computed(computed) => Cow::Owned(match computed {
      ComputedKey::Literal(value) => match literal_text(value) {
        Some(text) => text,
        None => stylex_panic!("Computed property key must be a string or number literal."),
      },
      ComputedKey::Template(template) => match template_text(template) {
        Some(text) => text,
        None => stylex_unimplemented!("Computed key is not a literal"),
      },
      ComputedKey::Paren(_) | ComputedKey::Other(_) => {
        stylex_unimplemented!("Computed key is not a literal")
      },
    }),
  }
}

/// A key's authored name, or `None` (including for a string with a lone
/// surrogate). Never refuses; reads a computed key through parentheses.
pub fn key_name_lenient(key: &Key) -> Option<Cow<'_, str>> {
  match key {
    Key::Ident(name) | Key::Str(name) => Some(Cow::Borrowed(name)),
    Key::IllFormedStr(_) => None,
    Key::Num(value) => Some(Cow::Owned(to_js_string(*value))),
    Key::BigInt(value) => Some(Cow::Borrowed(value)),
    Key::Computed(computed) => computed_name_lenient(computed),
  }
}

fn computed_name_lenient(computed: &ComputedKey) -> Option<Cow<'_, str>> {
  match computed {
    ComputedKey::Paren(inner) => computed_name_lenient(inner),
    ComputedKey::Literal(Value::String(text)) => Some(Cow::Borrowed(text)),
    ComputedKey::Literal(Value::Number(value)) => Some(Cow::Owned(to_js_string(*value))),
    ComputedKey::Literal(Value::BigInt(value)) => Some(Cow::Borrowed(value)),
    ComputedKey::Template(Template {
      simple: Some(TemplateText::Text(text)),
    }) => Some(Cow::Borrowed(text)),
    _ => None,
  }
}

/// The text of a string, number or big integer literal; `None` for any other
/// value. A string with a lone surrogate is refused.
pub fn literal_text(value: &Value) -> Option<String> {
  match value {
    Value::String(text) => Some(text.clone()),
    Value::IllFormedString(_) => stylex_panic!("{}", INVALID_UTF8),
    Value::Number(value) => Some(to_js_string(*value)),
    Value::BigInt(value) => Some(value.clone()),
    _ => None,
  }
}

/// A literal as an authored style value, keeping the number kind that decides
/// whether a unit suffix is appended; `None` for a literal with no text.
pub fn raw_value(value: &Value) -> Option<TRawValue> {
  match value {
    Value::Number(value) => Some(TRawValue::Number(*value)),
    value => literal_text(value).map(TRawValue::String),
  }
}

/// A string's text, refusing a lone surrogate; `None` for a non-string.
pub fn string_text(value: &Value) -> Option<&str> {
  match value {
    Value::String(text) => Some(text),
    Value::IllFormedString(_) => stylex_panic!("{}", INVALID_UTF8),
    _ => None,
  }
}

/// The text of a template with no substitutions and one quasi; `None` for any
/// other template. Text that is not valid Unicode, or missing, is refused.
pub fn template_text(template: &Template) -> Option<String> {
  match template.simple.as_ref()? {
    TemplateText::Text(text) => Some(text.clone()),
    TemplateText::IllFormed => {
      stylex_panic!("Failed to extract a string value from the expression.")
    },
    TemplateText::Missing => {
      stylex_panic!("Failed to extract cooked value from template literal element.")
    },
  }
}

/// Every `key: value` property of an object, in order. A spread or a method
/// anywhere in the object is refused before any property is read.
pub fn key_values(object: &Object) -> Vec<&KeyValue> {
  object
    .props
    .iter()
    .map(|prop| match prop {
      Prop::Spread => stylex_unimplemented!("{}", SPREAD_NOT_SUPPORTED),
      Prop::KeyValue(key_value) => key_value,
      Prop::Other => stylex_panic!("{}", ILLEGAL_PROP_VALUE),
    })
    .collect()
}

#[cfg(test)]
#[path = "tests/value_read_test.rs"]
mod tests;
