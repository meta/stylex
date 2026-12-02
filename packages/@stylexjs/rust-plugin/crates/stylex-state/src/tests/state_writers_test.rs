use stylex_oxc_ast::{
  ast::{Program, Statement, VariableDeclarator},
  testing::{es_jsx, parse_program},
};

use crate::{
  state_manager::StateManager,
  state_writers::{fill_state_declarations, fill_top_level_expressions},
  tests::prelude::{builder, make_var_declarator},
};
use stylex_ast::ast::convertors::create_number_expr;
use stylex_oxc_ast::span::Span;

fn module(source: &str) -> Program<'static> {
  parse_program(source, es_jsx())
}

/// The program `source` spells, with the initializer of its first declarator taken away.
/// `const x;` does not parse, so the fixture spells one and drops it.
fn module_without_init(source: &str) -> Program<'static> {
  let mut program = module(source);
  let declarations = match program.body.first_mut() {
    Some(Statement::VariableDeclaration(var)) => &mut var.declarations,
    Some(Statement::ExportDeclaration(export)) => match &mut export.declaration {
      stylex_oxc_ast::ast::Declaration::VariableDeclaration(var) => &mut var.declarations,
      other => panic!("the export declares no variable: {other:?}"),
    },
    other => panic!("the fixture does not start with a declaration: {other:?}"),
  };
  declarations[0].init = None;
  program
}

fn number_declarator(name: &str, value: f64) -> VariableDeclarator<'static> {
  make_var_declarator(name, create_number_expr(builder(), value))
}

mod fill_state_declarations_tests {
  use super::*;

  #[test]
  fn adds_declaration_to_empty_state() {
    let mut state = StateManager::leaked_default();
    let decl = number_declarator("x", 1.0);
    fill_state_declarations(&mut state, &decl);
    assert_eq!(state.declarations.len(), 1);
  }

  #[test]
  fn does_not_add_duplicate_declaration() {
    let mut state = StateManager::leaked_default();
    let decl = number_declarator("x", 1.0);
    fill_state_declarations(&mut state, &decl);
    fill_state_declarations(&mut state, &decl);
    assert_eq!(state.declarations.len(), 1);
  }

  #[test]
  fn adds_different_declarations() {
    let mut state = StateManager::leaked_default();
    let decl1 = number_declarator("x", 1.0);
    let decl2 = number_declarator("y", 2.0);
    fill_state_declarations(&mut state, &decl1);
    fill_state_declarations(&mut state, &decl2);
    assert_eq!(state.declarations.len(), 2);
  }

  #[test]
  fn adds_identical_declarations_from_different_positions() {
    let mut state = StateManager::leaked_default();

    let mut first = number_declarator("m", 1.0);
    first.span = Span::new(1, 10);
    let mut second = number_declarator("m", 1.0);
    second.span = Span::new(20, 30);

    fill_state_declarations(&mut state, &first);
    fill_state_declarations(&mut state, &second);

    assert_eq!(state.declarations.len(), 2);

    fill_state_declarations(&mut state, &first);
    fill_state_declarations(&mut state, &second);

    assert_eq!(state.declarations.len(), 2);
  }
}

/// The counts of top-level expressions and declarations the module records.
fn recorded_by(program: &Program<'static>) -> (usize, usize) {
  let mut state = StateManager::leaked_default();
  fill_top_level_expressions(program, &mut state);
  (state.top_level_expressions.len(), state.declarations.len())
}

mod fill_top_level_expressions_tests {
  use super::*;

  #[test]
  fn handles_empty_module() {
    assert_eq!(recorded_by(&module("")), (0, 0));
  }

  #[test]
  fn captures_exported_var_decl() {
    assert_eq!(recorded_by(&module("export const styles = 42;")), (1, 1));
  }

  #[test]
  fn captures_plain_var_stmt() {
    assert_eq!(recorded_by(&module("const localVar = 'value';")), (1, 1));
  }

  #[test]
  fn skips_var_decl_without_init() {
    assert_eq!(
      recorded_by(&module_without_init("const noInit = 0;")),
      (0, 0)
    );
  }

  #[test]
  fn captures_multiple_decls_in_one_statement() {
    assert_eq!(recorded_by(&module("const a = 1, b = 2;")), (2, 2));
  }

  #[test]
  fn captures_default_export() {
    assert_eq!(recorded_by(&module("export default 99;")), (1, 0));
  }
}

mod fill_top_level_expressions_paren_tests {
  use super::*;

  #[test]
  fn captures_paren_wrapped_default_export() {
    let program = module("export default (99);");
    let Some(Statement::ExportDefaultDeclaration(export)) = program.body.first() else {
      panic!("the fixture is not a default export");
    };
    assert!(matches!(
      export.declaration.as_expression(),
      Some(stylex_oxc_ast::ast::Expression::ParenthesizedExpression(_))
    ));
    assert_eq!(recorded_by(&program), (1, 0));
  }
}

mod fill_top_level_expressions_extra_tests {
  use super::*;

  #[test]
  fn ignores_import_decl_items() {
    assert_eq!(recorded_by(&module("import 'module';")).0, 0);
  }

  #[test]
  fn ignores_export_all_items() {
    assert_eq!(recorded_by(&module("export * from 'module';")).0, 0);
  }

  #[test]
  fn ignores_expression_stmts() {
    assert_eq!(recorded_by(&module("42;")).0, 0);
  }

  #[test]
  fn skips_exported_var_decl_without_init() {
    assert_eq!(
      recorded_by(&module_without_init("export const noInit = 0;")).0,
      0
    );
  }

  #[test]
  fn ignores_non_var_export_decls() {
    assert_eq!(recorded_by(&module("export function myFn() {}")).0, 0);
  }
}

mod fill_top_level_non_ident_pattern_tests {
  use super::*;

  #[test]
  fn export_decl_with_array_pattern_skipped() {
    assert_eq!(recorded_by(&module("export const [] = 1;")), (0, 0));
  }

  #[test]
  fn stmt_var_with_object_pattern_skipped() {
    assert_eq!(recorded_by(&module("const {} = 1;")).0, 0);
  }

  #[test]
  fn export_decl_with_pattern_records_no_expression() {
    assert_eq!(
      recorded_by(&module("export const {} = defineMarker();")).0,
      0
    );
  }

  #[test]
  fn statement_with_pattern_records_no_expression() {
    assert_eq!(recorded_by(&module("const {} = defineMarker();")).0, 0);
  }
}

mod fill_call_positions_tests {
  use stylex_oxc_ast::{
    CloneKeep,
    ast::{CallExpression, Expression, Program},
    parser::Parser,
    span::SourceType,
    testing::{es_jsx, parse_program, test_allocator, ts},
    visit::{Visit, walk},
  };

  use crate::{state_manager::StateManager, state_writers::fill_call_positions};

  /// Copies of the module's `create` calls, spans kept.
  #[derive(Default)]
  struct Calls(Vec<CallExpression<'static>>);

  impl Visit<'static> for Calls {
    fn visit_call_expression(&mut self, call: &CallExpression<'static>) {
      if matches!(&call.callee, Expression::Identifier(callee) if callee.name == "create") {
        self.0.push(call.clone_keep(test_allocator()));
      }

      walk::walk_call_expression(self, call);
    }
  }

  fn positions_of(source: &str) -> (StateManager<'static>, Vec<CallExpression<'static>>) {
    positions_of_in(source, es_jsx())
  }

  fn positions_of_ts(source: &str) -> (StateManager<'static>, Vec<CallExpression<'static>>) {
    positions_of_in(source, ts())
  }

  fn positions_of_in(
    source: &str,
    source_type: SourceType,
  ) -> (StateManager<'static>, Vec<CallExpression<'static>>) {
    positions_in_module(parse_program(source, source_type))
  }

  /// [`positions_of_ts`] for a source oxc reads whole but reports an early error for (SWC
  /// accepted it without one).
  fn positions_of_ts_with_early_error(
    source: &str,
  ) -> (StateManager<'static>, Vec<CallExpression<'static>>) {
    let allocator = test_allocator();
    let parsed = Parser::new(allocator, allocator.alloc_str(source), ts()).parse();
    assert!(!parsed.fatal_error, "failed to parse `{source}`");
    assert!(
      !parsed.diagnostics.is_empty(),
      "`{source}` parses cleanly now; read it with positions_of_ts"
    );
    positions_in_module(parsed.program)
  }

  fn positions_in_module(
    module: Program<'static>,
  ) -> (StateManager<'static>, Vec<CallExpression<'static>>) {
    let mut state = StateManager::leaked_default();

    fill_call_positions(&module, &mut state);

    let mut calls = Calls::default();
    calls.visit_program(&module);

    (state, calls.0)
  }

  #[track_caller]
  fn only_call_is_program_level(source: &str) -> bool {
    let (state, calls) = positions_of(source);

    assert_eq!(calls.len(), 1, "the source has to write one `create` call");

    state.is_program_level_call(&calls[0])
  }

  #[track_caller]
  fn only_call_is_bare_statement(source: &str) -> bool {
    let (state, calls) = positions_of(source);

    assert_eq!(calls.len(), 1, "the source has to write one `create` call");

    state.is_bare_call_statement(&calls[0])
  }

  #[test]
  fn a_call_a_module_statement_holds_is_at_program_level() {
    for source in [
      "const s = create({});",
      "export const s = create({});",
      "export default create({});",
      "const { a } = create({});",
      "export const { a } = create({});",
      "const all = [create({})];",
      "const all = [[create({})]];",
      "const all = { s: create({}) };",
      "const all = [{ s: create({}) }];",
      "const a = create({}).a;",
      "const s = Object.freeze(create({}));",
      "const s = true ? create({}) : null;",
      "const s = (0, create({}));",
      "create({});",
      "class C { p = create({}); }",
      "export class C { p = create({}); }",
    ] {
      assert!(
        only_call_is_program_level(source),
        "expected program level: {source}"
      );
    }
  }

  #[test]
  fn a_call_a_function_or_a_second_statement_holds_is_not_at_program_level() {
    for source in [
      "function f() { const s = create({}); }",
      "function f() { return create({}); }",
      "export const f = () => create({});",
      "const f = function () { return create({}); };",
      "if (cond) { const s = create({}); }",
      "{ const s = create({}); }",
      "for (const x of xs) { const s = create({}); }",
      "try { const s = create({}); } catch {}",
      "class C { m() { return create({}); } }",
      "class C { get p() { return create({}); } }",
      "class C { set p(v) { const s = create({}); } }",
      "class C { constructor(p = create({})) {} }",
      "class C { static { const s = create({}); } }",
      "const o = { get p() { return create({}); } };",
      "const o = { set p(v) { const s = create({}); } };",
      "function f() { create({}); }",
    ] {
      assert!(
        !only_call_is_program_level(source),
        "expected below program level: {source}"
      );
    }
  }

  #[test]
  fn a_for_head_declaration_is_one_statement_deeper() {
    assert!(!only_call_is_program_level(
      "for (const s = create({});;) {}"
    ));

    for source in [
      "for (s = create({});;) {}",
      "for (;create({});) {}",
      "for (;;create({})) {}",
      "for (const s of create({})) {}",
      "for (const s in create({})) {}",
      "for (s of create({})) {}",
    ] {
      assert!(
        only_call_is_program_level(source),
        "expected program level: {source}"
      );
    }
  }

  #[test]
  fn a_type_assertion_is_read_for_the_call_it_wraps() {
    for source in [
      "const s = create({}) as Styles;",
      "const s = (create({}) as Styles);",
      "const root = (create({}) as Styles).root;",
      "const s = create({}) satisfies Styles;",
      "const s = <Styles>create({});",
      "const s = create({}) as const;",
    ] {
      let (state, calls) = positions_of_ts(source);

      assert_eq!(calls.len(), 1, "the source has to write one `create` call");
      assert!(
        state.is_type_asserted_call(&calls[0]),
        "expected an asserted call: {source}"
      );
    }
  }

  #[test]
  fn a_call_beside_a_type_assertion_is_not_asserted() {
    for source in [
      "const s = create({});\nconst t = other() as Styles;",
      "const s = wrap(create({})) as Styles;",
      "const s = (create({}) as Styles).root;\nconst t = create({ b: 1 });",
    ] {
      let (state, calls) = positions_of_ts(source);

      assert!(
        !state.is_type_asserted_call(calls.last().expect("the source writes a call")),
        "expected no assertion over the last call: {source}"
      );
    }
  }

  #[test]
  fn a_function_does_not_hide_the_statement_after_it() {
    let (state, calls) =
      positions_of("function f() { return create({ a: 1 }); }\nconst s = create({ b: 2 });");

    assert_eq!(calls.len(), 2);
    assert!(!state.is_program_level_call(&calls[0]));
    assert!(state.is_program_level_call(&calls[1]));
  }

  #[test]
  fn a_call_that_is_a_whole_statement_is_recorded() {
    for source in ["create({});", "(create({}));", "((create({})));"] {
      assert!(
        only_call_is_bare_statement(source),
        "expected a bare statement: {source}"
      );
    }
  }

  #[test]
  fn a_call_something_reads_is_not_a_whole_statement() {
    for source in [
      "create({}).a;",
      "0, create({});",
      "await create({});",
      "const s = create({});",
      "f(create({}));",
    ] {
      assert!(
        !only_call_is_bare_statement(source),
        "expected a read call: {source}"
      );
    }
  }

  #[test]
  fn a_whole_statement_inside_a_function_is_recorded() {
    assert!(only_call_is_bare_statement("function f() { create({}); }"));
  }

  #[test]
  fn two_calls_that_read_alike_keep_their_own_positions() {
    let (state, calls) = positions_of(
      "const s = create({ a: { color: 'red' } });\nfunction f() { return create({ a: { color: 'red' } }); }",
    );

    assert_eq!(calls.len(), 2);
    assert!(state.is_program_level_call(&calls[0]));
    assert!(!state.is_program_level_call(&calls[1]));
  }

  #[test]
  fn a_long_module_keeps_every_position() {
    let source: String = (0..500)
      .map(|index| {
        format!("const s{index} = create({{}});\nfunction f{index}() {{ return create({{}}); }}\n")
      })
      .collect();

    let (state, calls) = positions_of(&source);

    assert_eq!(calls.len(), 1000);

    for (index, call) in calls.iter().enumerate() {
      assert_eq!(
        state.is_program_level_call(call),
        index % 2 == 0,
        "call {index} stands in the wrong place"
      );
    }
  }

  fn on_a_stack_for<R>(levels: usize, work: impl FnOnce() -> R) -> R {
    let claim = levels * 64 * 1024 + 1024 * 1024;
    stacker::maybe_grow(claim, claim, work)
  }

  #[test]
  fn deeply_nested_statements_do_not_stop_the_walk() {
    let depth = 200;
    let source = format!(
      "{}const s = create({{}});{}",
      "{".repeat(depth),
      "}".repeat(depth)
    );

    assert!(!on_a_stack_for(depth, || only_call_is_program_level(
      &source
    )));
  }

  #[test]
  fn a_call_a_namespace_holds_is_not_at_program_level() {
    for source in [
      "namespace Demo { const s = create({}); }",
      "export namespace Demo { const s = create({}); }",
      "namespace Demo { export const s = create({}); }",
      "export namespace Demo { export const s = create({}); }",
      "declare module \"m\" { const s = create({}); }",
    ] {
      let (state, calls) = positions_of_ts(source);

      assert_eq!(calls.len(), 1, "the source has to write one `create` call");
      assert!(
        !state.is_program_level_call(&calls[0]),
        "expected below program level: {source}"
      );
    }
  }

  #[test]
  fn a_default_export_a_namespace_holds_is_not_at_program_level() {
    let (state, calls) =
      positions_of_ts_with_early_error("namespace Demo { export default create({}); }");

    assert_eq!(calls.len(), 1, "the source has to write one `create` call");
    assert!(!state.is_program_level_call(&calls[0]));
  }

  #[test]
  fn a_namespace_does_not_hide_the_statement_after_it() {
    let (state, calls) = positions_of_ts(
      "namespace Demo { const a = create({ a: 1 }); }\nconst b = create({ b: 2 });",
    );

    assert_eq!(calls.len(), 2);
    assert!(!state.is_program_level_call(&calls[0]));
    assert!(state.is_program_level_call(&calls[1]));
  }

  #[test]
  fn an_empty_module_records_no_position() {
    let (state, calls) = positions_of("const s = 1;");

    let (_, absent_calls) = positions_of("create({});");
    let absent = absent_calls
      .first()
      .expect("the second source writes a call");

    assert!(calls.is_empty());
    assert!(!state.is_program_level_call(absent));
    assert!(!state.is_bare_call_statement(absent));
    assert!(!state.is_type_asserted_call(absent));
  }
}

mod top_level_declarator_lists_agree_tests {
  use stylex_oxc_ast::{
    CloneKeep,
    ast::{BindingPattern, CallExpression},
    testing::{es_jsx, parse_program, test_allocator},
    visit::{Visit, walk},
  };

  use stylex_structures::top_level_expression::TopLevelExpression;

  use crate::{state_manager::StateManager, state_writers::fill_top_level_expressions};

  /// Copies of every call of the module, spans kept.
  #[derive(Default)]
  struct Calls(Vec<CallExpression<'static>>);

  impl Visit<'static> for Calls {
    fn visit_call_expression(&mut self, call: &CallExpression<'static>) {
      self.0.push(call.clone_keep(test_allocator()));

      walk::walk_call_expression(self, call);
    }
  }

  #[track_caller]
  fn assert_both_lists_answer(source: &str) {
    let module = parse_program(source, es_jsx());
    let mut state = StateManager::leaked_default();

    fill_top_level_expressions(&module, &mut state);

    let mut calls = Calls::default();
    calls.visit_program(&module);

    for call in &calls.0 {
      let is_named_top_level = state
        .find_top_level_expr_by_span(call)
        .is_some_and(|TopLevelExpression(_, _, variable_name)| variable_name.is_some());

      assert_eq!(
        is_named_top_level,
        state.find_call_declaration_index_by_span(call).is_some(),
        "the two lists disagree about {source:?}"
      );
    }
  }

  #[test]
  fn the_position_names_the_declarator_the_call_initialises() {
    let source = "export const first = defineMarker();\nexport const second = defineMarker();";
    let module = parse_program(source, es_jsx());
    let mut state = StateManager::leaked_default();

    fill_top_level_expressions(&module, &mut state);

    let mut calls = Calls::default();
    calls.visit_program(&module);

    assert_eq!(calls.0.len(), 2, "the source writes two calls");

    for (call, expected) in calls.0.iter().zip(["first", "second"]) {
      let position = state
        .find_call_declaration_index_by_span(call)
        .expect("the call initialises a declarator");

      let name = match &state.declarations()[position].id {
        BindingPattern::BindingIdentifier(ident) => Some(ident.name.to_string()),
        _ => None,
      };

      assert_eq!(name.as_deref(), Some(expected));
    }
  }

  #[test]
  fn a_top_level_declarator_is_recorded_in_both_lists() {
    assert_both_lists_answer("export const marker = defineMarker();");
    assert_both_lists_answer("const marker = defineMarker();");
    assert_both_lists_answer("export const marker = (defineMarker());");
    assert_both_lists_answer("export const a = f(), b = g();");
  }

  #[test]
  fn a_pattern_declarator_is_recorded_in_neither_list() {
    assert_both_lists_answer("export const { marker } = defineMarker();");
    assert_both_lists_answer("const [marker] = defineMarker();");
  }

  #[test]
  fn an_unnamed_call_answers_no_declarator() {
    assert_both_lists_answer("function f() { const marker = defineMarker(); }");
    assert_both_lists_answer("export default defineMarker();");
  }
}

mod unmatchable_object_literals {
  use super::*;

  fn recorded(init: &str) -> (usize, usize) {
    recorded_by(&module(&format!("const styles = {init};")))
  }

  fn namespace(with_marker: bool) -> String {
    match with_marker {
      true => "{ kWkggS: 'x1e2nbdu', $$css: true }".to_owned(),
      false => "{ kWkggS: 'x1e2nbdu' }".to_owned(),
    }
  }

  #[test]
  fn a_constant_object_is_not_recorded_but_its_declarator_is() {
    let palette = format!("{{ red: '#f00', nested: {} }}", namespace(false));
    assert_eq!(recorded(&palette), (0, 1));
  }

  #[test]
  fn an_object_that_could_be_compiled_styles_is_recorded() {
    assert_eq!(recorded("{}"), (1, 1));
    assert_eq!(
      recorded(&format!("{{ root: {} }}", namespace(true))),
      (1, 1)
    );
    assert_eq!(recorded("{ red: '#f00', dynamic: () => 1 }"), (1, 1));
  }
}
