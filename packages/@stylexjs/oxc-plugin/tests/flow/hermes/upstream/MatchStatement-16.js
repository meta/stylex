// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/MatchStatement-test.js
import * as stylex from '@stylexjs/stylex';
function* final() {
  yield 'end';
}
function* f() {
  let index = 0;
  while (true) {
    match (index) {
      const i if (i < x) => {
        yield i;
      }
      _ => {
        yield* final();
        break;
      }
    }
    index++;
  }
}
const iterable = {[Symbol.iterator]: f};
out = [];
for (const item of iterable) {
  out.push(item);
}
