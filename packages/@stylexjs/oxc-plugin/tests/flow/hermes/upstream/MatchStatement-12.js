// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchStatement-test.js
import * as stylex from '@stylexjs/stylex';
match (x) {
  [const a] => {
    out = a;
  }
  {const b} => {
    out = b;
  }
  const a if (no()) => {
    out = a;
  }
  _ => {
    out = 3;
  }
}
