use std::rc::Rc;

use stylex_ast::ast::convertors::{
  create_bool_expr, create_js_number_expr, create_null_expr, create_string_expr,
};
use stylex_macros::{stylex_unimplemented, stylex_unreachable};
use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression as Expr, ObjectPropertyKind as PropOrSpread},
};
use stylex_utils::collections::FxIndexMap as IndexMap;

use crate::shared::utils::core::stylex_nested_utils::UnflattenedCompiledStylesValue;
use stylex_ast::ast::factories::{create_key_value_prop, create_object_expression};
use stylex_state::{
  flat_compiled_styles_value::FlatCompiledStylesValue,
  types::{FlatCompiledStyles, StylesObjectMap},
};

/// One named property of a compiler-written object (no spreads, methods or computed keys).
pub(crate) struct NamedProp<'a, V> {
  pub(crate) key: &'a str,
  pub(crate) value: V,
}

/// The properties of one compiled object, in the order they were written.
pub(crate) type CompiledValues<'k, 'a> = Vec<NamedProp<'k, Expr<'a>>>;

/// The namespaces of a compiled style object, each holding its own properties.
pub(crate) type CompiledNamespaces<'k, 'a> = Vec<NamedProp<'k, CompiledValues<'k, 'a>>>;

pub(crate) fn remove_objects_with_spreads(obj: &StylesObjectMap) -> StylesObjectMap {
  let mut new_obj = IndexMap::with_capacity_and_hasher(obj.len(), Default::default());

  for (key, value) in obj.iter() {
    new_obj.insert(key.clone(), value.clone());
  }

  new_obj
}

/// The properties one flat map of compiled values spells, each value keeping its kind.
fn compiled_value_props<'k, 'a>(
  b: &AstBuilder<'a>,
  values: &'k FlatCompiledStyles,
) -> impl Iterator<Item = NamedProp<'k, Expr<'a>>> {
  values.iter().map(move |(key, value)| NamedProp {
    key: key.as_str(),
    value: compiled_value_to_ast(b, value),
  })
}

/// The property one named value is written as.
fn named_prop_to_key_value<'a>(
  b: &AstBuilder<'a>,
  prop: NamedProp<'_, Expr<'a>>,
) -> PropOrSpread<'a> {
  create_key_value_prop(b, prop.key, prop.value)
}

/// The object literal a list of named properties spells.
pub(crate) fn named_props_to_object<'a>(
  b: &AstBuilder<'a>,
  props: CompiledValues<'_, 'a>,
) -> Expr<'a> {
  create_object_expression(
    b,
    props
      .into_iter()
      .map(|prop| named_prop_to_key_value(b, prop))
      .collect(),
  )
}

/// The object literal one flat map of compiled values spells.
pub(crate) fn convert_values_to_ast<'a>(
  b: &AstBuilder<'a>,
  values: &FlatCompiledStyles,
) -> Expr<'a> {
  create_object_expression(
    b,
    compiled_value_props(b, values)
      .map(|prop| named_prop_to_key_value(b, prop))
      .collect(),
  )
}

/// The object literal an inline style spells; names keep their authored (camelCase) spelling.
fn convert_inline_style_to_ast<'a>(b: &AstBuilder<'a>, style: &FlatCompiledStyles) -> Expr<'a> {
  let props = style
    .iter()
    .map(|(key, value)| create_key_value_prop(b, key, compiled_value_to_ast(b, value)))
    .collect::<Vec<PropOrSpread>>();

  create_object_expression(b, props)
}

/// The expression one compiled value is written back as, keeping the kind it was read with.
pub(crate) fn compiled_value_to_ast<'a>(
  b: &AstBuilder<'a>,
  value: &FlatCompiledStylesValue,
) -> Expr<'a> {
  match value {
    FlatCompiledStylesValue::String(text) => create_string_expr(b, text.as_str()),
    FlatCompiledStylesValue::Number(number) => create_js_number_expr(b, *number),
    FlatCompiledStylesValue::Bool(value) => create_bool_expr(b, *value),
    FlatCompiledStylesValue::Null => create_null_expr(b),
    FlatCompiledStylesValue::Object(style) => convert_inline_style_to_ast(b, style),
    FlatCompiledStylesValue::List(elements) => convert_list_to_ast(b, elements),
    // An `undefined` nested in an object or list has no output form, so refuse it.
    FlatCompiledStylesValue::Undefined => {
      stylex_unimplemented!("A style value that is undefined cannot be written.")
    },
    _ => stylex_unreachable!("Encountered an unsupported value type during AST conversion."),
  }
}

/// A list written as `{ "0": ..., "1": ... }`, as the reference does.
fn convert_list_to_ast<'a>(
  b: &AstBuilder<'a>,
  elements: &[Rc<FlatCompiledStylesValue>],
) -> Expr<'a> {
  let props = elements
    .iter()
    .enumerate()
    .map(|(index, element)| {
      create_key_value_prop(b, &index.to_string(), compiled_value_to_ast(b, element))
    })
    .collect::<Vec<PropOrSpread>>();

  create_object_expression(b, props)
}

/// A whole compiled style object as named namespaces of named properties.
pub(crate) fn compiled_namespaces<'k, 'a>(
  b: &AstBuilder<'a>,
  namespaces: &'k StylesObjectMap,
) -> CompiledNamespaces<'k, 'a> {
  namespaces
    .iter()
    .map(|(key, values)| NamedProp {
      key: key.as_str(),
      value: compiled_value_props(b, values).collect(),
    })
    .collect()
}

/// The object literal a whole compiled style object spells.
pub(crate) fn namespaces_to_object<'a>(
  b: &AstBuilder<'a>,
  namespaces: CompiledNamespaces<'_, 'a>,
) -> Expr<'a> {
  create_object_expression(
    b,
    namespaces
      .into_iter()
      .map(|NamedProp { key, value }| {
        create_key_value_prop(b, key, named_props_to_object(b, value))
      })
      .collect::<Vec<PropOrSpread>>(),
  )
}

#[cfg(test)]
#[path = "tests/js_to_ast_tests.rs"]
mod tests;

pub(crate) fn convert_unflattened_object_to_ast<'a>(
  b: &AstBuilder<'a>,
  obj: &IndexMap<String, UnflattenedCompiledStylesValue>,
) -> Expr<'a> {
  create_object_expression(
    b,
    obj
      .iter()
      .map(|(key, value)| create_key_value_prop(b, key, unflattened_value_to_ast(b, value)))
      .collect(),
  )
}

/// The expression one unflattened value is written back as.
fn unflattened_value_to_ast<'a>(
  b: &AstBuilder<'a>,
  value: &UnflattenedCompiledStylesValue,
) -> Expr<'a> {
  match value {
    UnflattenedCompiledStylesValue::Object(map) => convert_unflattened_object_to_ast(b, map),
    UnflattenedCompiledStylesValue::Leaf(value) => compiled_value_to_ast(b, value),
  }
}
