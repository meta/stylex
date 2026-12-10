// @flow
import * as stylex from '@stylexjs/stylex';
export component List<T>(items: $ReadOnlyArray<T>, render: (T) => React.Node, 'data-id' as id: string) renders* Item {
  return items.map(render);
}
