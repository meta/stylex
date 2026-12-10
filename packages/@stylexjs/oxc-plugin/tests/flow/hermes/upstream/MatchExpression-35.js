// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
const e = match (x) {
  [1, 2, ...const rest] => rest,
  _ => 1,
};
