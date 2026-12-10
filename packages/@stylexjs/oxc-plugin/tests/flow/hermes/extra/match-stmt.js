// @flow
import * as stylex from '@stylexjs/stylex';
function f(x: mixed) {
  match (x) {
    1 | 2 => { console.log('a'); }
    {type: 'a', const value} => { console.log(value); }
    [const a, ...const rest] => { console.log(a, rest); }
    _ => {}
  }
  const y = match (x) { 'a' => 1, _ => 2 };
  return y;
}
