// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchStatement-test.js
import * as stylex from '@stylexjs/stylex';
function f(x) {
  match (x) {
    [const x] => {
      out = x;
    }
    const x => {
      out = x;
    }
  }
}
f(x);
