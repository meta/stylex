// @flow
// A raw `>` or `}` in JSX text, which Babel 7 and hermes-parser read as text.
import * as React from 'react';
import * as stylex from '@stylexjs/stylex';

export function Crumbs(props: {items: Array<string>}): React.Node {
  return (
    <nav {...stylex.props(styles.nav)}>
      Home > Settings > {props.items.join(' > ')}
      <span {...stylex.props(styles.sep)}>}</span>
      a -> b >= c }} :)
    </nav>
  );
}

export component Arrow(label: string) {
  return <b {...stylex.props(styles.sep)}>{label} ></b>;
}

const styles = stylex.create({
  nav: {display: 'flex', gap: 4},
  sep: {color: 'gray'},
});
