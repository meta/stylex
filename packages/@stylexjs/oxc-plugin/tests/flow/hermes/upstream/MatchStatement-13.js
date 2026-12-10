// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchStatement-test.js
import * as stylex from '@stylexjs/stylex';
match (x) {
  [const a] => {
    match (a) {
      foo => {
        out = 0;
      }
      bar.a => {
        out = 1;
      }
      _ => {
        out = 2;
      }
    }
  }
  _ => {
    out = 3;
  }
}
