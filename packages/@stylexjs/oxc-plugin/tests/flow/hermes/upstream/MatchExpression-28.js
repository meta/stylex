// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
const e = match (x) {
  'a' => 0,
  888 => 1,
  -999 => 2,
  foo => 3,
  bar.a => 4,
  'b' if (no()) => 5,
  const foo if (yes(foo)) => 6,
  const bar => bar,
};
