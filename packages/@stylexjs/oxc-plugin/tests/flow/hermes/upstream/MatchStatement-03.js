// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchStatement-test.js
import * as stylex from '@stylexjs/stylex';
match (x) {
  'a' => {
    out = 0;
  }
  'b' => {
    out = 1;
  }
  'c' if (no()) => {
    out = 2
  }
  'd' if (yes()) => {
    out = 3
  }
  _ => {
    out = 4;
  }
}
