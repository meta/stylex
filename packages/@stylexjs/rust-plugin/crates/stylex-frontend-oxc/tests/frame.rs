//! Code frames on oxc (`stylex_frontend_oxc::frame`) against what
//! `swc_common`'s emitter printed for the same spans (`tests/goldens/frames`,
//! captured while the compiler linked SWC), and the type stripping and
//! template conversion the frame search runs.

use oxc_allocator::Allocator;
use oxc_ast::ast::*;

use stylex_frontend_oxc::frame::{FrameModule, FrameSource, stylex_error};
use stylex_frontend_oxc::line_index::LineIndex;
use stylex_frontend_oxc::{Dialect, SourceType};

/// What SWC's `CodeFrame::create_error(span, message).emit()` printed, in the
/// order the test asks.
fn swc_frame() -> String {
  use std::sync::atomic::{AtomicUsize, Ordering};
  static NEXT: AtomicUsize = AtomicUsize::new(0);
  let n = NEXT.fetch_add(1, Ordering::SeqCst);
  let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
    .join(format!("tests/goldens/frames/{n:02}.txt"));
  std::fs::read_to_string(&file).unwrap_or_else(|_| panic!("no golden {}", file.display()))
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
        swc_frame(),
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
    swc_frame()
  );
  // Wide and multi-byte characters before the span.
  let wide = "const s = '漢字😀' + bad;\n";
  let start = wide.find("bad").unwrap() as u32;
  let span = Some((start, start + 3));
  assert_eq!(
    ours("w.js", wide, span, "m", &[]),
    swc_frame()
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
