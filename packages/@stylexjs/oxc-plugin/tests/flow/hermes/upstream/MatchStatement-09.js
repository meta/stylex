// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchStatement-test.js
import * as stylex from '@stylexjs/stylex';
match (x) {
  'a' if (yes()) => {
    out = 0;
  }
  _ => {
    out = 1;
  }
}
