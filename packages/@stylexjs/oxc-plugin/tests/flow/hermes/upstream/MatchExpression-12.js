// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
const e = match (x) {
  [const a, 1 as const a] => 0,
  _ => 1,
}
