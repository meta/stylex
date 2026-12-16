/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

jest.autoMockOff();

import { transformSync } from '@babel/core';
import stylexPlugin from '../src/index';

function transform(source, opts = {}) {
  const { metadata } = transformSync(source, {
    parserOpts: { flow: 'all' },
    babelrc: false,
    plugins: [[stylexPlugin, { ...opts }]],
  });
  return metadata.stylex;
}

function cssForRules(rules) {
  return rules
    .map(([, rule]) => rule.ltr)
    .filter(Boolean)
    .join('\n');
}

const source = `
  import * as stylex from '@stylexjs/stylex';
  export const styles = stylex.create({
    root: {
      blockSize: 10,
      inlineSize: 20,
      marginBlockStart: 5,
      paddingBlockEnd: 6,
      insetBlockStart: 7,
      marginInlineStart: 8,
    },
  });
`;

describe.each(['application-order', 'property-specificity'])(
  'useLogicalProperties (%s)',
  (styleResolution) => {
    test('rewrites block-axis logical properties by default', () => {
      const css = cssForRules(transform(source, { styleResolution }));
      expect(css).toContain('height:10px');
      expect(css).toContain('width:20px');
      expect(css).toContain('margin-top:5px');
      expect(css).toContain('padding-bottom:6px');
      expect(css).toContain('top:7px');
    });

    test('preserves logical properties when enabled', () => {
      const css = cssForRules(
        transform(source, { styleResolution, useLogicalProperties: true }),
      );
      expect(css).toContain('block-size:10px');
      expect(css).toContain('inline-size:20px');
      expect(css).toContain('margin-block-start:5px');
      expect(css).toContain('padding-block-end:6px');
      expect(css).toContain('inset-block-start:7px');
      expect(css).toContain('margin-inline-start:8px');
      expect(css).not.toContain('height:10px');
      expect(css).not.toContain('width:20px');
      expect(css).not.toContain('margin-top:5px');
      expect(css).not.toContain('padding-bottom:6px');
      expect(css).not.toContain('top:7px');
    });
  },
);
