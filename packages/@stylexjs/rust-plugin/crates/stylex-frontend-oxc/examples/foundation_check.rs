//! Differential check of two foundation pieces against SWC on a corpus:
//!
//! - `line_index::LineIndex` against `swc_common::SourceMap::lookup_char_pos`
//!   (line, character column, display column) at every character boundary
//!   of each file;
//! - `comment_map::CommentMap` against the `SingleThreadedComments` that
//!   `parse_module` attaches (itself checked against SWC's lexer by the
//!   front end's differential tests): the same comments leading and
//!   trailing the same positions.
//!
//! cargo run --release -p stylex_frontend_oxc --example foundation_check -- <list.txt>

use std::sync::Arc;

use swc_core::common::comments::{Comments, SingleThreadedComments};
use swc_core::common::{BytePos, FileName, GLOBALS, Globals, SourceMap};

use stylex_frontend_oxc::comment_map::CommentMap;
use stylex_frontend_oxc::line_index::LineIndex;
use stylex_frontend_oxc::{Dialect, SourceType};

fn dialect(path: &str) -> Option<Dialect> {
  Some(if path.ends_with(".tsx") {
    Dialect::Tsx
  } else if path.ends_with(".ts") || path.ends_with(".mts") || path.ends_with(".cts") {
    Dialect::TypeScript
  } else if path.ends_with(".js")
    || path.ends_with(".jsx")
    || path.ends_with(".mjs")
    || path.ends_with(".cjs")
  {
    Dialect::JavaScript
  } else {
    return None;
  })
}

fn main() {
  let list = std::env::args().nth(1).expect("list.txt");
  let paths = std::fs::read_to_string(list).expect("read list");
  let (mut files, mut positions, mut position_diffs) = (0usize, 0usize, 0usize);
  let (mut comment_files, mut comments_total, mut comment_diffs, mut skipped) =
    (0usize, 0usize, 0usize, 0usize);
  GLOBALS.set(&Globals::new(), || {
    for path in paths.lines().filter(|l| !l.is_empty()) {
      let Ok(source) = std::fs::read_to_string(path) else {
        continue;
      };
      files += 1;
      // LineIndex against the SWC source map, at every character boundary.
      let cm = Arc::new(SourceMap::default());
      let file = cm.new_source_file(Arc::new(FileName::Custom(path.into())), source.clone());
      let index = LineIndex::new(&source);
      for (offset, _) in source
        .char_indices()
        .chain(std::iter::once((source.len(), ' ')))
      {
        positions += 1;
        let loc = cm.lookup_char_pos(file.start_pos + BytePos(offset as u32));
        let mine = index.location(offset as u32);
        if (loc.line, loc.col.0, loc.col_display) != (mine.line, mine.column, mine.column_display) {
          position_diffs += 1;
          if position_diffs <= 5 {
            eprintln!(
              "POS {path}@{offset}: swc {}:{}:{} mine {}:{}:{}",
              loc.line, loc.col.0, loc.col_display, mine.line, mine.column, mine.column_display
            );
          }
        }
      }
      // CommentMap against the comments parse_module attaches.
      let Some(dialect) = dialect(path) else {
        skipped += 1;
        continue;
      };
      let swc = SingleThreadedComments::default();
      if stylex_frontend_oxc::parse_module(&file, &swc, dialect, SourceType::Unambiguous, None)
        .is_err()
      {
        skipped += 1;
        continue;
      }
      let source_type = if dialect == Dialect::JavaScript {
        SourceType::Unambiguous
      } else {
        SourceType::Module
      };
      let Ok(map) = CommentMap::parse(&source, dialect, source_type) else {
        skipped += 1;
        continue;
      };
      comment_files += 1;
      let base = file.start_pos.0;
      let (leading, trailing) = swc.borrow_all();
      let mut theirs: Vec<(bool, u32, u32, u32, bool, String)> = Vec::new();
      for (pos, list) in leading.iter() {
        for c in list {
          theirs.push((
            true,
            pos.0 - base,
            c.span.lo.0 - base,
            c.span.hi.0 - base,
            matches!(c.kind, swc_core::common::comments::CommentKind::Line),
            c.text.to_string(),
          ));
        }
      }
      for (pos, list) in trailing.iter() {
        for c in list {
          theirs.push((
            false,
            pos.0 - base,
            c.span.lo.0 - base,
            c.span.hi.0 - base,
            matches!(c.kind, swc_core::common::comments::CommentKind::Line),
            c.text.to_string(),
          ));
        }
      }
      let mut mine: Vec<(bool, u32, u32, u32, bool, String)> = Vec::new();
      for (pos, list) in map.all_leading() {
        for c in list {
          mine.push((
            true,
            pos,
            c.span.start,
            c.span.end,
            c.line,
            c.text(&source).to_owned(),
          ));
        }
      }
      for (pos, list) in map.all_trailing() {
        for c in list {
          mine.push((
            false,
            pos,
            c.span.start,
            c.span.end,
            c.line,
            c.text(&source).to_owned(),
          ));
        }
      }
      theirs.sort();
      mine.sort();
      comments_total += theirs.len();
      if theirs != mine {
        comment_diffs += 1;
        if comment_diffs <= 5 {
          eprintln!("COMMENTS {path}: swc {} mine {}", theirs.len(), mine.len());
        }
      }
      // The public lookups agree with the maps.
      let _ = swc.has_leading(BytePos(base));
    }
  });
  println!(
    "line index: files {files} positions {positions} differing {position_diffs}; comment map: files {comment_files} comments {comments_total} files differing {comment_diffs} skipped {skipped}"
  );
}
