// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
function f(x) {
  return match (x) {
    [const x] => x,
    const x => x,
  };
}
const e = f(x);
