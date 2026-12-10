// @flow
import * as stylex from '@stylexjs/stylex';
const styles = stylex.create({a: {color: 'red'}, b: {color: 'blue'}});
export function g(k: 'a' | 'b'): mixed { return stylex.props(match (k) { 'a' => styles.a, 'b' => styles.b }); }
