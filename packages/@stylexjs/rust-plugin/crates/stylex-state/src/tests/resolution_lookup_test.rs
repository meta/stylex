use stylex_oxc_ast::ast::Expression;

use crate::resolution::lookup::get_var_decl_by_ident;
use crate::state_manager::StateManager;
use crate::tests::prelude::{ident, test_state};
use stylex_ast::ast::convertors::create_number_expr;

mod get_var_decl_by_ident_tests {}

mod get_var_decl_by_ident_function_map_tests {}

mod get_var_decl_by_ident_fn_map_panic_tests {
  use super::*;
  use crate::functions::{FunctionConfig, FunctionConfigType, FunctionMap, FunctionType};
  use std::rc::Rc;

  #[test]
  #[should_panic(expected = "Function type not supported:")]
  fn panics_for_non_mapper_regular_function() {
    let mut state = test_state();
    let mut fns = FunctionMap::default();
    fn dummy_fn(
      _args: Vec<Expression<'static>>,
      state: &mut StateManager<'static>,
      _fns: &crate::functions::FunctionMap<'static>,
    ) -> Expression<'static> {
      create_number_expr(state.builder(), 0.0)
    }
    fns.identifiers.insert(
      "arrFn".into(),
      Box::new(FunctionConfigType::Regular(FunctionConfig {
        fn_ptr: FunctionType::ArrayArgs(dummy_fn),
        takes_path: false,
      })),
    );
    let ident = ident("arrFn");
    get_var_decl_by_ident(&ident, &mut state, &fns);
  }

  #[test]
  #[should_panic(expected = "Map values are not supported in this context.")]
  fn panics_for_map_function_config() {
    let mut state = test_state();
    let mut fns = FunctionMap::default();
    fns.identifiers.insert(
      "mapFn".into(),
      Box::new(FunctionConfigType::Map(Default::default())),
    );
    let ident = ident("mapFn");
    get_var_decl_by_ident(&ident, &mut state, &fns);
  }

  #[test]
  #[should_panic(expected = "IndexMap values are not supported in this context.")]
  fn panics_for_indexmap_function_config() {
    let mut state = test_state();
    let mut fns = FunctionMap::default();
    fns.identifiers.insert(
      "imapFn".into(),
      Box::new(FunctionConfigType::IndexMap(Rc::new(Default::default()))),
    );
    let ident = ident("imapFn");
    get_var_decl_by_ident(&ident, &mut state, &fns);
  }
}

mod get_var_decl_parts_by_ident_tests {}
