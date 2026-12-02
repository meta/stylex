#[cfg(test)]
mod state_manager {
  use stylex_oxc_ast::{
    DUMMY_SP,
    allocator::Vec as ArenaVec,
    ast::{
      ArrayExpressionElement, BindingPattern, CallExpression, Expression, ExpressionStatement,
      ObjectPropertyKind, PropertyKey, PropertyKind, Statement, VariableDeclaration,
      VariableDeclarationKind, VariableDeclarator,
    },
    span::{GetSpanMut, Span},
    testing::{es_jsx, parse_program, test_allocator},
  };

  use crate::call_positions::{CallPositions, Position};
  use crate::state_manager::{
    InsertionSlot, StateManager, add_import_expression, flush_pending_insertions,
  };
  use crate::tests::prelude::{
    builder, ident, ident_at, make_var_declarator, make_var_declarator_no_init, object_expr,
    string_expr,
  };
  use stylex_ast::ast::factories::{
    arena_box, create_array_element, create_array_expression, create_array_hole,
    create_ident_call_expr, create_ident_name, create_key_value_prop, create_object_expression,
    create_spread_element, create_spread_prop, create_string_expr_or_spread, wrap_in_paren,
  };
  use stylex_enums::declaration_type::DeclarationType;
  use stylex_enums::top_level_expression::TopLevelExpressionKind;
  use stylex_structures::ceiling::Ceiling;
  use stylex_structures::evaluation_depth::MAX_EVALUATION_DEPTH;
  use stylex_structures::fold_ceilings::{MAX_FOLDED_CHARACTERS, MAX_FOLDED_ENTRIES};
  use stylex_structures::top_level_expression::TopLevelExpression;
  use stylex_utils::hash::{stable_hash_unspanned, stable_hash_unspanned_call};

  fn ident_expr(name: &str) -> Expression<'static> {
    Expression::Identifier(arena_box(builder(), ident(name)))
  }

  /// A copy of `expr` that keeps its spans and contexts (SWC's `Expr::clone`).
  fn copy(expr: &Expression<'static>) -> Expression<'static> {
    stylex_oxc_ast::clone_keep(expr, test_allocator())
  }

  /// The call as an expression, a copy that keeps its spans and contexts.
  fn call_expr(call: &CallExpression<'static>) -> Expression<'static> {
    Expression::CallExpression(arena_box(
      builder(),
      stylex_oxc_ast::clone_keep(call, test_allocator()),
    ))
  }

  /// `expr`, moved into an arena for a record that holds it by reference.
  fn held(expr: Expression<'static>) -> &'static Expression<'static> {
    test_allocator().alloc(expr)
  }

  fn queued(item: Statement<'static>) -> &'static Statement<'static> {
    test_allocator().alloc(item)
  }

  fn body(items: Vec<Statement<'static>>) -> ArenaVec<'static, Statement<'static>> {
    ArenaVec::from_iter_in(items, &test_allocator())
  }

  fn expr_stmt(value: &str) -> Statement<'static> {
    let b = builder();
    Statement::ExpressionStatement(arena_box(
      b,
      ExpressionStatement::new(DUMMY_SP, string_expr(value), b),
    ))
  }

  fn import_stmt(source: &str) -> Statement<'static> {
    add_import_expression(builder(), source)
  }

  fn var_decl_of(
    kind: VariableDeclarationKind,
    declarator: VariableDeclarator<'static>,
  ) -> Statement<'static> {
    let b = builder();
    Statement::VariableDeclaration(arena_box(
      b,
      VariableDeclaration::new(
        DUMMY_SP,
        kind,
        ArenaVec::from_iter_in([declarator], b),
        false,
        b,
      ),
    ))
  }

  fn var_decl_item(name: &str, init: Expression<'static>) -> Statement<'static> {
    var_decl_of(
      VariableDeclarationKind::Const,
      make_var_declarator(name, init),
    )
  }

  fn binding_name<'b>(declarator: &'b VariableDeclarator<'_>) -> Option<&'b str> {
    match &declarator.id {
      BindingPattern::BindingIdentifier(binding) => Some(binding.name.as_str()),
      _ => None,
    }
  }

  fn item_label(item: &Statement<'_>) -> String {
    match item {
      Statement::ExpressionStatement(expr_stmt) => match &expr_stmt.expression {
        Expression::StringLiteral(value) => value.value.as_str().unwrap_or("").to_string(),
        _ => "expr".to_string(),
      },
      Statement::VariableDeclaration(var_decl) => match binding_name(&var_decl.declarations[0]) {
        Some(name) => format!("var:{name}"),
        None => "var:pattern".to_string(),
      },
      Statement::ImportDeclaration(import) => {
        format!("import:{}", import.source.value.as_str().unwrap_or(""))
      },
      _ => "other".to_string(),
    }
  }

  fn item_labels(items: &[Statement<'_>]) -> Vec<String> {
    items.iter().map(item_label).collect()
  }

  #[test]
  fn flush_pending_insertions_places_each_slot_in_emit_order() {
    let mut state = StateManager::leaked_default();
    let styles_init = empty_object();
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let mut body = body(vec![
      expr_stmt("use strict"),
      import_stmt("existing"),
      var_decl_item("styles", styles_init),
    ]);

    state.queue_insertion(
      InsertionSlot::AfterImports,
      queued(expr_stmt("after_imports")),
    );
    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );
    state.queue_insertion(InsertionSlot::ThemeImports, queued(import_stmt("theme")));
    state.queue_insertion(
      InsertionSlot::BeforeImports,
      queued(expr_stmt("before_imports")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(
      item_labels(&body),
      vec![
        "use strict",
        "before_imports",
        "import:theme",
        "import:existing",
        "after_imports",
        "before_decl",
        "var:styles",
      ]
    );
  }

  #[test]
  fn flush_pending_insertions_drops_runtime_gated_slots_when_runtime_injection_is_disabled() {
    let mut state = StateManager::leaked_default();
    let styles_init = empty_object();
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let mut body = body(vec![
      expr_stmt("use strict"),
      import_stmt("existing"),
      var_decl_item("styles", styles_init),
    ]);

    state.queue_insertion(
      InsertionSlot::AfterImports,
      queued(expr_stmt("after_imports")),
    );
    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );
    state.queue_insertion(InsertionSlot::ThemeImports, queued(import_stmt("theme")));
    state.queue_insertion(
      InsertionSlot::BeforeImports,
      queued(expr_stmt("before_imports")),
    );

    flush_pending_insertions(&mut state, &mut body, false);

    assert_eq!(
      item_labels(&body),
      vec![
        "use strict",
        "import:theme",
        "import:existing",
        "after_imports",
        "var:styles",
      ]
    );
  }

  fn array_of(elements: Vec<ArrayExpressionElement<'static>>) -> Expression<'static> {
    create_array_expression(builder(), elements)
  }

  fn array_expr(elements: Vec<Expression<'static>>) -> Expression<'static> {
    array_of(elements.into_iter().map(create_array_element).collect())
  }

  fn paren_expr(inner: Expression<'static>) -> Expression<'static> {
    wrap_in_paren(builder(), inner)
  }

  fn empty_object() -> Expression<'static> {
    object_expr()
  }

  #[test]
  fn flush_pending_insertions_looks_through_an_array_initializer() {
    let mut state = StateManager::leaked_default();
    let styles_init = empty_object();
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let mut body = body(vec![var_decl_item("styles", array_expr(vec![styles_init]))]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(item_labels(&body), vec!["before_decl", "var:styles"]);
  }

  #[test]
  fn flush_pending_insertions_looks_through_nested_arrays_and_parentheses() {
    let mut state = StateManager::leaked_default();
    let styles_init = empty_object();
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let initializer = paren_expr(array_expr(vec![array_expr(vec![paren_expr(styles_init)])]));
    let mut body = body(vec![var_decl_item("styles", initializer)]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(item_labels(&body), vec!["before_decl", "var:styles"]);
  }

  #[test]
  fn flush_pending_insertions_reads_every_kind_of_array_element() {
    let mut state = StateManager::leaked_default();
    let name_init = string_expr("x1e2nbdu-B");
    let before_decl_hash = stable_hash_unspanned(&name_init);
    let initializer = array_expr(vec![ident_expr("label"), empty_object(), name_init]);
    let mut body = body(vec![var_decl_item("styles", initializer)]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(item_labels(&body), vec!["before_decl", "var:styles"]);
  }

  fn object_holding(entries: Vec<ObjectPropertyKind<'static>>) -> Expression<'static> {
    create_object_expression(builder(), entries)
  }

  fn named_prop(key: &str, value: Expression<'static>) -> ObjectPropertyKind<'static> {
    create_key_value_prop(builder(), key, value)
  }

  fn spread_prop(value: Expression<'static>) -> ObjectPropertyKind<'static> {
    create_spread_prop(builder(), value)
  }

  fn shorthand_prop(name: &str) -> ObjectPropertyKind<'static> {
    let b = builder();
    ObjectPropertyKind::new_object_property(
      DUMMY_SP,
      PropertyKind::Init,
      PropertyKey::new_static_identifier(DUMMY_SP, create_ident_name(b, name).name, b),
      ident_expr(name),
      false,
      true,
      false,
      b,
    )
  }

  #[test]
  fn flush_pending_insertions_looks_inside_an_object_an_array_holds() {
    let mut state = StateManager::leaked_default();
    let styles_init = empty_object();
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let initializer = array_expr(vec![object_holding(vec![named_prop("s", styles_init)])]);
    let mut body = body(vec![var_decl_item("styles", initializer)]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(item_labels(&body), vec!["before_decl", "var:styles"]);
  }

  #[test]
  fn flush_pending_insertions_reads_a_spread_and_steps_over_a_shorthand() {
    let mut state = StateManager::leaked_default();
    let styles_init = string_expr("x1e2nbdu-B");
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let held = object_holding(vec![
      shorthand_prop("label"),
      spread_prop(paren_expr(object_holding(vec![named_prop(
        "name",
        styles_init,
      )]))),
    ]);
    let mut body = body(vec![var_decl_item("styles", array_expr(vec![held]))]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(item_labels(&body), vec!["before_decl", "var:styles"]);
  }

  #[test]
  fn flush_pending_insertions_looks_inside_an_object_initializer() {
    let mut state = StateManager::leaked_default();
    let styles_init = empty_object();
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let mut body = body(vec![var_decl_item(
      "styles",
      object_holding(vec![named_prop("s", styles_init)]),
    )]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(item_labels(&body), vec!["before_decl", "var:styles"]);
  }

  #[test]
  fn flush_pending_insertions_stops_at_the_object_it_matched() {
    let mut state = StateManager::leaked_default();
    let inner = empty_object();
    let outer = object_holding(vec![named_prop("s", copy(&inner))]);
    let mut body = body(vec![var_decl_item("styles", copy(&outer))]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(stable_hash_unspanned(&outer)),
      queued(expr_stmt("outer")),
    );
    state.queue_insertion(
      InsertionSlot::BeforeDecl(stable_hash_unspanned(&inner)),
      queued(expr_stmt("inner")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(item_labels(&body), vec!["outer", "var:styles"]);
  }

  #[test]
  fn flush_pending_insertions_steps_over_a_declarator_with_no_initializer() {
    let mut state = StateManager::leaked_default();
    let styles_init = empty_object();
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let mut body = body(vec![
      var_decl_of(
        VariableDeclarationKind::Let,
        make_var_declarator_no_init("bare"),
      ),
      var_decl_item("styles", styles_init),
    ]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(
      item_labels(&body),
      vec!["var:bare", "before_decl", "var:styles"]
    );
  }

  #[test]
  fn flush_pending_insertions_steps_over_an_array_hole() {
    let mut state = StateManager::leaked_default();
    let styles_init = empty_object();
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let initializer = array_of(vec![
      create_array_hole(builder()),
      create_array_element(styles_init),
    ]);
    let mut body = body(vec![var_decl_item("styles", initializer)]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(item_labels(&body), vec!["before_decl", "var:styles"]);
  }

  #[test]
  fn flush_pending_insertions_reads_a_spread_like_what_it_spreads() {
    let mut state = StateManager::leaked_default();
    let styles_init = empty_object();
    let before_decl_hash = stable_hash_unspanned(&styles_init);
    let initializer = array_of(vec![ArrayExpressionElement::SpreadElement(arena_box(
      builder(),
      create_spread_element(builder(), array_expr(vec![styles_init])),
    ))]);
    let mut body = body(vec![var_decl_item("styles", initializer)]);

    state.queue_insertion(
      InsertionSlot::BeforeDecl(before_decl_hash),
      queued(expr_stmt("before_decl")),
    );

    flush_pending_insertions(&mut state, &mut body, true);

    assert_eq!(item_labels(&body), vec!["before_decl", "var:styles"]);
  }

  fn call_at(span: Span) -> CallExpression<'static> {
    let mut call = create_ident_call_expr(builder(), "defineMarker", vec![]);
    call.span = span;
    call
  }

  fn span_at(lo: u32, hi: u32) -> Span {
    Span::new(lo, hi)
  }

  #[test]
  fn find_top_level_expr_by_span_pins_the_entry_recorded_from_that_call() {
    let mut state = StateManager::leaked_default();

    let first = call_at(span_at(1, 10));
    let second = call_at(span_at(20, 30));

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::NamedExport,
      held(call_expr(&first)),
      Some("first".into()),
    ));
    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::Stmt,
      held(call_expr(&second)),
      Some("second".into()),
    ));

    assert_eq!(
      state.find_top_level_expr_by_span(&second).map(|tpe| &tpe.0),
      Some(&TopLevelExpressionKind::Stmt)
    );
    assert_eq!(
      state.find_top_level_expr_by_span(&first).map(|tpe| &tpe.0),
      Some(&TopLevelExpressionKind::NamedExport)
    );
    assert!(
      state
        .find_top_level_expr_by_span(&call_at(span_at(40, 50)))
        .is_none()
    );
  }

  #[test]
  fn find_top_level_expr_by_span_ignores_a_non_call_entry_at_the_same_position() {
    let mut state = StateManager::leaked_default();

    let call = call_at(span_at(1, 10));

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::NamedExport,
      held({
        let mut not_a_call = ident_expr("notACall");
        *not_a_call.span_mut() = span_at(1, 10);
        not_a_call
      }),
      Some("notACall".into()),
    ));

    assert!(state.find_top_level_expr_by_span(&call).is_none());
  }

  #[test]
  fn find_top_level_expr_by_span_never_matches_a_spanless_call() {
    let mut state = StateManager::leaked_default();

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::NamedExport,
      held(call_expr(&call_at(DUMMY_SP))),
      Some("synthesized".into()),
    ));

    assert!(
      state
        .find_top_level_expr_by_span(&call_at(DUMMY_SP))
        .is_none()
    );
  }

  #[test]
  fn declarations_gives_back_what_push_declaration_wrote() {
    let mut state = StateManager::leaked_default();

    assert!(state.declarations().is_empty());

    state.push_declaration(&make_var_declarator("first", ident_expr("a")));
    state.push_declaration(&make_var_declarator("second", ident_expr("b")));

    let names: Vec<String> = state
      .declarations()
      .iter()
      .filter_map(|declarator| binding_name(declarator))
      .map(str::to_string)
      .collect();

    assert_eq!(names, vec!["first", "second"]);
  }

  #[test]
  fn find_call_declaration_index_by_span_pins_the_declarator_that_call_initialises() {
    let mut state = StateManager::leaked_default();

    let first = call_at(span_at(1, 10));
    let second = call_at(span_at(20, 30));

    state
      .declarations
      .push(test_allocator().alloc(make_var_declarator("first", call_expr(&first))));
    state
      .declarations
      .push(test_allocator().alloc(make_var_declarator("second", call_expr(&second))));
    state
      .declarations
      .push(test_allocator().alloc(make_var_declarator("notACall", ident_expr("other"))));

    assert_eq!(state.find_call_declaration_index_by_span(&second), Some(1));
    assert_eq!(state.find_call_declaration_index_by_span(&first), Some(0));
    assert_eq!(
      state.find_call_declaration_index_by_span(&call_at(span_at(40, 50))),
      None
    );
  }

  #[test]
  fn a_parenthesised_initializer_is_found_by_the_call_it_holds() {
    let mut state = StateManager::leaked_default();

    let bare = call_at(span_at(1, 10));

    let mut wrapped = call_at(span_at(20, 30));
    wrapped.callee = ident_expr("defineConsts");

    state.push_declaration(&make_var_declarator("bare", call_expr(&bare)));
    state.push_declaration(&make_var_declarator("wrapped", {
      let mut paren = paren_expr(call_expr(&wrapped));
      *paren.span_mut() = span_at(19, 31);
      paren
    }));

    assert_eq!(state.find_call_declaration_index_by_span(&wrapped), Some(1));
    assert_eq!(state.find_call_declaration_index_by_span(&bare), Some(0));

    assert_eq!(
      state
        .find_call_declaration(&wrapped)
        .and_then(binding_name)
        .map(str::to_string),
      Some(String::from("wrapped"))
    );
  }

  #[test]
  fn find_call_declaration_by_span_reads_the_declarator_at_that_position() {
    let mut state = StateManager::leaked_default();

    let first = call_at(span_at(1, 10));
    let second = call_at(span_at(20, 30));

    state
      .declarations
      .push(test_allocator().alloc(make_var_declarator("first", call_expr(&first))));
    state
      .declarations
      .push(test_allocator().alloc(make_var_declarator("second", call_expr(&second))));

    assert_eq!(
      bound_name(state.find_call_declaration_by_span(&second)),
      Some("second")
    );
    assert!(
      state
        .find_call_declaration_by_span(&call_at(span_at(40, 50)))
        .is_none()
    );
  }

  #[test]
  fn find_call_declaration_index_by_span_never_matches_a_spanless_call() {
    let mut state = StateManager::leaked_default();

    state
      .declarations
      .push(test_allocator().alloc(make_var_declarator(
        "synthesized",
        call_expr(&call_at(DUMMY_SP)),
      )));

    assert_eq!(
      state.find_call_declaration_index_by_span(&call_at(DUMMY_SP)),
      None
    );
  }

  #[test]
  fn a_ceiling_held_by_the_options_struct_is_read_back_inside_its_bracket() {
    struct Reading {
      option: &'static str,
      hold: fn(&mut StateManager<'static>, usize),
      spend: fn(&StateManager<'static>) -> usize,
      ceiling: &'static Ceiling,
    }

    let readings = [
      Reading {
        option: "maxEvaluationDepth",
        hold: |state, held| state.options.max_evaluation_depth = held,
        spend: StateManager::evaluation_ceiling,
        ceiling: &MAX_EVALUATION_DEPTH,
      },
      Reading {
        option: "maxFoldedCharacters",
        hold: |state, held| state.options.max_folded_characters = held,
        spend: StateManager::character_ceiling,
        ceiling: &MAX_FOLDED_CHARACTERS,
      },
      Reading {
        option: "maxFoldedEntries",
        hold: |state, held| state.options.max_folded_entries = held,
        spend: StateManager::entry_ceiling,
        ceiling: &MAX_FOLDED_ENTRIES,
      },
    ];

    for reading in readings {
      let ceiling = reading.ceiling;

      for (held, expected) in [
        (0, 1),
        (usize::MAX, ceiling.limit),
        (ceiling.limit + 1, ceiling.limit),
        (ceiling.default, ceiling.default),
      ] {
        let mut state = StateManager::leaked_default();
        (reading.hold)(&mut state, held);

        assert_eq!(
          (reading.spend)(&state),
          expected,
          "{}: held {held}",
          reading.option
        );
      }
    }
  }

  fn call_of(name: &str, argument: &str) -> CallExpression<'static> {
    create_ident_call_expr(
      builder(),
      name,
      vec![create_string_expr_or_spread(builder(), argument)],
    )
  }

  fn call_of_at(name: &str, argument: &str, span: Span) -> CallExpression<'static> {
    let mut call = call_of(name, argument);
    call.span = span;
    call
  }

  fn bound_name<'b>(declarator: Option<&'b VariableDeclarator<'_>>) -> Option<&'b str> {
    declarator.and_then(binding_name)
  }

  fn declarator_at(
    name: &str,
    span: Span,
    init: Expression<'static>,
  ) -> VariableDeclarator<'static> {
    let mut declarator = make_var_declarator(name, init);
    declarator.span = span;
    declarator
  }

  #[test]
  fn find_call_declaration_pins_the_declarator_that_call_initialises() {
    let mut state = StateManager::leaked_default();

    let first = call_of("create", "first");
    let second = call_of("create", "second");

    state.push_declaration(&make_var_declarator("first", call_expr(&first)));
    state.push_declaration(&make_var_declarator("second", call_expr(&second)));
    state.push_declaration(&make_var_declarator("plain", string_expr("no call here")));

    assert_eq!(
      bound_name(state.find_call_declaration(&second)),
      Some("second")
    );
    assert!(
      state
        .find_call_declaration(&call_of("create", "absent"))
        .is_none()
    );
  }

  #[test]
  fn find_call_declaration_answers_with_the_earliest_of_equal_declarators() {
    let mut state = StateManager::leaked_default();

    let call = call_of("create", "shared");

    state.push_declaration(&make_var_declarator("earlier", call_expr(&call)));
    state.push_declaration(&make_var_declarator("later", call_expr(&call)));

    assert_eq!(
      bound_name(state.find_call_declaration(&call)),
      Some("earlier")
    );
  }

  #[test]
  fn a_call_is_found_by_content_collapsed_and_by_position_apart() {
    let mut state = StateManager::leaked_default();

    let earlier = call_of_at("create", "shared", span_at(1, 10));
    let later = call_of_at("create", "shared", span_at(20, 30));

    state.push_declaration(&make_var_declarator("earlier", call_expr(&earlier)));
    state.push_declaration(&make_var_declarator("later", call_expr(&later)));

    for call in [&earlier, &later] {
      assert_eq!(
        bound_name(state.find_call_declaration(call)),
        Some("earlier")
      );
    }

    assert_eq!(
      bound_name(state.find_call_declaration_by_span(&earlier)),
      Some("earlier")
    );
    assert_eq!(
      bound_name(state.find_call_declaration_by_span(&later)),
      Some("later")
    );
  }

  #[test]
  fn content_and_position_keep_disagreeing_across_five_thousand_equal_calls() {
    const DECLARATORS: usize = 5_000;

    let mut state = StateManager::leaked_default();

    let calls: Vec<CallExpression<'static>> = (0..DECLARATORS)
      .map(|index| {
        let start = (index as u32 + 1) * 100;
        call_of_at("create", "shared", span_at(start, start + 10))
      })
      .collect();

    for (index, call) in calls.iter().enumerate() {
      state.push_declaration(&make_var_declarator(
        &format!("styles{index}"),
        call_expr(call),
      ));
    }

    for index in [0usize, 1, 2_499, DECLARATORS - 1] {
      assert_eq!(
        bound_name(state.find_call_declaration(&calls[index])),
        Some("styles0"),
        "content lookup at {index}"
      );
      assert_eq!(
        bound_name(state.find_call_declaration_by_span(&calls[index])),
        Some(format!("styles{index}").as_str()),
        "positional lookup at {index}"
      );
    }

    assert!(
      state
        .find_call_declaration_by_span(&call_of_at("create", "shared", span_at(7, 8)))
        .is_none()
    );
  }

  #[test]
  fn find_call_declaration_ignores_a_declarator_with_no_initializer() {
    let mut state = StateManager::leaked_default();

    let mut bare = make_var_declarator("bare", string_expr("unused"));
    bare.init = None;
    state.push_declaration(&bare);

    assert!(
      state
        .find_call_declaration(&call_of("create", "anything"))
        .is_none()
    );
  }

  #[test]
  fn replacing_an_initializer_moves_the_declarator_to_the_call_it_now_holds() {
    let mut state = StateManager::leaked_default();

    let original = call_of("create", "original");
    let replacement = call_of("create", "replacement");

    state.push_declaration(&make_var_declarator("styles", call_expr(&original)));
    state.set_declaration_init(0, call_expr(&replacement));

    assert!(state.find_call_declaration(&original).is_none());
    assert!(state.find_call_declaration(&replacement).is_some());
  }

  #[test]
  fn replacing_an_initializer_with_a_non_call_leaves_it_findable_by_nothing() {
    let mut state = StateManager::leaked_default();

    let original = call_of("defineMarker", "marker");

    state.push_declaration(&make_var_declarator("marker", call_expr(&original)));
    state.set_declaration_init(0, string_expr("a compiled marker object"));

    assert!(state.find_call_declaration(&original).is_none());
  }

  #[test]
  fn replacing_an_initializer_with_the_same_call_keeps_it_findable() {
    let mut state = StateManager::leaked_default();

    let call = call_of("create", "unchanged");

    state.push_declaration(&make_var_declarator("styles", call_expr(&call)));
    state.set_declaration_init(0, call_expr(&call));

    assert!(state.find_call_declaration(&call).is_some());
  }

  #[test]
  fn replacing_an_initializer_out_of_range_changes_nothing() {
    let mut state = StateManager::leaked_default();

    let call = call_of("create", "only");

    state.push_declaration(&make_var_declarator("styles", call_expr(&call)));
    state.set_declaration_init(99, string_expr("nowhere"));

    assert!(state.find_call_declaration(&call).is_some());
  }

  #[test]
  fn find_top_level_expr_pins_the_entry_that_is_that_call() {
    let mut state = StateManager::leaked_default();

    let create = call_of("create", "styles");
    let theme = call_of("createTheme", "theme");

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::Stmt,
      held(call_expr(&create)),
      Some("styles".into()),
    ));
    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::NamedExport,
      held(call_expr(&theme)),
      Some("theme".into()),
    ));

    assert_eq!(
      state.find_top_level_expr(&theme).map(|tpe| tpe.0),
      Some(TopLevelExpressionKind::NamedExport)
    );
    assert!(
      state
        .find_top_level_expr(&call_of("create", "absent"))
        .is_none()
    );
  }

  #[test]
  fn find_top_level_expr_ignores_an_entry_that_merely_holds_the_call() {
    let mut state = StateManager::leaked_default();

    let call = call_of("create", "styles");

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::Stmt,
      held(array_expr(vec![call_expr(&call)])),
      Some("lotsOfStyles".into()),
    ));

    assert!(state.find_top_level_expr(&call).is_none());
  }

  fn positions_holding(span: Span) -> CallPositions {
    let mut positions = CallPositions::default();

    for position in [
      Position::ProgramLevel,
      Position::BareStatement,
      Position::TypeAsserted,
    ] {
      positions.record(span, position);
    }

    positions
  }

  #[test]
  fn a_call_position_answers_for_that_call_alone() {
    let mut state = StateManager::leaked_default();

    let recorded = call_of_at("create", "styles", span_at(12, 30));
    let beside = call_of_at("create", "styles", span_at(90, 99));

    state.record_call_positions(positions_holding(recorded.span));

    assert!(state.is_program_level_call(&recorded));
    assert!(state.is_bare_call_statement(&recorded));
    assert!(state.is_type_asserted_call(&recorded));

    assert!(!state.is_program_level_call(&beside));
    assert!(!state.is_bare_call_statement(&beside));
    assert!(!state.is_type_asserted_call(&beside));
  }

  #[test]
  fn a_span_less_call_stands_in_no_position() {
    let mut state = StateManager::leaked_default();

    let synthesized = call_of("create", "styles");

    state.record_call_positions(positions_holding(synthesized.span));

    assert!(!state.is_program_level_call(&synthesized));
    assert!(!state.is_bare_call_statement(&synthesized));
    assert!(!state.is_type_asserted_call(&synthesized));
  }

  #[test]
  fn a_bucket_an_entry_moved_back_into_still_answers_with_the_earliest() {
    let mut state = StateManager::leaked_default();

    let shared = call_of("create", "shared");
    let other = call_of("create", "other");

    for name in ["first", "second", "third"] {
      state.push_top_level_expression(TopLevelExpression(
        TopLevelExpressionKind::Stmt,
        held(call_expr(&shared)),
        Some(name.into()),
      ));
    }

    state.set_top_level_expr(0, call_expr(&other));
    state.set_top_level_expr(0, call_expr(&shared));

    assert_eq!(
      state
        .find_top_level_expr(&shared)
        .and_then(|tpe| tpe.2.as_ref())
        .map(|name| name.as_str()),
      Some("first")
    );
  }

  #[test]
  fn replacing_a_top_level_expression_moves_it_to_the_call_it_now_is() {
    let mut state = StateManager::leaked_default();

    let original = call_of("create", "original");
    let replacement = call_of("create", "replacement");

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::Stmt,
      held(call_expr(&original)),
      Some("styles".into()),
    ));
    state.set_top_level_expr(0, call_expr(&replacement));

    assert!(state.find_top_level_expr(&original).is_none());
    assert!(state.find_top_level_expr(&replacement).is_some());
  }

  #[test]
  fn find_top_level_expr_named_answers_for_the_name_it_binds() {
    let mut state = StateManager::leaked_default();

    let shared = call_expr(&call_of("create", "shared"));

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::NamedExport,
      held(copy(&shared)),
      Some("first".into()),
    ));
    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::Stmt,
      held(copy(&shared)),
      Some("second".into()),
    ));

    assert_eq!(
      state
        .find_top_level_expr_named(&"second".into(), &shared)
        .map(|tpe| tpe.0),
      Some(TopLevelExpressionKind::Stmt)
    );
    assert_eq!(
      state
        .find_top_level_expr_named(&"first".into(), &shared)
        .map(|tpe| tpe.0),
      Some(TopLevelExpressionKind::NamedExport)
    );
  }

  #[test]
  fn find_top_level_expr_named_refuses_a_name_whose_expression_has_moved_on() {
    let mut state = StateManager::leaked_default();

    let recorded = call_expr(&call_of("create", "recorded"));

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::Stmt,
      held(recorded),
      Some("styles".into()),
    ));

    assert!(
      state
        .find_top_level_expr_named(&"styles".into(), &string_expr("something else"))
        .is_none()
    );
    assert!(
      state
        .find_top_level_expr_named(&"absent".into(), &string_expr("anything"))
        .is_none()
    );
  }

  #[test]
  fn holds_declaration_dedups_on_position_then_content() {
    let mut state = StateManager::leaked_default();

    let first = declarator_at("styles", span_at(1, 10), string_expr("value"));
    let same_position_other_content = declarator_at("styles", span_at(1, 10), string_expr("other"));
    let same_content_other_position =
      declarator_at("styles", span_at(20, 30), string_expr("value"));

    state.push_declaration(&first);

    assert!(state.holds_declaration(&first));
    assert!(!state.holds_declaration(&same_position_other_content));

    assert!(!state.holds_declaration(&same_content_other_position));
  }

  #[test]
  fn holds_declaration_tells_synthesized_declarators_apart_by_content() {
    let mut state = StateManager::leaked_default();

    let first = declarator_at("a", DUMMY_SP, string_expr("first"));
    let second = declarator_at("b", DUMMY_SP, string_expr("second"));

    state.push_declaration(&first);

    assert!(state.holds_declaration(&first));
    assert!(!state.holds_declaration(&second));
  }

  #[test]
  fn matching_style_var_answers_for_the_name_the_declarator_binds() {
    let mut state = StateManager::leaked_default();

    let declarator = make_var_declarator("styles", call_expr(&call_of("create", "styles")));

    state.insert_style_var("styles".to_string(), &declarator);

    assert!(state.matching_style_var(&declarator).is_some());

    assert!(
      state
        .matching_style_var(&make_var_declarator(
          "other",
          call_expr(&call_of("create", "styles"))
        ))
        .is_none()
    );

    assert!(
      state
        .matching_style_var(&make_var_declarator(
          "styles",
          string_expr("something else")
        ))
        .is_none()
    );
  }

  #[test]
  fn matching_style_var_refuses_a_declarator_with_no_initializer() {
    let mut state = StateManager::leaked_default();

    state.insert_style_var(
      "styles".to_string(),
      &make_var_declarator("styles", call_expr(&call_of("create", "styles"))),
    );

    assert!(
      state
        .matching_style_var(&make_var_declarator_no_init("styles"))
        .is_none()
    );
  }

  #[test]
  fn matching_style_var_refuses_a_declarator_bound_to_a_pattern() {
    let mut state = StateManager::leaked_default();

    let init = call_expr(&call_of("create", "styles"));

    state.insert_style_var(
      "styles".to_string(),
      &make_var_declarator("styles", copy(&init)),
    );

    let Some(Statement::VariableDeclaration(declaration)) =
      parse_program("const {} = 0;", es_jsx())
        .body
        .into_iter()
        .next()
    else {
      panic!("the fixture is not a declaration");
    };
    let mut pattern_bound = declaration.unbox().declarations.into_iter().next().unwrap();
    pattern_bound.span = DUMMY_SP;
    pattern_bound.init = Some(init);

    assert!(state.matching_style_var(&pattern_bound).is_none());
  }

  #[test]
  fn replacing_a_style_var_initializer_moves_it_to_the_call_it_now_holds() {
    let mut state = StateManager::leaked_default();

    let original = call_of("create", "original");
    let replacement = call_of("create", "replacement");

    state.insert_style_var(
      "styles".to_string(),
      &make_var_declarator("styles", call_expr(&original)),
    );
    state.set_style_var_init("styles".to_string(), call_expr(&replacement));

    assert_eq!(
      state.style_vars["styles"]
        .init
        .as_ref()
        .and_then(|init| match init {
          Expression::CallExpression(call) => Some(call),
          _ => None,
        })
        .map(|call| stable_hash_unspanned_call(call) == stable_hash_unspanned_call(&replacement)),
      Some(true)
    );
  }

  #[test]
  fn inserting_a_style_var_twice_forgets_the_call_the_first_one_held() {
    let mut state = StateManager::leaked_default();

    let first = call_of("create", "first");
    let second = call_of("create", "second");

    state.insert_style_var(
      "styles".to_string(),
      &make_var_declarator("styles", call_expr(&first)),
    );
    state.insert_style_var(
      "styles".to_string(),
      &make_var_declarator("styles", call_expr(&second)),
    );

    assert!(
      state
        .matching_style_var(&make_var_declarator("styles", call_expr(&second)))
        .is_some()
    );
  }

  #[test]
  fn declared_as_tells_a_class_from_a_function_and_keeps_the_first_position() {
    let mut state = StateManager::leaked_default();

    let mut class_name = ident("Widget");
    class_name.span = span_at(1, 10);
    let mut later_spelling = ident("Widget");
    later_spelling.span = span_at(50, 60);

    state.add_class_name_declaration(&class_name);
    state.add_class_name_declaration(&later_spelling);
    state.add_function_name_declaration(&ident("render"));

    assert!(matches!(
      state.declared_as(&ident("Widget")),
      Some(DeclarationType::Class)
    ));
    assert!(matches!(
      state.declared_as(&ident("render")),
      Some(DeclarationType::Function)
    ));
    assert!(state.declared_as(&ident("unbound")).is_none());

    assert_eq!(
      state.class_name_declaration(&ident("Widget")),
      Some(span_at(1, 10))
    );
  }

  #[test]
  fn a_declaration_resolves_only_for_the_binding_its_own_context_names() {
    let mut state = StateManager::leaked_default();

    let outer = ident("Widget");

    let shadowed = ident_at("Widget", 1);

    state.add_class_name_declaration(&outer);

    assert!(matches!(
      state.declared_as(&outer),
      Some(DeclarationType::Class)
    ));

    assert!(state.declared_as(&shadowed).is_none());
  }

  #[test]
  fn the_lookups_stay_exact_across_ten_thousand_declarations() {
    let mut state = StateManager::leaked_default();

    let calls: Vec<CallExpression<'static>> = (0..10_000)
      .map(|index| call_of("create", &format!("styles{index}")))
      .collect();

    for (index, call) in calls.iter().enumerate() {
      let name = format!("styles{index}");

      state.push_declaration(&make_var_declarator(&name, call_expr(call)));
      state.push_top_level_expression(TopLevelExpression(
        TopLevelExpressionKind::Stmt,
        held(call_expr(call)),
        Some(name.as_str().into()),
      ));
    }

    for index in [0usize, 1, 4_999, 9_998, 9_999] {
      assert_eq!(
        bound_name(state.find_call_declaration(&calls[index])),
        Some(format!("styles{index}").as_str())
      );
      assert_eq!(
        state
          .find_top_level_expr(&calls[index])
          .and_then(|tpe| tpe.2.as_ref())
          .map(|name| name.as_str()),
        Some(format!("styles{index}").as_str())
      );
    }

    assert!(
      state
        .find_call_declaration(&call_of("create", "styles10000"))
        .is_none()
    );
  }

  #[test]
  fn find_top_level_expr_named_answers_for_a_redeclared_name() {
    let mut state = StateManager::leaked_default();

    let first = call_expr(&call_of("create", "first"));
    let second = call_expr(&call_of("create", "second"));

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::NamedExport,
      held(copy(&first)),
      Some("styles".into()),
    ));
    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::Stmt,
      held(copy(&second)),
      Some("styles".into()),
    ));

    assert_eq!(
      state
        .find_top_level_expr_named(&"styles".into(), &second)
        .map(|tpe| tpe.0),
      Some(TopLevelExpressionKind::Stmt)
    );
    assert_eq!(
      state
        .find_top_level_expr_named(&"styles".into(), &first)
        .map(|tpe| tpe.0),
      Some(TopLevelExpressionKind::NamedExport)
    );
  }

  #[test]
  fn find_top_level_expr_named_ignores_an_entry_bound_to_another_name() {
    let mut state = StateManager::leaked_default();

    let shared = call_expr(&call_of("create", "shared"));

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::NamedExport,
      held(copy(&shared)),
      Some("exported".into()),
    ));
    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::Stmt,
      held(copy(&shared)),
      Some("styles".into()),
    ));

    assert_eq!(
      state
        .find_top_level_expr_named(&"styles".into(), &shared)
        .map(|tpe| tpe.0),
      Some(TopLevelExpressionKind::Stmt)
    );
  }

  #[test]
  fn replacing_out_of_range_entries_changes_nothing() {
    let mut state = StateManager::leaked_default();

    let call = call_of("create", "only");

    state.push_top_level_expression(TopLevelExpression(
      TopLevelExpressionKind::Stmt,
      held(call_expr(&call)),
      Some("styles".into()),
    ));
    state.insert_style_var(
      "styles".to_string(),
      &make_var_declarator("styles", call_expr(&call)),
    );

    state.set_top_level_expr(99, string_expr("nowhere"));
    state.set_style_var_init("absent".to_string(), string_expr("nowhere"));

    assert!(state.find_top_level_expr(&call).is_some());
    assert!(
      state
        .matching_style_var(&make_var_declarator("styles", call_expr(&call)))
        .is_some()
    );
  }

  mod import_binding {
    use super::*;
    use stylex_ast::ast::factories::{create_binding_ident, create_string_lit};
    use stylex_oxc_ast::{
      Ctxt, CtxtCarrier,
      ast::{
        BindingIdentifier, IdentifierName, ImportDeclaration, ImportDeclarationSpecifier,
        ImportDefaultSpecifier, ImportNamespaceSpecifier, ImportOrExportKind, ImportSpecifier,
        ModuleExportName,
      },
    };

    fn import_from(
      source: &str,
      specifiers: Vec<ImportDeclarationSpecifier<'static>>,
    ) -> ImportDeclaration<'static> {
      let b = builder();
      ImportDeclaration::new(
        DUMMY_SP,
        Some(ArenaVec::from_iter_in(specifiers, b)),
        create_string_lit(b, source),
        None,
        None,
        ImportOrExportKind::Value,
        b,
      )
    }

    fn named_import(source: &str, names: &[&str]) -> ImportDeclaration<'static> {
      import_from(source, names.iter().map(|name| named(name, 0)).collect())
    }

    fn binding_at(name: &str, ctxt: u32) -> BindingIdentifier<'static> {
      let binding = create_binding_ident(builder(), name);
      binding.set_ctxt(Ctxt::from_u32(ctxt));
      binding
    }

    fn imported_name(name: &str) -> ModuleExportName<'static> {
      let b = builder();
      ModuleExportName::IdentifierName(IdentifierName::new(
        DUMMY_SP,
        create_ident_name(b, name).name,
        b,
      ))
    }

    fn named_as(
      local: &str,
      imported: ModuleExportName<'static>,
      ctxt: u32,
    ) -> ImportDeclarationSpecifier<'static> {
      let b = builder();
      ImportDeclarationSpecifier::ImportSpecifier(arena_box(
        b,
        ImportSpecifier::new(
          DUMMY_SP,
          imported,
          binding_at(local, ctxt),
          ImportOrExportKind::Value,
          b,
        ),
      ))
    }

    /// `import { local }`: oxc spells the imported name even where SWC left it out.
    fn named(local: &str, ctxt: u32) -> ImportDeclarationSpecifier<'static> {
      named_as(local, imported_name(local), ctxt)
    }

    /// `import { imported as local }`. oxc's imported name carries no context.
    fn aliased(local: &str, imported: &str, ctxt: u32) -> ImportDeclarationSpecifier<'static> {
      named_as(local, imported_name(imported), ctxt)
    }

    fn str_named(local: &str, imported: &str, ctxt: u32) -> ImportDeclarationSpecifier<'static> {
      named_as(
        local,
        ModuleExportName::StringLiteral(create_string_lit(builder(), imported)),
        ctxt,
      )
    }

    fn default_of(local: &str, ctxt: u32) -> ImportDeclarationSpecifier<'static> {
      let b = builder();
      ImportDeclarationSpecifier::ImportDefaultSpecifier(arena_box(
        b,
        ImportDefaultSpecifier::new(DUMMY_SP, binding_at(local, ctxt), b),
      ))
    }

    fn namespace_of(local: &str, ctxt: u32) -> ImportDeclarationSpecifier<'static> {
      let b = builder();
      ImportDeclarationSpecifier::ImportNamespaceSpecifier(arena_box(
        b,
        ImportNamespaceSpecifier::new(DUMMY_SP, binding_at(local, ctxt), b),
      ))
    }

    fn source_of<'b>(
      found: Option<(
        &'b ImportDeclaration<'static>,
        &'b ImportDeclarationSpecifier<'static>,
      )>,
    ) -> Option<&'b str> {
      found.and_then(|(import, _)| import.source.value.as_str())
    }

    #[test]
    fn answers_for_the_binding_a_specifier_declares() {
      let mut state = StateManager::leaked_default();

      state.push_top_import(&named_import("theme.stylex.js", &["spacing", "colors"]));
      state.push_top_import(&named_import("other.stylex.js", &["radii"]));

      assert_eq!(
        source_of(state.import_binding(&ident_at("colors", 0))),
        Some("theme.stylex.js")
      );
      assert_eq!(
        source_of(state.import_binding(&ident_at("radii", 0))),
        Some("other.stylex.js")
      );
      assert!(state.import_binding(&ident_at("unbound", 0)).is_none());
    }

    #[test]
    fn answers_for_nothing_where_the_module_imports_nothing() {
      let state = StateManager::leaked_default();

      assert!(state.import_binding(&ident_at("nonexistent", 0)).is_none());
    }

    #[test]
    fn answers_for_a_namespace_specifier() {
      let mut state = StateManager::leaked_default();

      state.push_top_import(&import_from(
        "@stylexjs/stylex",
        vec![namespace_of("stylex", 0)],
      ));

      assert!(state.import_binding(&ident_at("stylex", 0)).is_some());
      assert!(state.import_binding(&ident_at("other", 0)).is_none());
    }

    #[test]
    fn answers_for_a_default_specifier() {
      let mut state = StateManager::leaked_default();

      state.push_top_import(&import_from(
        "@stylexjs/stylex",
        vec![default_of("stylex", 0)],
      ));

      assert!(state.import_binding(&ident_at("stylex", 0)).is_some());
      assert!(state.import_binding(&ident_at("other", 0)).is_none());
    }

    #[test]
    fn does_not_match_a_renamed_import_by_the_name_it_was_aliased_away_from() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from(
        "@stylexjs/stylex",
        vec![aliased("localName", "create", 0)],
      ));

      assert!(state.import_binding(&ident_at("create", 0)).is_none());
    }

    #[test]
    fn finds_a_renamed_import_by_its_local_name() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from(
        "@stylexjs/stylex",
        vec![aliased("localName", "create", 0)],
      ));

      assert!(state.import_binding(&ident_at("localName", 0)).is_some());
    }

    #[test]
    fn does_not_match_a_string_named_specifier_by_its_imported_name() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from(
        "module",
        vec![str_named("localName", "strExport", 0)],
      ));

      assert!(state.import_binding(&ident_at("strExport", 0)).is_none());

      assert!(state.import_binding(&ident_at("localName", 0)).is_some());
    }

    #[test]
    fn refuses_a_reference_to_a_named_import_from_another_scope() {
      let mut state = StateManager::leaked_default();

      state.push_top_import(&named_import("theme.stylex.js", &["spacing"]));

      assert!(state.import_binding(&ident_at("spacing", 0)).is_some());
      assert!(state.import_binding(&ident_at("spacing", 1)).is_none());
    }

    #[test]
    fn refuses_a_reference_to_an_aliased_import_from_another_scope() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from(
        "zIndex.stylex.js",
        vec![aliased("zi", "zIndex", 1)],
      ));

      assert!(state.import_binding(&ident_at("zi", 2)).is_none());
      assert!(state.import_binding(&ident_at("zi", 1)).is_some());
    }

    #[test]
    fn matches_only_the_specifier_whose_context_agrees() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from("first.stylex.js", vec![named("shadowed", 1)]));
      state.push_top_import(&import_from("second.stylex.js", vec![named("shadowed", 2)]));

      assert_eq!(
        source_of(state.import_binding(&ident_at("shadowed", 2))),
        Some("second.stylex.js")
      );
    }

    #[test]
    fn answers_with_the_earliest_of_two_imports_of_one_name() {
      let mut state = StateManager::leaked_default();

      state.push_top_import(&named_import("first.stylex.js", &["spacing"]));
      state.push_top_import(&named_import("second.stylex.js", &["spacing"]));

      assert_eq!(
        source_of(state.import_binding(&ident_at("spacing", 0))),
        Some("first.stylex.js")
      );
    }

    #[test]
    fn matches_one_specifier_of_a_declaration_without_matching_its_siblings() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from(
        "tokens.stylex.js",
        vec![named("spacing", 1), named("zIndex", 1)],
      ));

      assert!(state.import_binding(&ident_at("spacing", 1)).is_some());
      assert!(state.import_binding(&ident_at("zIndex", 1)).is_some());
      assert!(state.import_binding(&ident_at("zIndex", 2)).is_none());
      assert!(state.import_binding(&ident_at("nothing", 1)).is_none());
    }

    #[test]
    fn a_shadowed_default_or_namespace_import_was_already_context_aware() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from(
        "theme.stylex.js",
        vec![default_of("theme", 1)],
      ));
      state.push_top_import(&import_from(
        "tokens.stylex.js",
        vec![namespace_of("tokens", 1)],
      ));

      assert!(state.import_binding(&ident_at("theme", 2)).is_none());
      assert!(state.import_binding(&ident_at("tokens", 2)).is_none());
      assert!(state.import_binding(&ident_at("theme", 1)).is_some());
      assert!(state.import_binding(&ident_at("tokens", 1)).is_some());
    }

    #[test]
    fn a_string_named_specifier_answers_only_for_its_local_binding() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from(
        "tokens.stylex.js",
        vec![str_named("spacing", "spacing-lg", 1)],
      ));

      assert!(state.import_binding(&ident_at("spacing-lg", 9)).is_none());
      assert!(state.import_binding(&ident_at("spacing-lg", 1)).is_none());

      assert!(state.import_binding(&ident_at("spacing", 1)).is_some());
      assert!(state.import_binding(&ident_at("spacing", 2)).is_none());
    }

    #[test]
    fn a_non_ascii_local_name_matches_by_binding_too() {
      let mut state = StateManager::leaked_default();

      state.push_top_import(&import_from("zIndex.stylex.js", vec![named("zIndex", 1)]));
      state.push_top_import(&import_from("accented.stylex.js", vec![named("zÍndex", 1)]));

      assert!(state.import_binding(&ident_at("zIndex", 1)).is_some());
      assert!(state.import_binding(&ident_at("zÍndex", 1)).is_some());
      assert!(state.import_binding(&ident_at("zÍndex", 2)).is_none());
    }

    #[test]
    fn answers_with_the_specifier_that_bound_the_name() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from(
        "tokens.stylex.js",
        vec![default_of("theme", 1), named("spacing", 1)],
      ));

      let (_, default_specifier) = match state.import_binding(&ident_at("theme", 1)) {
        Some(found) => found,
        None => panic!("the default specifier binds `theme`"),
      };
      assert!(matches!(
        default_specifier,
        ImportDeclarationSpecifier::ImportDefaultSpecifier(_)
      ));

      let (_, named_specifier) = match state.import_binding(&ident_at("spacing", 1)) {
        Some(found) => found,
        None => panic!("the named specifier binds `spacing`"),
      };
      assert!(matches!(
        named_specifier,
        ImportDeclarationSpecifier::ImportSpecifier(_)
      ));
    }

    #[test]
    fn an_empty_import_declaration_answers_for_nothing() {
      let mut state = StateManager::leaked_default();
      state.push_top_import(&import_from("side-effect.css", vec![]));

      assert!(state.import_binding(&ident_at("anything", 0)).is_none());
    }

    #[test]
    fn stays_exact_across_ten_thousand_specifiers() {
      let mut state = StateManager::leaked_default();

      let names: Vec<String> = (0..10_000).map(|index| format!("token{index}")).collect();

      for chunk in names.chunks(100) {
        let borrowed: Vec<&str> = chunk.iter().map(String::as_str).collect();

        state.push_top_import(&named_import("tokens.stylex.js", &borrowed));
      }

      for index in [0usize, 1, 4_999, 9_999] {
        assert!(state.import_binding(&ident_at(&names[index], 0)).is_some());
      }

      assert!(state.import_binding(&ident_at("token10000", 0)).is_none());
    }
  }

  mod declaration_of {
    use super::*;

    #[test]
    fn finds_the_declarator_that_binds_the_name() {
      let mut state = StateManager::leaked_default();

      state.push_declaration(&make_var_declarator("x", string_expr("1")));

      assert!(state.declaration_of(&ident("x")).is_some());
    }

    #[test]
    fn answers_for_nothing_where_the_module_declares_nothing() {
      let state = StateManager::leaked_default();

      assert!(state.declaration_of(&ident("nonexistent")).is_none());
    }

    #[test]
    fn stays_exact_across_ten_thousand_declarators() {
      let mut state = StateManager::leaked_default();

      let names: Vec<String> = (0..10_000).map(|index| format!("token{index}")).collect();

      for name in &names {
        state.push_declaration(&make_var_declarator(name, string_expr(name)));
      }

      for index in [0usize, 1, 4_999, 9_999] {
        assert!(state.declaration_of(&ident(&names[index])).is_some());
      }

      assert!(state.declaration_of(&ident("token10000")).is_none());
    }
  }

  mod css_property_seen_tests {
    use crate::state_manager::StateManager;

    #[test]
    fn reads_back_what_the_mutable_accessor_wrote() {
      let mut state = StateManager::leaked_default();

      assert!(state.css_property_seen().is_empty());

      state
        .css_property_seen_mut()
        .insert("marginInlineStart".to_string(), "10px".to_string());

      assert_eq!(
        state.css_property_seen().get("marginInlineStart"),
        Some(&"10px".to_string())
      );
    }
  }

  #[cfg(feature = "diagnostics")]
  mod keeping_the_module_source {
    use super::StateManager;
    use stylex_diagnostics::state::DiagnosticState;
    use stylex_oxc_ast::testing::{es_jsx, parse_program};

    fn keeps(debug_build: bool, reads_source_from_disk: bool) -> bool {
      let mut state = StateManager::leaked_default();

      state.options.use_real_file_for_source = reads_source_from_disk;
      state.keep_module_source_copy(&parse_program("", es_jsx()), debug_build);

      DiagnosticState::get_seen_module_source_code(&state).is_some()
    }

    #[test]
    fn a_debug_build_keeps_the_copy_whatever_the_option_says() {
      assert!(keeps(true, true));
      assert!(keeps(true, false));
    }

    #[test]
    fn a_release_build_keeps_the_copy_only_when_no_file_may_be_read() {
      assert!(!keeps(false, true));
      assert!(keeps(false, false));
    }
  }
}
