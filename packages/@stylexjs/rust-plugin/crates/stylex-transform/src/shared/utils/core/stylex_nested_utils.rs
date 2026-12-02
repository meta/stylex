use std::rc::Rc;

use indexmap::IndexMap;
use stylex_ast::ast::factories::{
  create_key_value_prop, create_object_expression, create_string_key_value_prop,
};
use stylex_constants::constants::common::{COMPILED_KEY, VAR_GROUP_HASH_KEY};
use stylex_macros::stylex_unreachable;
use stylex_oxc_ast::{AstBuilder, ast::Expression as Expr};
use stylex_structures::nested::SEPARATOR;

use crate::{ast_ext::BuilderExt, shared::utils::core::js_to_ast::compiled_value_to_ast};

use stylex_state::{
  evaluate_result_value::EvaluateResultValue, flat_compiled_styles_value::FlatCompiledStylesValue,
  types::FlatCompiledStyles,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum UnflattenedCompiledStylesValue<'a> {
  Leaf(Rc<FlatCompiledStylesValue<'a>>),
  Object(IndexMap<String, UnflattenedCompiledStylesValue<'a>>),
}

pub(crate) fn unflatten_object<'a>(
  flat_obj: &FlatCompiledStyles<'a>,
) -> IndexMap<String, UnflattenedCompiledStylesValue<'a>> {
  let mut result = IndexMap::new();

  for (key, value) in flat_obj {
    if is_special_key(key) || !key.contains(SEPARATOR) {
      result.insert(
        key.clone(),
        UnflattenedCompiledStylesValue::Leaf(value.clone()),
      );
      continue;
    }

    let parts = key.split(SEPARATOR).collect::<Vec<_>>();
    let leaf_key = parts[parts.len() - 1];
    let mut current = &mut result;

    for part in &parts[..parts.len() - 1] {
      let entry = current
        .entry((*part).to_string())
        .or_insert_with(|| UnflattenedCompiledStylesValue::Object(IndexMap::new()));

      // An existing leaf gives way to an object for the deeper parts.
      if !matches!(entry, UnflattenedCompiledStylesValue::Object(_)) {
        *entry = UnflattenedCompiledStylesValue::Object(IndexMap::new());
      }

      current = object_under(entry);
    }

    current.insert(
      leaf_key.to_string(),
      UnflattenedCompiledStylesValue::Leaf(value.clone()),
    );
  }

  result
}

pub(crate) fn expr_map_to_evaluate_result<'a>(
  b: &AstBuilder<'a>,
  map: IndexMap<String, Expr<'a>>,
) -> EvaluateResultValue<'a> {
  EvaluateResultValue::Expr(
    b.arena().alloc(create_object_expression(
      b,
      map
        .into_iter()
        .map(|(key, value)| create_key_value_prop(b, &key, value))
        .collect(),
    )),
  )
}

pub(crate) fn string_map_to_evaluate_result<'a>(
  b: &AstBuilder<'a>,
  map: IndexMap<String, String>,
) -> EvaluateResultValue<'a> {
  EvaluateResultValue::Expr(
    b.arena().alloc(create_object_expression(
      b,
      map
        .into_iter()
        .map(|(key, value)| create_string_key_value_prop(b, &key, &value))
        .collect(),
    )),
  )
}

pub(crate) fn convert_unflattened_object_to_ast<'a>(
  b: &AstBuilder<'a>,
  obj: &IndexMap<String, UnflattenedCompiledStylesValue<'a>>,
) -> Expr<'a> {
  create_object_expression(
    b,
    obj
      .iter()
      .map(|(key, value)| create_key_value_prop(b, key, unflattened_value_to_ast(b, value)))
      .collect(),
  )
}

/// The object `value` holds; the caller guarantees it is an object.
#[cfg_attr(coverage_nightly, coverage(off))]
fn object_under<'b, 'a>(
  value: &'b mut UnflattenedCompiledStylesValue<'a>,
) -> &'b mut IndexMap<String, UnflattenedCompiledStylesValue<'a>> {
  match value {
    UnflattenedCompiledStylesValue::Object(map) => map,
    UnflattenedCompiledStylesValue::Leaf(_) => {
      stylex_unreachable!("Expected unflattened intermediate object.")
    },
  }
}

/// The expression one unflattened value is written back as.
fn unflattened_value_to_ast<'a>(
  b: &AstBuilder<'a>,
  value: &UnflattenedCompiledStylesValue<'a>,
) -> Expr<'a> {
  match value {
    UnflattenedCompiledStylesValue::Object(map) => convert_unflattened_object_to_ast(b, map),
    UnflattenedCompiledStylesValue::Leaf(value) => compiled_value_to_ast(b, value),
  }
}

fn is_special_key(key: &str) -> bool {
  key == VAR_GROUP_HASH_KEY || key == COMPILED_KEY
}
