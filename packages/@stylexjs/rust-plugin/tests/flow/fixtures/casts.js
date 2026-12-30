// @flow
// `create` under a Flow type cast. hermes-parser keeps `(e: T)` and `e as T` as casts, so Babel
// does not name dev classes after the variable or prune the styles. `as const` is dropped.
import * as stylex from '@stylexjs/stylex';
import type {StaticStyles} from '@stylexjs/stylex';

export const exported = stylex.create({
  body: {display: 'block'},
}) as $ReadOnly<{body: StaticStyles<>}>;

const local = (stylex.create({
  a: {color: 'red'},
  unused: {color: 'blue'},
}): $ReadOnly<{a: StaticStyles<>, unused: StaticStyles<>}>);

const asConst = stylex.create({
  b: {margin: 0},
  unused: {margin: 1},
}) as const;

const parens = ((stylex.create({c: {padding: 2}})): {c: StaticStyles<>});

const red = 'red';
const gray = 'gray';
export const keys = stylex.create({
  [red as string]: {color: 'red'},
  ['blue' as string]: {color: 'blue'},
  [('green': string)]: {color: 'green'},
  [gray as const]: {color: 'gray'},
});

export function Box(): React.Node {
  const inner = stylex.create({d: {opacity: 0.5}}) as {d: StaticStyles<>};
  return (
    <div {...stylex.props(exported.body, local.a, asConst.b, parens.c, inner.d)} />
  );
}

export function Commented(): React.Node {
  return (
    <div {...stylex.props(local.a)} />
  ) as
    // $FlowFixMe[unclear-type]
    any as React.Node;
}
