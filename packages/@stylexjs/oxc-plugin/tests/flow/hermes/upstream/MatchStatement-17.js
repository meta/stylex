// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchStatement-test.js
import * as stylex from '@stylexjs/stylex';
async function val(v) {
  return v;
}
async function f() {
  match (x) {
    1 => {
      return await val(1);
    }
    2 => {
      return await val(2);
    }
    _ => {
      return 0;
    }
  }
}
out = f();
