// @flow
import * as React from 'react';
import * as stylex from '@stylexjs/stylex';

// A component with a ref that names a later component with a ref, in a type and in JSX.
// hermes puts the later forwardRef after the earlier one, before the earlier function.
component Outer(ref?: React.RefSetter<HTMLElement>, ...props: React.PropsOf<Inner>) {
  return <Inner ref={ref} {...props} />;
}

component Inner(ref?: React.RefSetter<HTMLElement>, label?: string) {
  return <div ref={ref} {...stylex.props(styles.inner)}>{label}</div>;
}

// The same with exports.
export component First(ref: React.RefSetter<HTMLElement>) {
  return <Second ref={ref} />;
}

export default component Second(ref: React.RefSetter<HTMLElement>) {
  return <Third ref={ref} />;
}

export component Third(ref: React.RefSetter<HTMLElement>) {
  return <span ref={ref} {...stylex.props(styles.third)} />;
}

// A plain statement that names two later components with refs.
const both = [Left, Right];

component Left(ref: React.RefSetter<HTMLElement>) {
  return <i ref={ref} />;
}

component Right(ref: React.RefSetter<HTMLElement>) {
  return <b ref={ref} />;
}

const styles = stylex.create({
  inner: {color: 'red'},
  third: {color: 'blue'},
});
