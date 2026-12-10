// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
const e = match (x) {
  (1 | 2) as a => a,
  [(3 | 4) as const a] => -a,
  _ => 3,
};
