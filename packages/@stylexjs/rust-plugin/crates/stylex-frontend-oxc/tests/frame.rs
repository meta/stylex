//! Code frames on oxc (`stylex_frontend_oxc::frame`) against
//! `swc_common`'s emitter and source map, and the type stripping and
//! template conversion the frame search runs.

use std::sync::{Arc, Mutex};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use swc_core::common::errors::Handler;
use swc_core::common::{BytePos, FileName, SourceMap, Span as SwcSpan};

use stylex_frontend_oxc::frame::{FrameModule, FrameSource, stylex_error};
use stylex_frontend_oxc::line_index::LineIndex;
use stylex_frontend_oxc::{Dialect, SourceType};

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Shared {
  fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
    self.0.lock().unwrap().extend_from_slice(bytes);
    Ok(bytes.len())
  }
  fn flush(&mut self) -> std::io::Result<()> {
    Ok(())
  }
}

/// What `CodeFrame::create_error(span, message).emit()` prints.
fn swc_frame(
  name: &str,
  source: &str,
  span: Option<(u32, u32)>,
  message: &str,
  urls: &[&str],
) -> String {
  let cm = Arc::new(SourceMap::default());
  let file = cm.new_source_file(Arc::new(FileName::Custom(name.into())), source.to_owned());
  let buffer = Shared::default();
  let handler = Handler::with_emitter_writer(Box::new(buffer.clone()), Some(cm.clone()));
  let span = span.map_or(swc_core::common::DUMMY_SP, |(lo, hi)| {
    SwcSpan::new(file.start_pos + BytePos(lo), file.start_pos + BytePos(hi))
  });
  let mut diagnostic = handler.struct_span_err(span, &format!("[StyleX] {message}"));
  diagnostic.warn(
    "Line number isn't real, it's just a placeholder, Please check the actual line number in your editor.",
  );
  diagnostic.note(&format!("\n{}", urls.join("\n")));
  diagnostic.emit();
  String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap()
}

fn ours(
  name: &str,
  source: &str,
  span: Option<(u32, u32)>,
  message: &str,
  urls: &[&str],
) -> String {
  let index = LineIndex::new(source);
  stylex_error(
    FrameSource {
      name,
      text: source,
      index: &index,
    },
    span,
    message,
    urls,
  )
}

#[test]
fn frames_match_the_swc_emitter() {
  let source = "import * as stylex from '@stylexjs/stylex';\n\nconst styles = stylex.create({\n  root: {\n    color: 'red',\n    margin: foo(),\n  },\n  other: {\n\tpadding: 1,\n    x: 1,\n    y: 2,\n    z: 3,\n    w: 4,\n  },\n});\n";
  let at = |text: &str| {
    let start = source.find(text).unwrap() as u32;
    (start, start + text.len() as u32)
  };
  let cases = [
    Some(at("foo()")),
    Some(at("'red'")),
    // Multi-line spans: short, and long enough for `...`.
    Some(at("{\n    color: 'red',\n    margin: foo(),\n  }")),
    Some(at(
      "{\n\tpadding: 1,\n    x: 1,\n    y: 2,\n    z: 3,\n    w: 4,\n  }",
    )),
    Some(at("stylex.create({\n  root")),
    // An empty span, and the start of a line.
    Some((at("foo").0, at("foo").0)),
    Some(at("const")),
    None,
  ];
  for span in cases {
    for urls in [
      &[][..],
      &["https://stylexjs.com/docs/a", "https://stylexjs.com/docs/b"][..],
    ] {
      assert_eq!(
        ours("file.js", source, span, "A message", urls),
        swc_frame("file.js", source, span, "A message", urls),
        "span {span:?}"
      );
    }
  }
  // A ten-line file: the line-number column widens.
  let long: String = (0..12).map(|i| format!("const a{i} = {i};\n")).collect();
  let start = long.find("a10").unwrap() as u32;
  let span = Some((start, start + 3));
  assert_eq!(
    ours("x.js", &long, span, "m", &[]),
    swc_frame("x.js", &long, span, "m", &[])
  );
  // Wide and multi-byte characters before the span.
  let wide = "const s = '漢字😀' + bad;\n";
  let start = wide.find("bad").unwrap() as u32;
  let span = Some((start, start + 3));
  assert_eq!(
    ours("w.js", wide, span, "m", &[]),
    swc_frame("w.js", wide, span, "m", &[])
  );
}

#[test]
fn finds_the_fault_after_stripping_types() {
  let alloc = Allocator::default();
  let source = "const a = (x as any)!;\nconst b = 'a'.concat(c, d);\nclass K { constructor(private q: number) { super(); } r = 1 + 2; }\nconst e = `plain`;\n";
  let module = FrameModule::parse(&alloc, source, Dialect::TypeScript, SourceType::Module).unwrap();
  let parse_expr = |text: &'static str| {
    let ret = oxc_parser::Parser::new(&alloc, text, oxc_span::SourceType::ts()).parse_expression();
    ret.unwrap()
  };
  // `(x as any)!` is `(x)` once stripped.
  let span = module.find_expression(&alloc, &parse_expr("(x)")).unwrap();
  assert_eq!(
    &source[span.start as usize..span.end as usize],
    "(x as any)"
  );
  // `'a'.concat(c, d)` is the template `` `a${c}${d}` ``, a generated node
  // with no span (as `TplConverter` leaves it).
  let target = parse_expr("`a${c}${d}`");
  let span = module.find_expression(&alloc, &target).unwrap();
  assert!(span.is_empty() && span.start == 0);
  // A field initializer moved into the constructor keeps its span.
  let span = module
    .find_expression(&alloc, &parse_expr("1 + 2"))
    .unwrap();
  assert_eq!(&source[span.start as usize..span.end as usize], "1 + 2");
  assert_eq!(module.line(span), 3);
  // A simple template became a generated string: found, without a span.
  let span = module
    .find_expression(&alloc, &parse_expr("'plain'"))
    .unwrap();
  assert!(span.is_empty() && span.start == 0);
  // `this.q = q` was added after `super()`.
  let mut found = false;
  for stmt in &module.program.body {
    if let Statement::ClassDeclaration(class) = stmt {
      for element in &class.body.body {
        if let ClassElement::MethodDefinition(m) = element {
          let body = m.value.body.as_ref().unwrap();
          assert_eq!(body.statements.len(), 3);
          found = true;
        }
      }
    }
  }
  assert!(found);
}

#[test]
fn the_search_walks_like_swc() {
  // Review: SWC's finder skips types and visits a class body before its
  // heritage; the first match is the frame.
  let alloc = Allocator::default();
  let find = |source: &'static str, dialect: Dialect| {
    let module = FrameModule::parse(&alloc, source, dialect, SourceType::Module).unwrap();
    let target = oxc_parser::Parser::new(&alloc, "bad()", oxc_span::SourceType::mjs())
      .parse_expression()
      .unwrap();
    module.find_expression(&alloc, &target).map(|s| s.start)
  };
  assert_eq!(
    find(
      "type T = { [bad()]: number }; const value = bad();",
      Dialect::TypeScript
    ),
    Some(44)
  );
  assert_eq!(
    find(
      "class C extends base(bad()) { m() { bad(); } }",
      Dialect::JavaScript
    ),
    Some(36)
  );
}

#[test]
fn methods_and_declarations_walk_like_swc() {
  // Re-review: a method's key comes before its decorators, and the
  // declaration search visits a class body before its heritage.
  let alloc = Allocator::default();
  let source = "class C { @dec(bad()) [bad()]() {} }";
  let module = FrameModule::parse(&alloc, source, Dialect::TypeScript, SourceType::Module).unwrap();
  let target = oxc_parser::Parser::new(&alloc, "bad()", oxc_span::SourceType::mjs())
    .parse_expression()
    .unwrap();
  assert_eq!(
    module.find_expression(&alloc, &target).map(|s| s.start),
    Some(23)
  );
  let source = "class C extends (class Target {}) { m() { class Target {} } }";
  let module = FrameModule::parse(&alloc, source, Dialect::JavaScript, SourceType::Module).unwrap();
  assert_eq!(module.find_declaration("Target").map(|s| s.start), Some(42));
}

#[test]
fn accessors_walk_like_swc() {
  // Re-review 3: an auto-accessor's key and value come before its
  // decorators.
  let alloc = Allocator::default();
  let target = oxc_parser::Parser::new(&alloc, "bad()", oxc_span::SourceType::mjs())
    .parse_expression()
    .unwrap();
  for (source, at) in [
    ("class C { @dec(bad()) accessor [bad()] = 1; }", 32),
    ("class C { @dec(bad()) accessor x = bad(); }", 35),
  ] {
    let module =
      FrameModule::parse(&alloc, source, Dialect::TypeScript, SourceType::Module).unwrap();
    assert_eq!(
      module.find_expression(&alloc, &target).map(|s| s.start),
      Some(at),
      "{source}"
    );
  }
}

#[test]
fn only_ir_expressions_are_candidates() {
  // Review 4: shorthand names and non-computed keys are not expressions in
  // the IR; intermediate optional links are (`OptChain`).
  let alloc = Allocator::default();
  let find = |source: &'static str, target: &'static str| {
    let module =
      FrameModule::parse(&alloc, source, Dialect::JavaScript, SourceType::Module).unwrap();
    let target = oxc_parser::Parser::new(&alloc, target, oxc_span::SourceType::mjs())
      .with_options(oxc_parser::ParseOptions {
        preserve_parens: true,
        ..oxc_parser::ParseOptions::default()
      })
      .parse_expression()
      .unwrap();
    module
      .find_expression(&alloc, &target)
      .map(|s| (s.start, s.end))
  };
  assert_eq!(
    find("const obj = { bad };\nconst x = bad;", "bad"),
    Some((31, 34))
  );
  assert_eq!(
    find("const obj = { 'bad': 1 };\nconst x = 'bad';", "'bad'"),
    Some((36, 41))
  );
  assert_eq!(
    find("class K { 'bad' = 1; m() { return 'bad'; } }", "'bad'"),
    Some((34, 39))
  );
  assert_eq!(find("const x = a?.b.c;", "a?.b"), Some((10, 14)));
  assert_eq!(find("const x = a?.b().c;", "a?.b()"), Some((10, 16)));
}

#[test]
fn destructuring_keys_and_function_hints() {
  // Review 5: destructuring keys are `PropName`s in the IR, and oxc's
  // `pife`/`pure` hints are not part of IR equality.
  let alloc = Allocator::default();
  let find = |source: &'static str, target: &'static str| {
    let module =
      FrameModule::parse(&alloc, source, Dialect::JavaScript, SourceType::Module).unwrap();
    let target = oxc_parser::Parser::new(&alloc, target, oxc_span::SourceType::mjs())
      .parse_expression()
      .unwrap();
    module
      .find_expression(&alloc, &target)
      .map(|s| (s.start, s.end))
  };
  assert_eq!(
    find("const { 'bad': x } = obj;\nconst y = 'bad';", "'bad'"),
    Some((36, 41))
  );
  assert_eq!(
    find("({ 'bad': x } = obj);\nconst y = 'bad';", "'bad'"),
    Some((32, 37))
  );
  assert_eq!(
    find(
      "const f = (function() { return bad(); });",
      "function() { return bad(); }"
    ),
    Some((11, 39))
  );
  assert_eq!(
    find(
      "const f = /*#__NO_SIDE_EFFECTS__*/ function() { return bad(); };",
      "function() { return bad(); }"
    ),
    Some((35, 63))
  );
}

#[test]
fn member_targets_that_are_ir_expressions() {
  // Review 6: an update operand and a member in a pattern are expressions
  // in the IR (a plain assignment's target is not), and a trailing `!` in
  // an optional chain is stripped.
  let alloc = Allocator::default();
  let find = |source: &'static str, target: &'static str, dialect: Dialect| {
    let module = FrameModule::parse(&alloc, source, dialect, SourceType::Module).unwrap();
    let target = oxc_parser::Parser::new(&alloc, target, oxc_span::SourceType::mjs())
      .parse_expression()
      .unwrap();
    module
      .find_expression(&alloc, &target)
      .map(|s| (s.start, s.end))
  };
  let js = Dialect::JavaScript;
  assert_eq!(
    find("obj.value++;\nconst x = obj.value;", "obj.value", js),
    Some((0, 9))
  );
  assert_eq!(
    find(
      "for (obj.value of values);\nconst x = obj.value;",
      "obj.value",
      js
    ),
    Some((5, 14))
  );
  assert_eq!(
    find(
      "[obj.value] = values;\nconst x = obj.value;",
      "obj.value",
      js
    ),
    Some((1, 10))
  );
  assert_eq!(
    find("obj.value = 1;\nconst x = obj.value;", "obj.value", js),
    Some((25, 34))
  );
  assert_eq!(
    find(
      "const x = {value: obj?.value!};",
      "{value: obj?.value}",
      Dialect::TypeScript
    ),
    Some((10, 30))
  );
}

#[test]
fn update_identifiers_chain_spans_and_scope_cells() {
  // Review 7: an identifier update operand is an IR expression; a stripped
  // chain ends at its last link; a bound target (scope cells set) never
  // matches, as the IR compares scope contexts.
  let alloc = Allocator::default();
  let parse = |text: &'static str| {
    oxc_parser::Parser::new(&alloc, text, oxc_span::SourceType::mjs())
      .parse_expression()
      .unwrap()
  };
  let find = |source: &'static str, target: &Expression<'_>, dialect: Dialect| {
    let module = FrameModule::parse(&alloc, source, dialect, SourceType::Module).unwrap();
    module
      .find_expression(&alloc, target)
      .map(|s| (s.start, s.end))
  };
  let js = Dialect::JavaScript;
  assert_eq!(
    find("unknown++;\nconst x = unknown;", &parse("unknown"), js),
    Some((0, 7))
  );
  assert_eq!(
    find("unknown = 1;\nconst x = unknown;", &parse("unknown"), js),
    Some((23, 30))
  );
  assert_eq!(
    find(
      "const x = Math?.random()!;",
      &parse("Math?.random()"),
      Dialect::TypeScript
    ),
    Some((10, 24))
  );
  let function = parse("function(){}");
  assert_eq!(
    find("const f = function(){};", &function, js),
    Some((10, 22))
  );
  let Expression::FunctionExpression(f) = &function else {
    panic!()
  };
  f.scope_id
    .set(Some(oxc_syntax::scope::ScopeId::from_usize(3)));
  assert_eq!(find("const f = function(){};", &function, js), None);
}

#[test]
fn raised_arrows_match_parsed_ones() {
  // Review 8 (NIT): the IR raiser gives arrow parameters their arrow kind.
  use oxc_ast::builder::AstBuilder;
  use swc_core::ecma::ast as ir;
  let alloc = Allocator::default();
  let source = "const f = x => x;";
  let module = FrameModule::parse(&alloc, source, Dialect::JavaScript, SourceType::Module).unwrap();
  let ret = oxc_parser::Parser::new(&alloc, source, oxc_span::SourceType::mjs())
    .with_options(stylex_frontend_oxc::testing::parse_options())
    .with_config(oxc_parser::config::TokensParserConfig)
    .parse();
  let Statement::VariableDeclaration(decl) = &ret.program.body[0] else {
    panic!()
  };
  let init = decl.declarations[0].init.as_ref().unwrap();
  let lowered: ir::Expr =
    stylex_frontend_oxc::testing::lower_expression(source, &ret.tokens, Dialect::JavaScript, init)
      .unwrap();
  let raise = stylex_frontend_oxc::raise_ir::Raise {
    ast: AstBuilder::new(&alloc),
    alloc: &alloc,
    base: 0,
    contexts: None,
  };
  let raised = raise.expr(&lowered).unwrap();
  assert_eq!(
    module
      .find_expression(&alloc, &raised)
      .map(|s| (s.start, s.end)),
    Some((10, 16))
  );
}
