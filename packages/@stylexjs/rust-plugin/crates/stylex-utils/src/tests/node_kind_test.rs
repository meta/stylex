/// Runs `work` on a stack sized for `levels` of nesting, as the compiler does with `stacker`.
fn on_a_stack_for<R>(levels: usize, work: impl FnOnce() -> R) -> R {
  let claim = levels * 64 * 1024 + 1024 * 1024;
  stacker::maybe_grow(claim, claim, work)
}

mod node_kind {
  use crate::node_kind::get_expr_node_kind;
  use stylex_oxc_ast::{
    ast::{Expression, Statement},
    span::SourceType,
    testing::{parse_expr_under, parse_program},
  };

  fn es_jsx() -> SourceType {
    stylex_oxc_ast::testing::es_jsx()
  }

  fn ts() -> SourceType {
    stylex_oxc_ast::testing::ts()
  }

  fn parse_expr(source: &str, source_type: SourceType) -> Expression<'static> {
    parse_expr_under(source, source_type)
  }

  #[track_caller]
  fn assert_kind(source: &str, syntax: SourceType, expected: &str) {
    assert_eq!(
      get_expr_node_kind(&parse_expr(source, syntax)),
      expected,
      "wrong node kind for `{}`",
      source
    );
  }

  #[test]
  fn names_every_kind_reachable_from_source() {
    let cases = [
      ("this", "ThisExpression"),
      ("[1, 2]", "ArrayExpression"),
      ("{ a: 1 }", "ObjectExpression"),
      ("function () {}", "FunctionExpression"),
      ("-1", "UnaryExpression"),
      ("typeof a", "UnaryExpression"),
      ("void 0", "UnaryExpression"),
      ("a++", "UpdateExpression"),
      ("--a", "UpdateExpression"),
      ("a + b", "BinaryExpression"),
      ("a instanceof b", "BinaryExpression"),
      ("a = 1", "AssignmentExpression"),
      ("a += 1", "AssignmentExpression"),
      ("a.b", "MemberExpression"),
      ("a[b]", "MemberExpression"),
      ("a ? b : c", "ConditionalExpression"),
      ("a()", "CallExpression"),
      ("new Date()", "NewExpression"),
      ("new Date", "NewExpression"),
      ("a, b", "SequenceExpression"),
      ("a", "Identifier"),
      ("undefined", "Identifier"),
      ("'a'", "StringLiteral"),
      ("true", "BooleanLiteral"),
      ("null", "NullLiteral"),
      ("1", "NumericLiteral"),
      ("1n", "BigIntLiteral"),
      ("/a/g", "RegExpLiteral"),
      ("`a${b}c`", "TemplateLiteral"),
      ("tag`a`", "TaggedTemplateExpression"),
      ("() => 1", "ArrowFunctionExpression"),
      ("async () => 1", "ArrowFunctionExpression"),
      ("class {}", "ClassExpression"),
      ("import.meta", "MetaProperty"),
      ("await p", "AwaitExpression"),
      ("(a)", "ParenthesizedExpression"),
      ("<div />", "JSXElement"),
      ("<></>", "JSXFragment"),
      ("a?.b", "OptionalMemberExpression"),
      ("a?.[b]", "OptionalMemberExpression"),
      ("a?.b()", "OptionalCallExpression"),
      ("a?.()", "OptionalCallExpression"),
    ];

    for (source, expected) in cases {
      assert_kind(source, es_jsx(), expected);
    }
  }

  /// ESTree gives `&&`, `||` and `??` their own node, while SWC keeps them in `Expr::Bin`.
  #[test]
  fn separates_a_logical_operator_from_an_arithmetic_one() {
    for source in ["a && b", "a || b", "a ?? b"] {
      assert_kind(source, es_jsx(), "LogicalExpression");
    }

    for source in ["a + b", "a & b", "a | b", "a === b", "a >> b"] {
      assert_kind(source, es_jsx(), "BinaryExpression");
    }
  }

  #[test]
  fn names_an_optional_chain_by_its_base() {
    assert_kind("a?.b!", ts(), "TSNonNullExpression");
    assert_kind("a?.b.c", es_jsx(), "OptionalMemberExpression");
    assert_kind("a?.b.c()", es_jsx(), "OptionalCallExpression");
    assert_kind("a?.b().c", es_jsx(), "OptionalMemberExpression");
  }

  /// SWC's `TsConstAssertion` covers both `x as const` and `<const>x`; both get the `as` name.
  #[test]
  fn names_both_const_assertion_spellings_after_the_as_form() {
    assert_kind("a as const", ts(), "TSAsExpression");
    assert_kind("<const>a", ts(), "TSAsExpression");

    assert_kind("<number>a", ts(), "TSTypeAssertion");
  }

  #[test]
  fn names_every_typescript_kind() {
    let cases = [
      ("<number>a", "TSTypeAssertion"),
      ("a as const", "TSAsExpression"),
      ("a as number", "TSAsExpression"),
      ("a!", "TSNonNullExpression"),
      ("a satisfies number", "TSSatisfiesExpression"),
      ("f<string>", "TSInstantiationExpression"),
    ];

    for (source, expected) in cases {
      assert_kind(source, ts(), expected);
    }
  }

  /// The expression a fixture's last statement returns.
  fn returned(source: &str) -> &'static Expression<'static> {
    let program = Box::leak(Box::new(parse_program(source, es_jsx())));
    let mut statements: &[Statement<'static>] = &program.body;
    loop {
      match statements.last() {
        Some(Statement::FunctionDeclaration(function)) => {
          statements = &function.body.as_ref().unwrap().statements;
        },
        Some(Statement::ClassDeclaration(class)) => match class.body.body.last() {
          Some(stylex_oxc_ast::ast::ClassElement::MethodDefinition(method)) => {
            statements = &method.value.body.as_ref().unwrap().statements;
          },
          other => panic!("no method in {other:?}"),
        },
        Some(Statement::ReturnStatement(ret)) => return ret.argument.as_ref().unwrap(),
        Some(Statement::ExpressionStatement(statement)) => return &statement.expression,
        other => panic!("nothing returned: {other:?}"),
      }
    }
  }

  /// SWC built these by hand; oxc reaches them only from source, so they are parsed in context.
  /// SWC-only nodes (`Lit::JSXText`, `JSXMember`, `JSXNamespacedName` and `JSXEmpty` as
  /// expressions, `PrivateName`, `Invalid`) have no oxc expression form and are not tested.
  #[test]
  fn names_the_kinds_that_only_appear_nested() {
    let super_prop = returned("class A extends B { m() { return super.x; } }");
    assert_eq!(get_expr_node_kind(super_prop), "MemberExpression");

    let yield_expr = returned("function* g() { yield; }");
    assert_eq!(get_expr_node_kind(yield_expr), "YieldExpression");

    let private_in = returned("class A { #x; m(o) { return #x in o; } }");
    assert_eq!(get_expr_node_kind(private_in), "BinaryExpression");

    assert_kind("import(a)", es_jsx(), "CallExpression");
    let new_target = returned("function f() { return new.target; }");
    assert_eq!(get_expr_node_kind(new_target), "MetaProperty");
  }

  #[test]
  fn describes_the_node_and_not_its_value() {
    assert_kind("'abc'.length", es_jsx(), "MemberExpression");
    assert_kind("unknowable.length", es_jsx(), "MemberExpression");
    assert_kind("[1, 2].filter(f)", es_jsx(), "CallExpression");
    assert_kind("(() => 1)()", es_jsx(), "CallExpression");
  }

  #[test]
  fn is_a_static_label() {
    let expr = parse_expr("a.b", es_jsx());
    let first: &'static str = get_expr_node_kind(&expr);
    let second: &'static str = get_expr_node_kind(&expr);

    assert_eq!(first, second);
    assert_eq!(first, "MemberExpression");
  }

  /// Depth stays below the parser's recursion limit, so this tests the label, not the parser.
  #[test]
  fn names_only_the_outermost_node_of_deep_syntax() {
    let depth = 500;
    let parens = format!("{}a{}", "(".repeat(depth), ")".repeat(depth));

    super::on_a_stack_for(depth, || {
      assert_kind(&parens, es_jsx(), "ParenthesizedExpression")
    });

    let calls = format!("a{}", "()".repeat(depth));

    super::on_a_stack_for(depth, || assert_kind(&calls, es_jsx(), "CallExpression"));

    let members = format!("a{}", ".b".repeat(depth));

    super::on_a_stack_for(depth, || {
      assert_kind(&members, es_jsx(), "MemberExpression")
    });
  }

  #[test]
  fn names_unicode_and_escaped_syntax() {
    assert_kind("\u{4f60}\u{597d}", es_jsx(), "Identifier");
    assert_kind("\\u0061bc", es_jsx(), "Identifier");
    assert_kind("'\\u{1F600}'", es_jsx(), "StringLiteral");
    assert_kind("`\\u{1F600}${a}`", es_jsx(), "TemplateLiteral");
  }
}

mod stmt_kind {
  use crate::node_kind::get_stmt_node_kind;
  use stylex_oxc_ast::{ast::Statement, span::SourceType, testing::parse_program};

  /// Parses the first statement as a script, because `with` is an error in a module.
  fn parse_stmt(source: &str, source_type: SourceType) -> Statement<'static> {
    let program = parse_program(source, source_type);
    match program.body.into_iter().next() {
      Some(stmt) => stmt,
      None => panic!("`{}` parsed to no statement at all", source),
    }
  }

  fn es() -> SourceType {
    SourceType::cjs()
  }

  fn ts() -> SourceType {
    SourceType::ts().with_script(true)
  }

  /// The first statement in the body of a loop, block or function, for kinds that can't stand alone.
  fn first_in_body(stmt: &Statement<'static>) -> &'static Statement<'static> {
    let stmt: &'static Statement<'static> = Box::leak(Box::new(stylex_oxc_ast::clone_keep(
      stmt,
      stylex_oxc_ast::testing::test_allocator(),
    )));
    let body = match stmt {
      Statement::WhileStatement(while_stmt) => match &while_stmt.body {
        Statement::BlockStatement(block) => &block.body,
        other => panic!("expected a block body, got {:?}", other),
      },
      Statement::BlockStatement(block) => &block.body,
      Statement::FunctionDeclaration(fn_decl) => match &fn_decl.body {
        Some(block) => &block.statements,
        None => panic!("a function declaration always has a body"),
      },
      other => panic!("no body to read on {:?}", other),
    };

    match body.first() {
      Some(inner) => inner,
      None => panic!("the body held no statement"),
    }
  }

  #[track_caller]
  fn assert_kind(source: &str, syntax: SourceType, expected: &str) {
    assert_eq!(
      get_stmt_node_kind(&parse_stmt(source, syntax)),
      expected,
      "wrong node kind for `{}`",
      source
    );
  }

  #[test]
  fn names_every_kind_reachable_from_source() {
    let cases = [
      ("{ a; }", "BlockStatement"),
      ("{}", "BlockStatement"),
      (";", "EmptyStatement"),
      ("debugger;", "DebuggerStatement"),
      ("with (a) { b; }", "WithStatement"),
      ("outer: a;", "LabeledStatement"),
      ("if (a) b;", "IfStatement"),
      ("if (a) b; else c;", "IfStatement"),
      ("switch (a) {}", "SwitchStatement"),
      ("switch (a) { case 1: break; default: }", "SwitchStatement"),
      ("throw a;", "ThrowStatement"),
      ("try {} catch (e) {}", "TryStatement"),
      ("try {} finally {}", "TryStatement"),
      ("while (a) b;", "WhileStatement"),
      ("do b; while (a);", "DoWhileStatement"),
      ("for (;;) ;", "ForStatement"),
      ("for (let i = 0; i < 1; i++) ;", "ForStatement"),
      ("for (const k in a) ;", "ForInStatement"),
      ("for (k in a) ;", "ForInStatement"),
      ("for (const v of a) ;", "ForOfStatement"),
      ("a;", "ExpressionStatement"),
      ("a = 1;", "ExpressionStatement"),
      ("class A {}", "ClassDeclaration"),
      ("function f() {}", "FunctionDeclaration"),
      ("async function f() {}", "FunctionDeclaration"),
      ("function* f() {}", "FunctionDeclaration"),
      ("var a;", "VariableDeclaration"),
      ("let a;", "VariableDeclaration"),
      ("const a = 1;", "VariableDeclaration"),
    ];

    for (source, expected) in cases {
      assert_kind(source, es(), expected);
    }
  }

  #[test]
  fn names_the_kinds_only_a_loop_or_a_function_body_can_hold() {
    let in_loop = parse_stmt("while (a) { break; }", es());
    assert_eq!(
      get_stmt_node_kind(first_in_body(&in_loop)),
      "BreakStatement"
    );

    let continuing = parse_stmt("while (a) { continue; }", es());
    assert_eq!(
      get_stmt_node_kind(first_in_body(&continuing)),
      "ContinueStatement"
    );

    let returning = parse_stmt("function f() { return 1; }", es());
    assert_eq!(
      get_stmt_node_kind(first_in_body(&returning)),
      "ReturnStatement"
    );

    let bare = parse_stmt("function f() { return; }", es());
    assert_eq!(get_stmt_node_kind(first_in_body(&bare)), "ReturnStatement");
  }

  /// ESTree spells SWC's separate `using` declaration as a `VariableDeclaration`.
  #[test]
  fn names_a_using_declaration_after_the_variable_form() {
    // A script may only hold `using` inside a block.
    let using = parse_stmt("{ using a = f(); }", es());
    assert_eq!(
      get_stmt_node_kind(first_in_body(&using)),
      "VariableDeclaration"
    );
    assert_eq!(
      get_stmt_node_kind(first_in_body(&using)),
      get_stmt_node_kind(&parse_stmt("const a = f();", es()))
    );
  }

  #[test]
  fn names_module_declarations() {
    let module = SourceType::mjs();
    assert_kind("import a from 'a';", module, "ImportDeclaration");
    assert_kind("export * from 'a';", module, "ExportAllDeclaration");
    assert_kind("export default 1;", module, "ExportDefaultDeclaration");
    assert_kind("export const a = 1;", module, "ExportNamedDeclaration");
    assert_kind("export { a } from 'a';", module, "ExportNamedDeclaration");
  }

  #[test]
  fn names_every_typescript_declaration() {
    let cases = [
      ("interface A {}", "TSInterfaceDeclaration"),
      ("type A = number;", "TSTypeAliasDeclaration"),
      ("enum A {}", "TSEnumDeclaration"),
      ("const enum A {}", "TSEnumDeclaration"),
      ("namespace A {}", "TSModuleDeclaration"),
      ("module A {}", "TSModuleDeclaration"),
      ("declare module 'a' {}", "TSModuleDeclaration"),
    ];

    for (source, expected) in cases {
      assert_kind(source, ts(), expected);
    }
  }

  /// Depth stays below the parser's recursion limit, so this tests the label, not the parser.
  #[test]
  fn names_only_the_outermost_statement_of_deep_syntax() {
    let depth = 200;
    let blocks = format!("{}a;{}", "{".repeat(depth), "}".repeat(depth));
    super::on_a_stack_for(depth, || assert_kind(&blocks, es(), "BlockStatement"));

    let loops = format!("{}a;", "while (a) ".repeat(depth));
    super::on_a_stack_for(depth, || assert_kind(&loops, es(), "WhileStatement"));

    let labels = format!(
      "{}a;",
      (0..depth).map(|n| format!("l{}: ", n)).collect::<String>()
    );
    super::on_a_stack_for(depth, || assert_kind(&labels, es(), "LabeledStatement"));

    assert_kind("if (a) { for (;;) ; }", es(), "IfStatement");
  }

  #[test]
  fn is_a_static_label() {
    let stmt = parse_stmt("for (;;) ;", es());
    let first: &'static str = get_stmt_node_kind(&stmt);
    let second: &'static str = get_stmt_node_kind(&stmt);

    assert_eq!(first, second);
    assert_eq!(first, "ForStatement");
  }

  #[test]
  fn every_name_is_an_estree_kind() {
    let sources = [
      "{}",
      ";",
      "debugger;",
      "with (a) {}",
      "outer: a;",
      "if (a) b;",
      "switch (a) {}",
      "throw a;",
      "try {} catch (e) {}",
      "while (a) b;",
      "do b; while (a);",
      "for (;;) ;",
      "for (const k in a) ;",
      "for (const v of a) ;",
      "a;",
      "class A {}",
      "function f() {}",
      "var a;",
    ];

    for source in sources {
      let kind = get_stmt_node_kind(&parse_stmt(source, es()));

      assert!(
        kind.ends_with("Statement") || kind.ends_with("Declaration"),
        "`{}` is named `{}`, which is neither a statement nor a declaration",
        source,
        kind
      );
      assert!(
        !kind.is_empty() && kind.is_ascii(),
        "`{}` is named `{}`, which no diagnostic can spell",
        source,
        kind
      );
    }
  }
}

mod file_syntax {
  use std::path::Path;

  use crate::node_kind::source_type_for_file;
  use stylex_oxc_ast::{allocator::Allocator, parser::Parser};

  /// A generic arrow and an angle-bracket assertion, which TSX would read as elements.
  const TYPESCRIPT_WITHOUT_JSX: &str =
    "const px = <T>(value: T) => `${value}px`;\nconst node = <HTMLElement>document.body;\n";

  const JSX: &str = "const element = <div>{value}</div>;\n";

  fn parses(file: &str, source: &str) -> bool {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type_for_file(Path::new(file))).parse();
    parsed.diagnostics.is_empty()
  }

  fn admits_jsx(file: &str) -> bool {
    let source_type = source_type_for_file(Path::new(file));
    assert!(
      source_type.is_typescript(),
      "{file} is not parsed as TypeScript"
    );
    source_type.is_jsx()
  }

  #[test]
  fn a_typescript_module_without_jsx_reads_angle_brackets_as_types() {
    for file in [
      "styles.ts",
      "styles.mts",
      "styles.cts",
      "/abs/path/styles.ts",
      "types.d.ts",
    ] {
      assert!(
        parses(file, TYPESCRIPT_WITHOUT_JSX),
        "{file} must read a generic arrow and a type assertion"
      );
      assert!(
        !parses(file, JSX),
        "{file} must not read an element, as no TypeScript toolchain does"
      );
    }
  }

  #[test]
  fn a_tsx_module_reads_an_element() {
    for file in ["App.tsx", "/abs/path/App.tsx"] {
      assert!(parses(file, JSX), "{file} must read an element");
      assert!(
        !parses(file, TYPESCRIPT_WITHOUT_JSX),
        "{file} reads `<T>` as an element, as every TSX toolchain does"
      );
    }
  }

  #[test]
  fn a_javascript_module_keeps_admitting_jsx() {
    for file in ["App.js", "App.jsx", "App.mjs", "App.cjs"] {
      assert!(parses(file, JSX), "{file} must keep reading an element");
    }
  }

  #[test]
  fn the_extension_is_matched_without_regard_to_case() {
    for file in ["Styles.TS", "styles.Mts", "STYLES.CTS"] {
      assert!(!admits_jsx(file), "{file} names TypeScript without JSX");
    }

    for file in ["App.TSX", "app.JSX", "APP.JS"] {
      assert!(admits_jsx(file), "{file} admits JSX in another case");
    }
  }

  #[test]
  fn an_unrecognised_extension_keeps_what_every_input_was_parsed_with() {
    // `Path::extension` reads a bare `.ts` as a hidden file, as the `swcPlugins` pre-pass does.
    for file in [
      "page",
      "page.",
      "page.vue",
      "page.svelte",
      "page.mdx",
      "page.ts.txt",
      ".ts",
      "/dir/.mts",
    ] {
      assert!(
        admits_jsx(file),
        "{file} is not a TypeScript-without-JSX extension"
      );
    }
  }

  #[test]
  fn every_answer_is_typescript() {
    for file in [
      "a.ts", "a.tsx", "a.js", "a.jsx", "a.mjs", "a.cjs", "a.mts", "a.cts", "a",
    ] {
      assert!(
        source_type_for_file(Path::new(file)).is_typescript(),
        "{file} must be parsed as TypeScript"
      );
    }
  }
}
