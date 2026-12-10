// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
const e = match (x) {
  'a' | 'b' => match (x) {
    'a' => 0,
    const a => a,
  },
  const a => a,
};
