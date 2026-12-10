// @flow
import * as stylex from '@stylexjs/stylex';
component A() { const x = (y: number) => y; return x(1); }
export component B() renders A { return <A />; }
const C = (component D() { return null; });
