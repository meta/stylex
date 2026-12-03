//! Unit tests of the oxc-node printer on generated nodes (built with
//! `AstBuilder`, no `raw`, dummy spans), where the corpus tests (which print
//! parsed nodes) do not reach. Expected text is what the IR printer and SWC's
//! codegen print for the same IR nodes (`examples/print_oxc_check.rs`
//! `--captures` checks the emitter's real nodes both ways).

use oxc_allocator::{Allocator, Vec as AVec};
use oxc_ast::{ast::*, builder::AstBuilder};
use oxc_span::SPAN;
use oxc_syntax::number::NumberBase;
use stylex_frontend_oxc::print_oxc::{
  self, PrintOptions, prepare_generated_expression, prepare_generated_jsx_attribute_item,
};

fn num<'a>(ast: &AstBuilder<'a>, value: f64) -> Expression<'a> {
  Expression::new_numeric_literal(SPAN, value, None, NumberBase::Decimal, ast)
}

fn string<'a>(ast: &AstBuilder<'a>, value: &'a str) -> Expression<'a> {
  Expression::new_string_literal(SPAN, value, None, ast)
}

fn ident<'a>(ast: &AstBuilder<'a>, name: &'a str) -> Expression<'a> {
  Expression::new_identifier(SPAN, name, ast)
}

#[test]
fn generated_numbers_print_like_swc() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  for (value, text) in [
    (1.0, "1"),
    (1.5, "1.5"),
    (0.1 + 0.2, "0.30000000000000004"),
    (1e21, "1e+21"),
    (1e-7, "1e-7"),
    (0.0, "0"),
    (-0.0, "-0"),
    (f64::INFINITY, "1 / 0"),
    (f64::NAN, "0 / 0"),
  ] {
    assert_eq!(
      print_oxc::print_expression(&num(&ast, value)).unwrap(),
      text,
      "{value}"
    );
  }
  // `1..toString` needs two dots; `1.5.toString` does not.
  let member = |value| {
    Expression::new_static_member_expression(
      SPAN,
      num(&ast, value),
      IdentifierName::new(SPAN, "toString", &ast),
      false,
      &ast,
    )
  };
  assert_eq!(
    print_oxc::print_expression(&member(1.0)).unwrap(),
    "1..toString"
  );
  assert_eq!(
    print_oxc::print_expression(&member(1.5)).unwrap(),
    "1.5.toString"
  );
  // A non-finite number in a multiplicative slot.
  let product = Expression::new_binary_expression(
    SPAN,
    num(&ast, f64::INFINITY),
    BinaryOperator::Multiplication,
    num(&ast, f64::NAN),
    &ast,
  );
  assert_eq!(
    print_oxc::print_expression(&product).unwrap(),
    "1 / 0 * (0 / 0)"
  );
}

#[test]
fn generated_strings_print_like_swc() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  for (value, text) in [
    ("a", "\"a\""),
    ("it's", "\"it's\""),
    ("say \"hi\"", "'say \"hi\"'"),
    ("a\nb\t\u{0}1", "\"a\\nb\t\\x001\""),
    ("\u{2028}", "\"\\u2028\""),
  ] {
    assert_eq!(
      print_oxc::print_expression(&string(&ast, value)).unwrap(),
      text,
      "{value:?}"
    );
  }
}

#[test]
fn prepare_generated_quotes_strings_like_babel() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let mut e = string(&ast, "it's \"x\"\u{e9}");
  prepare_generated_expression(&alloc, &mut e);
  assert_eq!(
    print_oxc::print_expression(&e).unwrap(),
    "\"it's \\\"x\\\"\\xE9\""
  );
  assert_eq!(
    print_oxc::js_string_literal("\u{1F600}"),
    "\"\\uD83D\\uDE00\""
  );
}

#[test]
fn prepare_generated_adds_grouping_parentheses() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  // (a + b) * c, a - (b - c), (a ?? b) || c
  let add = Expression::new_binary_expression(
    SPAN,
    ident(&ast, "a"),
    BinaryOperator::Addition,
    ident(&ast, "b"),
    &ast,
  );
  let mut mul = Expression::new_binary_expression(
    SPAN,
    add,
    BinaryOperator::Multiplication,
    ident(&ast, "c"),
    &ast,
  );
  prepare_generated_expression(&alloc, &mut mul);
  assert_eq!(print_oxc::print_expression(&mul).unwrap(), "(a + b) * c");

  let inner = Expression::new_binary_expression(
    SPAN,
    ident(&ast, "b"),
    BinaryOperator::Subtraction,
    ident(&ast, "c"),
    &ast,
  );
  let mut sub = Expression::new_binary_expression(
    SPAN,
    ident(&ast, "a"),
    BinaryOperator::Subtraction,
    inner,
    &ast,
  );
  prepare_generated_expression(&alloc, &mut sub);
  assert_eq!(print_oxc::print_expression(&sub).unwrap(), "a - (b - c)");

  let nullish = Expression::new_logical_expression(
    SPAN,
    ident(&ast, "a"),
    LogicalOperator::Coalesce,
    ident(&ast, "b"),
    &ast,
  );
  let mut or =
    Expression::new_logical_expression(SPAN, nullish, LogicalOperator::Or, ident(&ast, "c"), &ast);
  prepare_generated_expression(&alloc, &mut or);
  assert_eq!(print_oxc::print_expression(&or).unwrap(), "(a ?? b) || c");

  // An arrow returning an object, and a call on a function expression.
  let object = Expression::new_object_expression(SPAN, AVec::new_in(&&alloc), &ast);
  let params = FormalParameters::new(
    SPAN,
    FormalParameterKind::ArrowFormalParameters,
    AVec::new_in(&&alloc),
    None,
    &ast,
  );
  let mut arrow = Expression::new_arrow_function_expression(
    SPAN,
    false,
    None,
    oxc_allocator::Box::new_in(params, &&alloc),
    None,
    ArrowFunctionBody::from(object),
    &ast,
  );
  prepare_generated_expression(&alloc, &mut arrow);
  assert_eq!(print_oxc::print_expression(&arrow).unwrap(), "()=>({})");
}

#[test]
fn generated_new_and_import_specifiers() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let new =
    Expression::new_new_expression(SPAN, ident(&ast, "Map"), None, AVec::new_in(&&alloc), &ast);
  assert_eq!(print_oxc::print_expression(&new).unwrap(), "new Map()");

  let spec = |imported: &'static str, local: &'static str| {
    ImportDeclarationSpecifier::ImportSpecifier(ImportSpecifier::boxed(
      SPAN,
      ModuleExportName::IdentifierName(IdentifierName::new(SPAN, imported, &ast)),
      BindingIdentifier::new(SPAN, local, &ast),
      ImportOrExportKind::Value,
      &ast,
    ))
  };
  let mut specifiers = AVec::new_in(&&alloc);
  specifiers.push(spec("create", "create"));
  specifiers.push(spec("props", "p"));
  let import = Statement::ImportDeclaration(ImportDeclaration::boxed(
    SPAN,
    Some(specifiers),
    StringLiteral::new(
      SPAN,
      "@stylexjs/stylex",
      Some("'@stylexjs/stylex'".into()),
      &ast,
    ),
    None,
    None,
    ImportOrExportKind::Value,
    &ast,
  ));
  assert_eq!(
    print_oxc::print_statement(&import).unwrap(),
    "import { create, props as p } from '@stylexjs/stylex';\n"
  );
}

#[test]
fn generated_jsx_attribute_strings() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let attr = |value: &'static str| {
    JSXAttributeItem::Attribute(JSXAttribute::boxed(
      SPAN,
      JSXAttributeName::Identifier(oxc_allocator::Box::new_in(
        JSXIdentifier::new(SPAN, "className", &ast),
        &&alloc,
      )),
      Some(JSXAttributeValue::StringLiteral(
        oxc_allocator::Box::new_in(StringLiteral::new(SPAN, value, None, &ast), &&alloc),
      )),
      &ast,
    ))
  };
  let mut plain = attr("x1 x2");
  prepare_generated_jsx_attribute_item(&alloc, &mut plain);
  assert_eq!(
    print_oxc::print_jsx_attribute_item(&plain).unwrap(),
    "className=\"x1 x2\""
  );
  // A value holding `"` keeps no raw and prints by SWC's quoting.
  let mut quoted = attr("a\"b");
  prepare_generated_jsx_attribute_item(&alloc, &mut quoted);
  assert_eq!(
    print_oxc::print_jsx_attribute_item(&quoted).unwrap(),
    "className='a\"b'"
  );
}

#[test]
fn source_recovers_assignment_target_parentheses_and_empty_members() {
  let source = "(a) = 1; ((b.c))++; class K { ; m() {} ; }";
  let alloc = Allocator::default();
  let ret = oxc_parser::Parser::new(&alloc, source, oxc_span::SourceType::mjs())
    .with_options(stylex_frontend_oxc::testing::parse_options())
    .parse();
  let with = PrintOptions {
    source: Some(source),
    reuse: None,
    comments: None,
    gaps: None,
  };
  let printed: Vec<String> = ret
    .program
    .body
    .iter()
    .map(|s| print_oxc::print_statement_with(s, with).unwrap())
    .collect();
  assert_eq!(
    printed,
    [
      "(a) = 1;\n",
      "((b.c))++;\n",
      "class K {\n    ;\n    m() {}\n    ;\n}\n"
    ]
  );
  // Without the source, the node prints as oxc holds it.
  let bare: Vec<String> = ret
    .program
    .body
    .iter()
    .map(|s| print_oxc::print_statement(s).unwrap())
    .collect();
  assert_eq!(bare, ["a = 1;\n", "b.c++;\n", "class K {\n    m() {}\n}\n"]);
}

#[test]
fn a_new_without_arguments_prints_them_where_it_would_change_meaning() {
  // As SWC's codegen prints it: a `new C` without an argument list moved
  // into a callee, tag or member object position gets `()`, since `new C.x`
  // and `new C()` alone would read `C.x` as the constructor or take the
  // call's arguments. Elsewhere it prints as written.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "new C;";
  let ret = oxc_parser::Parser::new(&alloc, source, oxc_span::SourceType::mjs())
    .with_options(stylex_frontend_oxc::testing::parse_options())
    .parse();
  let Statement::ExpressionStatement(statement) = &ret.program.body[0] else {
    panic!()
  };
  let authored = || statement.expression.clone_in(&alloc);
  let print = |e: &Expression<'_>| print_oxc::print_expression(e).unwrap();
  assert_eq!(print(&authored()), "new C");
  let member = Expression::new_static_member_expression(
    SPAN,
    authored(),
    IdentifierName::new(SPAN, "x", &ast),
    false,
    &ast,
  );
  assert_eq!(print(&member), "new C().x");
  let computed =
    Expression::new_computed_member_expression(SPAN, authored(), ident(&ast, "k"), false, &ast);
  assert_eq!(print(&computed), "new C()[k]");
  let call = Expression::new_call_expression(SPAN, authored(), None, AVec::new_in(&&alloc), false, &ast);
  assert_eq!(print(&call), "new C()()");
  let mut args = AVec::new_in(&&alloc);
  args.push(Argument::from(ident(&ast, "x")));
  let outer = Expression::new_new_expression(SPAN, authored(), None, args, &ast);
  assert_eq!(print(&outer), "new new C()(x)");
  // A `new` with no arguments of its own keeps the inner one bare.
  let Expression::NewExpression(inner) = authored() else {
    panic!()
  };
  let mut bare = inner.clone_in(&alloc);
  bare.callee = authored();
  assert_eq!(print(&Expression::NewExpression(bare)), "new new C");
}

#[test]
fn a_printed_block_copies_back_only_the_allowed_authored_gaps() {
  // Text between a printed block's statements that the AST lacks is copied
  // back only inside `gaps` (blanked Flow declarations), never a statement
  // the transform removed.
  let alloc = Allocator::default();
  let source = "function f() { a(); b(); c(); }";
  let mut ret = oxc_parser::Parser::new(&alloc, source, oxc_span::SourceType::mjs())
    .with_options(stylex_frontend_oxc::testing::parse_options())
    .parse();
  let Statement::FunctionDeclaration(f) = &mut ret.program.body[0] else {
    panic!()
  };
  f.body.as_mut().unwrap().statements.remove(1);
  let reuse = print_oxc::Reuse::default();
  let b = source.find("b();").unwrap() as u32;
  let print = |gaps: &[std::ops::Range<u32>]| {
    print_oxc::print_statement_with(
      &ret.program.body[0],
      PrintOptions {
        source: Some(source),
        reuse: Some(&reuse),
        comments: Some(&[]),
        gaps: Some(gaps),
      },
    )
    .unwrap()
  };
  assert!(!print(&[]).contains("b()"), "{}", print(&[]));
  assert!(print(&[b..b + 4]).contains("b();"), "{}", print(&[b..b + 4]));
}
