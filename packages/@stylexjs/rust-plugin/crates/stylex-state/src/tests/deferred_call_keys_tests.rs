//! Call keys deferred during discovery and settled for the StyleX roots answer every lookup
//! as keys computed at once do, for calls of any root.
use super::StateManager;
use rustc_hash::FxHashSet;
use stylex_ast::ast::factories::{create_binding_ident, create_var_declarator};
use stylex_oxc_ast::{ast::Expression, testing::parse_expr};

const INITS: [(&str, &str); 6] = [
  ("a", "memo(() => { return 1; })"),
  ("b", "stylex.create({ x: { color: 'red' } })"),
  ("c", "(other).x(1)"),
  ("d", "f()(2)"),
  ("e", "memo(() => { return 1; })"),
  ("g", "stylex.create({ y: { color: 'blue' } })"),
];

fn state(deferred: bool) -> StateManager<'static> {
  let mut state = StateManager::leaked_default();
  if deferred {
    state.defer_call_keys();
  }
  for (name, init) in INITS {
    let b = state.builder();
    let declarator = create_var_declarator(b, create_binding_ident(b, name), parse_expr(init));
    state.push_declaration(&declarator);
  }
  if deferred {
    state.settle_call_keys(&FxHashSet::from_iter(["stylex"]));
  }
  state
}

fn found(state: &StateManager<'static>, source: &str) -> Option<String> {
  let Expression::CallExpression(call) = parse_expr(source) else {
    panic!("the fixture is not a call");
  };
  state
    .find_call_declaration(&call)
    .and_then(|decl| decl.id.get_binding_identifier())
    .map(|ident| ident.name.to_string())
}

#[test]
fn deferred_call_keys_find_what_immediate_keys_find() {
  let now = state(false);
  let later = state(true);
  for source in [
    "memo(() => { return 1; })",
    "stylex.create({ x: { color: 'red' } })",
    "stylex.create({ y: { color: 'blue' } })",
    "stylex.create({ z: 1 })",
    "(other).x(1)",
    "other.x(1)",
    "f()(2)",
    "g()",
  ] {
    assert_eq!(found(&later, source), found(&now, source), "{source}");
  }
  assert_eq!(
    found(&later, "memo(() => { return 1; })").as_deref(),
    Some("a")
  );
  assert_eq!(found(&later, "f()(2)").as_deref(), Some("d"));
}
