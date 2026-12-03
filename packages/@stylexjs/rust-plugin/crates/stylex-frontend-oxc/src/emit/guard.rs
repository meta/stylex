//! The statement-boundary guard (`source_guided.rs` in the root crate,
//! `AsiGuard` and `terminate_before_risky_starts`): an edit that makes a
//! statement start with `(`, `[`, a template, a regex or a sign would
//! continue the statement before it when that one has no semicolon, so a
//! `;` goes after the nearest surviving statement before it.

use std::ops::Range;

use super::plan::is_trivia;
use super::{List, TextEdit, statement_range};

/// Whether new text starting a statement could continue the statement
/// before it.
pub fn starts_risky(text: &str) -> bool {
  let text = text.trim_start();
  matches!(text.chars().next(), Some('(' | '[' | '`' | '/'))
    || text.starts_with('+') && !text.starts_with("++")
    || text.starts_with('-') && !text.starts_with("--")
}

/// Adds the `;` edits. Returns whether some boundary could not be decided
/// (a predecessor rewritten whole), which leaves it to the output check.
pub(crate) fn terminate_before_risky_starts(
  source: &str,
  comments: &[Range<usize>],
  program: &oxc_ast::ast::Program<'_>,
  edits: &mut Vec<TextEdit>,
) -> bool {
  let texts: rustc_hash::FxHashMap<usize, &str> = edits
    .iter()
    .filter(|e| e.end > e.start && starts_risky(&e.new_text))
    .map(|e| (e.start, e.new_text.as_str()))
    .collect();
  if texts.is_empty() {
    return false;
  }
  // The lists with an item starting where risky text starts.
  let mut starts: Vec<usize> = texts.keys().copied().collect();
  starts.sort_unstable();
  let lists: &[List] = &super::lists(program, &starts);
  let mut sorted: Vec<&TextEdit> = edits.iter().filter(|e| e.end > e.start).collect();
  sorted.sort_by_key(|e| (e.start, std::cmp::Reverse(e.end)));
  let covering = |range: &Range<usize>| -> Option<&TextEdit> {
    let index = sorted.partition_point(|e| e.start <= range.start);
    sorted[..index]
      .iter()
      .rev()
      .find(|e| e.start <= range.start && range.end <= e.end)
      .copied()
  };
  let mut terminators = Vec::new();
  let mut unchecked = false;
  for list in lists {
    for next in 1..list.items.len() {
      let start = list.items[next].span.start as usize;
      let Some(text) = texts.get(&start) else {
        continue;
      };
      let mut previous = next;
      while previous > 0 {
        previous -= 1;
        let limit = list.items[previous + 1].span.start as usize;
        let Ok(range) = statement_range(source, comments, list.items[previous], limit) else {
          unchecked = true;
          break;
        };
        match covering(&range) {
          // Removed (comments may stay): look further back.
          Some(edit) if is_trivia(&edit.new_text) => continue,
          Some(_) => {
            unchecked = true;
            break;
          },
          None => {
            if !source[range.clone()].trim_end().ends_with(';')
              && list.items[previous].expression_ending
              && starts_risky(text)
            {
              terminators.push(range.end);
            }
            break;
          },
        }
      }
    }
  }
  let existing: rustc_hash::FxHashSet<usize> = edits
    .iter()
    .filter(|e| e.start == e.end && e.new_text == ";")
    .map(|e| e.start)
    .collect();
  terminators.sort_unstable();
  terminators.dedup();
  for position in terminators {
    if !existing.contains(&position) {
      edits.push(TextEdit {
        start: position,
        end: position,
        new_text: ";".into(),
      });
    }
  }
  unchecked
}
