//! Writing an evaluated value back down as an expression.

use std::rc::Rc;

use indexmap::IndexMap;
use stylex_oxc_ast::{
  AstBuilder, Atom,
  allocator::GetAllocator,
  ast::{Expression as Expr, ObjectExpression as ObjectLit},
  clone_keep,
};

use stylex_ast::ast::convertors::create_null_expr;
use stylex_ast::ast::factories::{
  create_array_element, create_array_expression, create_arrow_expression, create_key_value_prop,
  create_object_expression, create_object_lit,
};
use stylex_constants::constants::api_names::FUNCTION_CONFIG_FN_KEY;
use stylex_state::{
  evaluate_result_value::EvaluateResultValue,
  functions::{FunctionConfigType, FunctionType},
};
use stylex_structures::stylex_env::EnvEntry;

/// Resolves an `EnvEntry` to an `EvaluateResultValue`. - `Expr` → `EvaluateResultValue::Expr` - `Function` → returns the parent map so callers resolve the function at the call-expression site
#[inline]
pub(super) fn resolve_env_entry_to_result<'a>(
  b: &AstBuilder<'a>,
  entry: &EnvEntry,
  parent_map: &Rc<IndexMap<String, EnvEntry>>,
) -> EvaluateResultValue<'a> {
  match entry {
    EnvEntry::Host(value) => super::host_dispatch::host_result(b.allocator(), value.clone(), None),
    EnvEntry::Expr(expr) => EvaluateResultValue::Expr(b.allocator().alloc(expr.build(b))),

    EnvEntry::Function(_) => EvaluateResultValue::EnvObject(Rc::clone(parent_map)),
  }
}

/// Converts `EvaluateResultValue::Vec` items into an array expression.
pub fn evaluate_result_vec_to_array_expr<'a>(
  b: &AstBuilder<'a>,
  items: &[EvaluateResultValue<'a>],
) -> Option<Expr<'a>> {
  let mut elems = Vec::with_capacity(items.len());

  for entry in items {
    elems.push(create_array_element(array_element_expr(b, entry)?));
  }

  Some(create_array_expression(b, elems))
}

/// One element of an array, as the expression an array slot may hold.
pub(crate) fn array_element_expr<'a>(
  b: &AstBuilder<'a>,
  entry: &EvaluateResultValue<'a>,
) -> Option<Expr<'a>> {
  let expr = evaluate_result_as_expr(b, entry)?;

  (matches!(
    expr,
    Expr::ArrayExpression(_) | Expr::ObjectExpression(_) | Expr::Identifier(_)
  ) || expr.is_literal())
  .then_some(expr)
}

/// The expression form of an evaluated value, if it has one.
pub(crate) fn evaluate_result_as_expr<'a>(
  b: &AstBuilder<'a>,
  value: &EvaluateResultValue<'a>,
) -> Option<Expr<'a>> {
  match value {
    EvaluateResultValue::SharedArray(values) => evaluate_result_vec_to_array_expr(b, values),
    EvaluateResultValue::Object(values) => {
      let mut props = Vec::new();
      for (key, value) in &values.entries {
        if matches!(value, EvaluateResultValue::Callback(_)) {
          return None;
        }
        props.push(stylex_ast::ast::factories::create_ident_key_value_prop(
          b,
          key,
          evaluate_result_as_expr(b, value)?,
        ));
      }
      Some(create_object_expression(b, props))
    },
    EvaluateResultValue::NativeArray(values) => super::native_call::native_array_expr(b, values),
    EvaluateResultValue::Vec(items) => evaluate_result_vec_to_array_expr(b, items),
    value => value.as_expr().map(|expr| clone_keep(expr, b.allocator())),
  }
}

/// An object of the given keys, each carrying a function.
fn object_of_functions<'k, 'a>(
  b: &AstBuilder<'a>,
  keys: impl Iterator<Item = &'k str>,
) -> ObjectLit<'a> {
  create_object_lit(
    b,
    keys
      .map(|key| create_key_value_prop(b, key, fold_placeholder_function(b)))
      .collect(),
  )
}

/// The function a folded entry stands for.
pub(crate) fn fold_placeholder_function<'a>(b: &AstBuilder<'a>) -> Expr<'a> {
  create_arrow_expression(b, create_null_expr(b))
}

/// The object one entry of a folded function map stands for.
fn fold_entry_to_object<'a>(b: &AstBuilder<'a>, entry: &FunctionConfigType<'_>) -> ObjectLit<'a> {
  match entry {
    FunctionConfigType::Regular(config) => match &config.fn_ptr {
      FunctionType::DefaultMarker(marker_map) => {
        object_of_functions(b, marker_map.keys().map(String::as_str))
      },
      _ => object_of_functions(b, std::iter::once(FUNCTION_CONFIG_FN_KEY)),
    },

    FunctionConfigType::EnvObject(env_map) => {
      object_of_functions(b, env_map.keys().map(String::as_str))
    },

    FunctionConfigType::Map(nested) => object_of_functions(b, nested.keys().map(Atom::as_str)),
    FunctionConfigType::IndexMap(styles) => {
      object_of_functions(b, styles.keys().map(String::as_str))
    },
  }
}

/// The object form of a folded function map, for the positions that need one.
pub fn function_fold_to_object<'a>(
  b: &AstBuilder<'a>,
  value: &EvaluateResultValue<'a>,
) -> Option<ObjectLit<'a>> {
  match value {
    EvaluateResultValue::FunctionConfigMap(func_map) => Some(create_object_lit(
      b,
      func_map
        .iter()
        .map(|(key, config)| {
          create_key_value_prop(
            b,
            key,
            Expr::ObjectExpression(stylex_ast::ast::factories::arena_box(
              b,
              fold_entry_to_object(b, config),
            )),
          )
        })
        .collect(),
    )),
    EvaluateResultValue::FunctionConfig(config) => Some(fold_entry_to_object(
      b,
      &FunctionConfigType::Regular(config.clone()),
    )),
    _ => None,
  }
}
