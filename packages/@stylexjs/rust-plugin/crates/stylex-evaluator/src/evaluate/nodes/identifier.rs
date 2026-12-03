use super::super::*;

pub(in super::super) fn evaluate<'a>(
  ident: &Ident<'a>,
  state: &mut EvaluationState<'a>,
) -> Option<EvaluateResultValue<'a>> {
  if let Some(func) = state
    .functions
    .bindings
    .get(&ident.to_id())
    .or_else(|| state.functions.identifiers.get(ident.name.as_str()))
  {
    match func.as_ref() {
      FunctionConfigType::Regular(func) => match &func.fn_ptr {
        FunctionType::ValueMapper(func) => return Some(func()),
        FunctionType::Mapper(func) => {
          return Some(expr_value(state.allocator, func()));
        },
        FunctionType::ThemeRefMapper(f) => {
          return Some(EvaluateResultValue::ThemeRef(f()));
        },

        FunctionType::ArrayArgs(_)
        | FunctionType::StylexExprFn(_)
        | FunctionType::StylexWhenFn(_)
        | FunctionType::StylexTypeFn(_)
        | FunctionType::StylexFnsFactory(_)
        | FunctionType::Callback(_)
        | FunctionType::DefaultMarker(_)
        | FunctionType::EnvFunction(_) => {
          return Some(EvaluateResultValue::FunctionConfig(func.clone()));
        },
      },
      FunctionConfigType::Map(func_map) => {
        return Some(EvaluateResultValue::FunctionConfigMap(func_map.clone()));
      },

      FunctionConfigType::IndexMap(_func_map) => {
        return Some(expr_value(
          state.allocator,
          fold_placeholder_function(&state.builder()),
        ));
      },
      FunctionConfigType::EnvObject(env_map) => {
        return Some(EvaluateResultValue::EnvObject(env_map.clone()));
      },
    }
  }

  None
}
