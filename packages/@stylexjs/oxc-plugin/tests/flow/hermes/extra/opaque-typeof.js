// @flow
import * as stylex from '@stylexjs/stylex';
opaque type O = string;
export opaque type P: string = string;
declare opaque type Q;
const x = (1: typeof y);
let y: typeof x = 1;
type K = keyof {a: 1};
type M = {[K in keyof O]: number};
type Cond = O extends string ? 1 : 2;
