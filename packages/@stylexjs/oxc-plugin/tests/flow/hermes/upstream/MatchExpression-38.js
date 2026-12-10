// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchExpression-test.js
import * as stylex from '@stylexjs/stylex';
const e = match (x) {
  {foo: undefined} => true,
  {bar: undefined as const a} => true,
  {baz: 0 | undefined} => true,
  _ => false,
};
