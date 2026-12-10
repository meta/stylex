// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
const e = match (x) {
  'a' => 0,
  888 => 1,
  -999 => 2,
  foo => 3,
  bar.a => 4,
  NaN => 5,
  'b' if (no()) => 6,
  _ if (yes()) => 7,
  _ => 8,
};
