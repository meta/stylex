// @flow
// facebook/flow 8347447596 packages/flow-parser/__tests__/ComponentDeclaration-test.js
import * as stylex from '@stylexjs/stylex';
function A() {
  component Foo(foo: string, ref: Ref) {}
  return Foo;
}
if (true) {
  component Foo(foo: string, ref: Ref) {}
  callSomething(Foo);
}
