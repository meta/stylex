use std::rc::Rc;

use stylex_ast::ast::convertors::create_string_expr;
use stylex_structures::stylex_env::{EnvEntry, EnvExpr, JSFunction};

use crate::functions::FunctionConfigType;

#[test]
fn an_env_object_holds_no_map() {
  let mut env = indexmap::IndexMap::default();

  env.insert(
    "breakpoint".to_string(),
    EnvEntry::Expr(EnvExpr::string("sm")),
  );
  env.insert(
    "spacing".to_string(),
    EnvEntry::Function(JSFunction::new(|b, _| create_string_expr(b, "8px"))),
  );

  assert!(
    FunctionConfigType::EnvObject(Rc::new(env))
      .as_map_mut()
      .is_none()
  );
}
