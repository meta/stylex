// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/RecordDeclaration-test.js
import * as stylex from '@stylexjs/stylex';
record R {
  foo: number,

  equals(other) {
    return this.foo === other.foo;
  }
}
