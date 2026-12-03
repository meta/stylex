#[cfg(test)]
mod stylex_first_that_works {
  use std::{cell::Cell, rc::Rc};

  use stylex_ast::ast::convertors::{create_ident_expr, create_string_expr};
  use stylex_oxc_ast::{AstBuilder, testing::test_allocator};
  use stylex_utils::hash::expr_eq;

  use crate::stylex_first_that_works::stylex_first_that_works;
  use stylex_ast::ast::factories::create_object_expression;
  use stylex_state::{
    functions::{FunctionConfig, FunctionConfigType, FunctionMap, FunctionType},
    state_manager::StateManager,
  };
  use stylex_structures::stylex_options::StyleXOptions;

  #[test]
  fn an_argument_is_read_to_text_once() {
    let allocator = test_allocator();
    let b = AstBuilder::new(allocator);
    let reads = Rc::new(Cell::new(0_usize));
    let counted = Rc::clone(&reads);

    let mut functions = FunctionMap::default();

    functions.identifiers.insert(
      "accent".into(),
      Box::new(FunctionConfigType::Regular(FunctionConfig {
        fn_ptr: FunctionType::Mapper(Rc::new(move || {
          counted.set(counted.get() + 1);
          create_string_expr(&AstBuilder::new(allocator), "var(--accent)")
        })),
        takes_path: false,
      })),
    );

    let result = stylex_first_that_works(
      vec![
        create_ident_expr(&b, "accent"),
        create_string_expr(&b, "blue"),
      ],
      &mut StateManager::new(allocator, StyleXOptions::default()),
      &functions,
    );

    assert!(
      expr_eq(&result, &create_string_expr(&b, "var(--accent, blue)")),
      "expected `\"var(--accent, blue)\"`, got {:?}",
      result
    );
    assert_eq!(reads.get(), 1);
  }

  #[test]
  #[should_panic(expected = "Expected a string value but received a non-string expression.")]
  fn panics_for_an_argument_with_no_string() {
    let allocator = test_allocator();
    let b = AstBuilder::new(allocator);

    stylex_first_that_works(
      vec![
        create_string_expr(&b, "red"),
        create_object_expression(&b, vec![]),
      ],
      &mut StateManager::new(allocator, StyleXOptions::default()),
      &FunctionMap::default(),
    );
  }
}

#[cfg(test)]
mod fallback_plan {}
