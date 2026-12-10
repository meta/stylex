// @flow
import * as stylex from '@stylexjs/stylex';
import * as React from 'react';
export default component Input(ref: React.RefSetter<HTMLInputElement>, label: string = 'x', ...rest: {+id?: string}) {
  return <input ref={ref} aria-label={label} {...rest} {...stylex.props(styles.a)} />;
}
const styles = stylex.create({a: {color: 'red'}});
