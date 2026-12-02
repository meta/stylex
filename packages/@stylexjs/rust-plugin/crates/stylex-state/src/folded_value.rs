use std::rc::Rc;

use crate::flat_compiled_styles_value::FlatCompiledStylesValue;
use indexmap::IndexMap;
use stylex_ast::ast::{
  convertors::{
    convert_key_value_to_str, convert_str_lit_to_string, is_js_undefined, tpl_cooked_str,
  },
  views::as_key_value,
};
use stylex_macros::{stylex_panic, stylex_unimplemented};
use stylex_oxc_ast::ast::{
  ArrayExpressionElement, Expression as Expr, ObjectExpression as ObjectLit,
};

const PROTOTYPE_KEY: &str = "__proto__";

pub fn read_declarations<'b, 'a>(
  compiled_styles: &mut IndexMap<String, Rc<FlatCompiledStylesValue<'a>>>,
  object: &'b ObjectLit<'a>,
) -> Option<&'b ObjectLit<'a>> {
  let mut prototype = None;

  for prop in object.properties.iter() {
    let Some(key_value) = as_key_value(prop) else {
      stylex_unimplemented!("Encountered a declaration the compiler cannot read.");
    };

    let key = convert_key_value_to_str(key_value);

    if key == PROTOTYPE_KEY {
      prototype = match &key_value.value {
        Expr::ObjectExpression(object) => Some(&**object),
        _ => None,
      };
      continue;
    }

    compiled_styles.insert(key, Rc::new(folded_value(&key_value.value)));
  }

  prototype
}

/// What one folded expression holds.
/// Every one of them is written back where the call was, so a kind dropped here is a declaration the runtime never applies or a constant a reader never sees.
pub fn folded_value<'a>(expr: &Expr<'a>) -> FlatCompiledStylesValue<'a> {
  match expr {
    lit if lit.is_literal() => literal_value(lit),

    Expr::Identifier(ident) if is_js_undefined(ident) => FlatCompiledStylesValue::Undefined,

    Expr::TemplateLiteral(tpl) => match tpl_cooked_str(tpl) {
      Some(text) => FlatCompiledStylesValue::String(text.to_string()),
      None => stylex_unimplemented!("Encountered a style value the compiler cannot read."),
    },

    Expr::ObjectExpression(object) => {
      let mut nested: IndexMap<String, Rc<FlatCompiledStylesValue<'a>>> =
        IndexMap::with_capacity(object.properties.len());

      read_declarations(&mut nested, object);

      FlatCompiledStylesValue::Object(nested)
    },
    Expr::ArrayExpression(array) => FlatCompiledStylesValue::List(
      array
        .elements
        .iter()
        .map(|element| match element {
          ArrayExpressionElement::SpreadElement(_) | ArrayExpressionElement::Elision(_) => {
            stylex_unimplemented!("Encountered a list element with no value of its own.")
          },
          element => Rc::new(folded_value(element.to_expression())),
        })
        .collect(),
    ),
    _ => {
      stylex_unimplemented!("Encountered a style value the compiler cannot read.");
    },
  }
}

fn literal_value<'a>(lit: &Expr<'a>) -> FlatCompiledStylesValue<'a> {
  match lit {
    Expr::StringLiteral(text) => FlatCompiledStylesValue::String(convert_str_lit_to_string(text)),
    Expr::NumericLiteral(number) => FlatCompiledStylesValue::Number(number.value),
    Expr::BooleanLiteral(bool_lit) => FlatCompiledStylesValue::Bool(bool_lit.value),
    Expr::NullLiteral(_) => FlatCompiledStylesValue::Null,
    _ => {
      stylex_panic!("Encountered a literal a style value cannot hold.");
    },
  }
}
