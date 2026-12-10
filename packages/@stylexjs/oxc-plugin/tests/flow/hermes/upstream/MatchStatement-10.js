// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchStatement-test.js
import * as stylex from '@stylexjs/stylex';
match (x) {
  'a' => {
    out = 0;
  }
  const a => {
    out = a;
  }
}
