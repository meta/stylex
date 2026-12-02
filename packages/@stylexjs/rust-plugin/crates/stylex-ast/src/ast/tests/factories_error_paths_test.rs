//! Error-path tests for AST factory helpers.

use crate::ast::factories::create_boolean_prop;

/// `create_boolean_prop` should panic when required boolean value is missing.
#[test]
fn create_boolean_prop_none_panics() {
  let b = super::builder();
  let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    create_boolean_prop(b, "enabled", None)
  }));
  assert!(result.is_err());
}
