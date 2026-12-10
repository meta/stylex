// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
const e = match (x) {
  {foo: true, ...} => 0,
  {...} => 1,
  _ => 2,
};
