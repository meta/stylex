// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
const e = match (x) {
  {a: 'a', b: 'b'} => 0,
  {c: _, d: _} => 1,
  {999: 999, 's': 's'} => 2,
  {} => 3,
  _ => 4,
};
