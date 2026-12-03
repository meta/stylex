//! The oxc-node printer on parsed nodes whose text depends on the source
//! (assignment-target parentheses, empty class members, template raw text),
//! against what lowering then printing the IR gave
//! (`tests/goldens/print_oxc_source.jsonl`, recorded while the IR existed).

use oxc_allocator::Allocator;
use stylex_frontend_oxc::print_oxc::{self, PrintOptions};
use stylex_frontend_oxc::testing;

fn check(source: &str) {
  let alloc = Allocator::default();
  let ret = oxc_parser::Parser::new(&alloc, source, oxc_span::SourceType::mjs())
    .with_options(testing::parse_options())
    .with_config(oxc_parser::config::TokensParserConfig)
    .parse();
  assert!(ret.diagnostics.is_empty(), "{source:?}");
  let comments: Vec<_> = ret
    .program
    .comments
    .iter()
    .map(|c| c.span.start as usize..c.span.end as usize)
    .collect();
  let goldens: Vec<serde_json::Value> = include_str!("goldens/print_oxc_source.jsonl")
    .lines()
    .map(|line| serde_json::from_str(line).unwrap())
    .collect();
  for stmt in &ret.program.body {
    let expected = goldens
      .iter()
      .find(|golden| golden["source"].as_str() == Some(source))
      .and_then(|golden| golden["expected"].as_str())
      .unwrap_or_else(|| panic!("no golden for {source:?}"));
    let options = PrintOptions {
      source: Some(source),
      reuse: None,
      comments: Some(&comments),
      gaps: None,
    };
    assert_eq!(
      print_oxc::print_statement_with(stmt, options).unwrap(),
      expected,
      "{source:?}"
    );
  }
}

#[test]
fn source_trivia_and_raw_text_print_like_the_ir() {
  // Review 4: line comments and Unicode spaces around a parenthesized
  // target, a block comment holding `/*`, an empty member after a line
  // comment ended by U+2028, and template raw text with CR or CRLF.
  for source in [
    "(// comment\na) = 1;",
    "(\u{a0}a\u{a0}) = 1;",
    "(/* x /* y */ a) = 1;",
    "(a /* z */) = 1;",
    "class A { //c\u{2028}; m() {} }",
    "tag`a\r\nb`;",
    "tag`a\rb`;",
    "`a\r\nb${c}d\re`;",
  ] {
    check(source);
  }
}
