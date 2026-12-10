// @flow
import * as stylex from '@stylexjs/stylex';
import {useState} from 'react';
export hook useA(x: number = 1): number { const [s] = useState(x); return s; }
hook useB<T>(...args: Array<T>): Array<T> { return args; }
export default hook useC() {}
