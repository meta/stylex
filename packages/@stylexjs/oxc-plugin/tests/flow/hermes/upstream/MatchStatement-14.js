// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchStatement-test.js
import * as stylex from '@stylexjs/stylex';
match (x) {
  'a' => {
    const a = 0;
    out = a;
  }
  _ => {
    const a = 1;
    out = a;
  }
}
