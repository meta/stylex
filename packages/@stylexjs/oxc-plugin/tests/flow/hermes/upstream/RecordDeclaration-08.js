// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/RecordDeclaration-test.js
import * as stylex from '@stylexjs/stylex';
record R<T> implements Iface {
  a: number,
  b: number = Math.PI * 2,
  c: string,

  static s: boolean = true,

  f() {
    return [this.a, this.b, this.c];
  }

  static g() {
    return R.s;
  }
}
