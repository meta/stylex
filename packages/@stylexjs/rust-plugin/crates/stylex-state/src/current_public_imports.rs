//! Current Babel contracts for lexical import identities and source placement.
use super::{
  ImportKind, InsertionSlot, StateManager, add_import_expression, flush_pending_insertions,
};
use stylex_oxc_ast::{
  Ctxt, DUMMY_SP, IdentLike,
  allocator::Vec as ArenaVec,
  ast::{
    BindingPattern, ImportDeclarationSpecifier as ImportSpecifier, ModuleExportName, Statement,
  },
  span::{GetSpanMut, Span},
  str::Ident,
  testing::{es_jsx, parse_program, test_allocator},
};
use stylex_structures::named_import_source::ImportSources;

fn new_state() -> StateManager<'static> {
  StateManager::new(test_allocator(), Default::default())
}

/// The first statement of `source`, parsed.
fn parsed(source: &str) -> Statement<'static> {
  match parse_program(source, es_jsx()).body.into_iter().next() {
    Some(statement) => statement,
    None => panic!("the fixture `{source}` holds no statement"),
  }
}

fn imported(source: &str, name: &str) -> Statement<'static> {
  parsed(&format!("import {{ {name} }} from '{source}';"))
}

fn imported_default(source: &str, name: &str) -> Statement<'static> {
  parsed(&format!("import {name} from '{source}';"))
}

fn at(mut item: Statement<'static>, span: Span) -> Statement<'static> {
  *item.span_mut() = span;
  item
}

fn statement(name: &str, span: Span) -> Statement<'static> {
  at(parsed(&format!("{name};")), span)
}

fn queued(item: Statement<'static>) -> &'static Statement<'static> {
  test_allocator().alloc(item)
}

fn body(items: Vec<Statement<'static>>) -> ArenaVec<'static, Statement<'static>> {
  ArenaVec::from_iter_in(items, &test_allocator())
}

fn shape(items: &[Statement<'_>]) -> Vec<String> {
  items
    .iter()
    .map(|item| match item {
      Statement::ImportDeclaration(import) => format!(
        "{}:{}",
        if import
          .specifiers
          .as_ref()
          .is_none_or(|specifiers| specifiers.is_empty())
        {
          "bare"
        } else {
          "named"
        },
        import.source.value.as_str().unwrap()
      ),
      Statement::ExpressionStatement(stmt) => match &stmt.expression {
        stylex_oxc_ast::ast::Expression::Identifier(ident) => ident.name.to_string(),
        _ => panic!("unexpected generated expression"),
      },
      _ => panic!("unexpected generated item"),
    })
    .collect()
}

fn specifiers<'b>(item: &'b Statement<'static>) -> &'b [ImportSpecifier<'static>] {
  let Statement::ImportDeclaration(import) = item else {
    panic!("import")
  };
  import
    .specifiers
    .as_ref()
    .map_or(&[][..], |specifiers| specifiers.as_slice())
}

#[test]
fn current_babel_runtime_named_import_uses_source_export_and_alias_hint() {
  let mut state = new_state();
  state.options.runtime_injection = Some(
    stylex_structures::named_import_source::RuntimeInjectionState::Named(
      stylex_structures::named_import_source::NamedImportSource {
        from: "custom".into(),
        r#as: "inj".into(),
      },
    ),
  );
  let binding = state.setup_injection_imports();
  assert_eq!(binding.name.as_str(), "_inj");
  let mut body = body(vec![]);
  flush_pending_insertions(&mut state, &mut body, true);
  let Statement::ImportDeclaration(import) = &body[0] else {
    panic!("import")
  };
  assert_eq!(import.source.value.as_str(), Some("custom"));
  let ImportSpecifier::ImportSpecifier(specifier) = &specifiers(&body[0])[0] else {
    panic!("named")
  };
  assert_eq!(specifier.local.name.as_str(), "_inject");
  assert!(
    matches!(&specifier.imported, ModuleExportName::IdentifierName(ident) if ident.name.as_str() == "inj")
  );
}

#[test]
fn current_babel_runtime_existing_default_import_merges_new_alias() {
  let mut state = new_state();
  state.options.runtime_injection =
    Some(stylex_structures::named_import_source::RuntimeInjectionState::Regular("runtime".into()));
  let first = at(imported_default("runtime", "inject"), Span::new(10, 20));
  let second = at(imported("stylex", "stylex"), Span::new(30, 40));
  for item in [&first, &second] {
    let Statement::ImportDeclaration(import) = item else {
      panic!("import")
    };
    state.push_top_import(import);
    state.record_authored_import_span(import.span);
  }
  let binding = state.setup_injection_imports();
  assert_eq!(binding.name.as_str(), "_inject2");
  let mut body = body(vec![first, second]);
  flush_pending_insertions(&mut state, &mut body, true);
  let import_specifiers = specifiers(&body[0]);
  assert_eq!(import_specifiers.len(), 2);
  assert!(
    matches!(&import_specifiers[1], ImportSpecifier::ImportSpecifier(named) if matches!(&named.imported, ModuleExportName::IdentifierName(name) if name.name.as_str() == "default"))
  );
  assert!(
    matches!(&body[2], Statement::VariableDeclaration(var) if matches!(&var.declarations[0].id, BindingPattern::BindingIdentifier(id) if id.name.as_str() == "_inject2"))
  );
}

#[test]
fn current_babel_uid_sequence_preserves_wrap_and_collisions() {
  let mut state = new_state();
  let names = (0..13)
    .map(|_| state.next_hoisted_ident("temp").name.to_string())
    .collect::<Vec<_>>();
  assert_eq!(
    names,
    vec![
      "_temp", "_temp2", "_temp3", "_temp4", "_temp5", "_temp6", "_temp7", "_temp8", "_temp9",
      "_temp0", "_temp1", "_temp10", "_temp11"
    ]
  );
  state
    .bound_names
    .extend(["_inject".into(), "_inject2".into()]);
  assert_eq!(state.next_hoisted_ident("inject").name.as_str(), "_inject3");
  assert_eq!(state.next_hoisted_ident("inject").name.as_str(), "_inject4");
}

#[test]
fn current_babel_import_identity_has_no_spelling_fallback() {
  // Each SWC `Mark` gave a fresh context; these are three distinct fresh contexts.
  let mut state = new_state();
  let imported = (Ident::from("stylex"), state.ctxt_gen.fresh());
  let shadow = (Ident::from("stylex"), state.ctxt_gen.fresh());
  state.insert_stylex_import(ImportSources::Regular("stylex".into()));
  assert!(!state.matches_namespace(&imported));
  state.insert_stylex_namespace_binding(imported.to_id());
  assert!(state.matches_namespace(&imported));
  assert!(!state.matches_namespace(&shadow));
  let method = (Ident::from("p"), state.ctxt_gen.fresh());
  assert_ne!(method.1, Ctxt::EMPTY);
  state.insert_stylex_api_binding(ImportKind::Props, method.to_id());
  assert!(state.matches_method(&method, ImportKind::Props));
  assert!(!state.matches_method(&method, ImportKind::Create));
}

#[test]
fn current_babel_theme_compensation_is_independent_of_runtime_injection() {
  let mut state = new_state();
  let mut body = body(vec![
    imported("stylex", "stylex"),
    imported("./tokens.stylex.js", "tokens"),
    statement("use", DUMMY_SP),
  ]);
  state.queue_theme_import_if_absent(queued(add_import_expression(
    state.builder(),
    "./tokens.stylex.js",
  )));
  flush_pending_insertions(&mut state, &mut body, false);
  assert_eq!(
    shape(&body),
    vec![
      "named:stylex",
      "bare:./tokens.stylex.js",
      "named:./tokens.stylex.js",
      "use"
    ]
  );
  let Statement::ImportDeclaration(bare) = &body[1] else {
    panic!("missing bare import")
  };
  assert_eq!(
    bare.source.raw.as_ref().map(|raw| raw.as_str()),
    Some("'./tokens.stylex.js'")
  );
}

#[test]
fn current_babel_theme_compensation_targets_the_successfully_read_declaration() {
  let mut state = new_state();
  let stylex = imported("stylex", "stylex");
  let unused = at(imported("tokens.stylex", "unused"), Span::new(10, 20));
  let read = at(imported("tokens.stylex", "tokens"), Span::new(30, 40));
  let Statement::ImportDeclaration(read_import) = &read else {
    panic!("import")
  };
  state.queue_theme_import_at(read_import);
  state.queue_theme_import_at(read_import);
  let mut body = body(vec![stylex, unused, read]);
  flush_pending_insertions(&mut state, &mut body, false);
  assert_eq!(
    shape(&body),
    vec![
      "named:stylex",
      "named:tokens.stylex",
      "bare:tokens.stylex",
      "named:tokens.stylex"
    ]
  );
}

#[test]
fn current_babel_theme_compensation_keeps_each_authored_import_position() {
  let mut state = new_state();
  let mut body = body(vec![
    imported("stylex", "stylex"),
    imported("./a.stylex.js", "a"),
    imported("react", "react"),
    imported("./b.stylex.js", "b"),
  ]);
  for source in ["./b.stylex.js", "./a.stylex.js", "./b.stylex.js"] {
    state.queue_theme_import_if_absent(queued(add_import_expression(state.builder(), source)));
  }
  flush_pending_insertions(&mut state, &mut body, false);
  assert_eq!(
    shape(&body),
    vec![
      "named:stylex",
      "bare:./a.stylex.js",
      "named:./a.stylex.js",
      "named:react",
      "bare:./b.stylex.js",
      "named:./b.stylex.js"
    ]
  );
}

#[test]
fn current_babel_statement_anchors_keep_atom_and_creation_source_order() {
  let first = Span::new(10, 20);
  let second = Span::new(30, 40);
  let mut state = new_state();
  let mut body = body(vec![
    statement("atom_use", first),
    statement("create_use", second),
  ]);

  state.queue_insertion(
    InsertionSlot::BeforeStatement(second),
    queued(statement("create_hoist", DUMMY_SP)),
  );
  state.replace_statement_anchor(Some(first));
  state.queue_at_current_statement(queued(statement("atom_rule", DUMMY_SP)));
  state.queue_at_current_statement(queued(statement("atom_hoist", DUMMY_SP)));
  state.replace_statement_anchor(None);
  flush_pending_insertions(&mut state, &mut body, false);
  assert_eq!(
    shape(&body),
    vec![
      "atom_rule",
      "atom_hoist",
      "atom_use",
      "create_hoist",
      "create_use"
    ]
  );
}
