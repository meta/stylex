//! The AST host answers for the nodes it converted, from every kind of root,
//! and only for those.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use stylex_state::{
  functions::{FunctionConfig, FunctionConfigType, FunctionMap, FunctionType},
  state_manager::StateManager,
};
use stylex_values::{Node, Value, ValueHost};

use super::AstHost;
use stylex_oxc_ast::clone_keep;

use crate::tests::support::{allocator, expr, object};

/// A function map that resolves `name` to the expression `code`.
fn functions_resolving(name: &str, code: &'static str) -> FunctionMap<'static> {
  let mut functions = FunctionMap::default();
  functions.identifiers.insert(
    name.into(),
    Box::new(FunctionConfigType::Regular(FunctionConfig {
      fn_ptr: FunctionType::Mapper(Rc::new(move || clone_keep(expr(code), allocator()))),
      takes_path: false,
    })),
  );
  functions
}

fn panic_message(read: impl FnOnce()) -> String {
  let payload = catch_unwind(AssertUnwindSafe(read)).expect_err("expected a refusal");
  payload
    .downcast_ref::<String>()
    .cloned()
    .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
    .unwrap_or_default()
}

/// The value of the property `key` of an object node.
fn property<'n>(node: &'n Node, key: &str) -> &'n Node {
  node
    .value
    .as_object()
    .expect("an object")
    .key_values()
    .find(|key_value| stylex_structures::value_read::key_name(&key_value.key) == key)
    .map(|key_value| &key_value.value)
    .expect("the property")
}

#[test]
fn resolves_identifiers_from_every_kind_of_root() {
  let functions = functions_resolving("x", "'resolved'");
  let mut state = StateManager::leaked_default();
  let mut host = AstHost::new(&mut state, &functions);

  let borrowed = expr("{ a: x }");
  let pairs = object("{ b: [1, x] }")
    .properties
    .iter()
    .filter_map(stylex_ast::ast::views::as_key_value)
    .collect::<Vec<_>>();

  let first = host.node(&borrowed);
  let listed = host.key_values(&pairs);
  let owned = host.owned_node(expr("{ c: (x) }"));

  let in_list = match &listed[0].value.value {
    Value::Array(items) => &items[1].as_ref().expect("an element").node,
    other => panic!("expected an array, got {other:?}"),
  };
  let in_owned = property(&owned, "c").unparenthesized();

  for node in [property(&first, "a"), in_list, in_owned] {
    let resolved = host.resolve_ident(node).expect("a binding");
    assert_eq!(resolved.value, Value::String("resolved".into()));
    // The resolved value is itself a node this host answers for.
    assert!(host.issued(resolved.origin));
  }
}

#[test]
fn an_identifier_with_no_binding_resolves_to_nothing() {
  let functions = functions_resolving("x", "1");
  let mut state = StateManager::leaked_default();
  let mut host = AstHost::new(&mut state, &functions);
  let root = expr("{ a: y }");
  let node = host.node(&root);

  assert_eq!(host.resolve_ident(property(&node, "a")), None);
}

#[test]
fn refuses_a_node_another_host_converted() {
  let functions = functions_resolving("x", "1");
  let mut first_state = StateManager::leaked_default();
  let mut second_state = StateManager::leaked_default();

  let first_root = expr("{ a: x }");
  let second_root = expr("{ b: 2 }");

  let node = {
    let mut first = AstHost::new(&mut first_state, &functions);
    first.node(&first_root)
  };

  let mut second = AstHost::new(&mut second_state, &functions);
  second.node(&second_root);

  assert!(
    panic_message(|| drop(second.resolve_ident(property(&node, "a"))))
      .contains("names no expression this host converted")
  );
}

#[test]
fn a_compiler_made_node_is_framed_from_its_value() {
  let mut state = StateManager::leaked_default();
  let mut host = AstHost::without_functions(&mut state);

  let message = panic_message(|| host.fail_at(&Node::made(Value::Bool(true)), "refused here"));

  assert!(message.contains("refused here"), "{message}");
}

#[test]
fn refuses_a_node_from_a_host_made_long_before() {
  let first_root = expr("{ a: x }");
  let node = {
    let mut state = StateManager::leaked_default();
    let mut first = AstHost::without_functions(&mut state);
    first.node(&first_root)
  };

  // Enough hosts in between for an identity that is reused to come round again.
  for _ in 0..254 {
    let mut state = StateManager::leaked_default();
    let mut between = AstHost::without_functions(&mut state);
    between.owned_node(expr("{ b: 1 }"));
  }

  let functions = functions_resolving("y", "'wrong host'");
  let mut state = StateManager::leaked_default();
  let mut second = AstHost::new(&mut state, &functions);
  let second_root = expr("{ a: y }");
  second.node(&second_root);

  assert!(
    panic_message(|| drop(second.resolve_ident(property(&node, "a"))))
      .contains("names no expression this host converted")
  );
}

#[test]
fn refuses_a_node_from_a_host_on_another_thread() {
  let node: Node = std::thread::spawn(|| {
    let root = expr("{ a: x }");
    let mut state = StateManager::leaked_default();
    let mut host = AstHost::without_functions(&mut state);
    host.node(&root)
  })
  .join()
  .unwrap();

  let message = std::thread::spawn(move || {
    let functions = functions_resolving("y", "'wrong thread'");
    let mut state = StateManager::leaked_default();
    let mut host = AstHost::new(&mut state, &functions);
    let root = expr("{ a: y }");
    host.node(&root);
    panic_message(|| drop(host.resolve_ident(property(&node, "a"))))
  })
  .join()
  .unwrap();

  assert!(
    message.contains("names no expression this host converted"),
    "{message}"
  );
}

#[test]
fn refuses_an_index_it_never_handed_out_and_the_default_source() {
  let functions = functions_resolving("x", "1");
  let mut state = StateManager::leaked_default();
  let mut host = AstHost::new(&mut state, &functions);
  let root = expr("{ a: x }");
  let node = host.node(&root);
  let a = property(&node, "a");

  let beyond = Node::new(
    a.value.clone(),
    stylex_values::Origin::new(node.origin.source().unwrap(), 99),
  );
  let defaulted = stylex_ast::ast::values::Numbering::default().node(&expr("x"));

  for foreign in [beyond, defaulted] {
    assert!(
      panic_message(|| drop(host.resolve_ident(&foreign)))
        .contains("names no expression this host converted")
    );
  }
  assert!(host.resolve_ident(a).is_some());
}
