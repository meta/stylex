// @flow
import * as stylex from '@stylexjs/stylex';
record R {a: number, b: string = 'x'}
export record S<T> {v: T, static make(): S<number> { return S {v: 1}; }}
const r = R {a: 1};
const r2 = R {...r, a: 2};
