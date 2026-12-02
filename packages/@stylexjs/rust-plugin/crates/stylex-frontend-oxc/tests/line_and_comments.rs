//! `line_index::LineIndex` and `comment_map::CommentMap` (the corpus
//! differential is `examples/foundation_check.rs`).

use stylex_frontend_oxc::comment_map::CommentMap;
use stylex_frontend_oxc::line_index::{LineIndex, Location};
use stylex_frontend_oxc::{Dialect, SourceType};

#[test]
fn lines_and_columns_follow_swc() {
  let source = "a\r\nb\rc\u{2028}d\n\t😀x\n";
  let index = LineIndex::new(source);
  let at = |text: &str| index.location(source.find(text).unwrap() as u32);
  assert_eq!(
    at("a"),
    Location {
      line: 1,
      column: 0,
      column_display: 0
    }
  );
  // CRLF and a lone CR break lines; U+2028 does not.
  assert_eq!(at("b").line, 2);
  assert_eq!(at("c").line, 3);
  assert_eq!(
    at("d"),
    Location {
      line: 3,
      column: 2,
      column_display: 2
    }
  );
  // A tab is 4 columns wide; a 4-byte character is 2 UTF-16 units. SWC's
  // display column is `column - special + width`, so the emoji counts 3.
  assert_eq!(
    at("x"),
    Location {
      line: 4,
      column: 3,
      column_display: 7
    }
  );
  // The end of a file that ends with a line break is on the last line.
  assert_eq!(index.location(source.len() as u32).line, 4);
  assert_eq!(index.line_text(source, 0), Some("a\r"));
  assert_eq!(index.line_text(source, 1), Some("b\rc\u{2028}d"));
  assert_eq!(LineIndex::new("").line(0), 0);
}

#[test]
fn comments_lead_and_trail_with_swc_rules() {
  let source =
    "/* head */\nconst a = 1; // after a\nconst b = /* lead */ 2 /* trail */;\nf(x /* in */, y);\n";
  let map = CommentMap::parse(source, Dialect::JavaScript, SourceType::Module).unwrap();
  let pos = |text: &str| source.find(text).unwrap() as u32;
  let end = |text: &str| pos(text) + text.len() as u32;
  let texts = |list: &[stylex_frontend_oxc::comment_map::AttachedComment]| {
    list
      .iter()
      .map(|c| c.text(source).to_owned())
      .collect::<Vec<_>>()
  };
  assert_eq!(texts(map.leading(pos("const a"))), [" head "]);
  assert_eq!(texts(map.trailing(end("const a = 1;"))), [" after a"]);
  // After `=` (a punctuator that cannot carry a trailing comment) the block
  // comment leads `2`.
  assert_eq!(texts(map.leading(pos("2 /*"))), [" lead "]);
  // Followed directly by `;`: it trails `2`.
  assert_eq!(texts(map.trailing(end("= /* lead */ 2"))), [" trail "]);
  // After an identifier on the same line: it trails `x`.
  assert_eq!(texts(map.trailing(end("f(x"))), [" in "]);
  assert!(map.leading(pos("y")).is_empty());
}
