use crate::line_index::LineIndex;

#[test]
fn lines_are_one_based_and_end_at_newlines() {
  let index = LineIndex::new("ab\ncd\n\nef");
  assert_eq!(index.line(0), 1);
  assert_eq!(index.line(2), 1);
  assert_eq!(index.line(3), 2);
  assert_eq!(index.line(6), 3);
  assert_eq!(index.line(7), 4);
  assert_eq!(index.line_col(8), (4, 1));
  assert_eq!(index.len(), 4);
}
