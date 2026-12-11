/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

jest.autoMockOff();

import { transformSync } from '@babel/core';
import flow from '@babel/plugin-syntax-flow';
import jsx from '@babel/plugin-syntax-jsx';
import path from 'node:path';
import stylexPlugin from '../../index';
import StateManager from '../state-manager';

function transform(source, opts = {}) {
  const result = transformSync(source, {
    babelrc: false,
    filename: opts.filename ?? 'FooBar.react.js',
    parserOpts: {
      flow: 'all',
      sourceType: 'module',
    },
    plugins: [
      flow,
      jsx,
      [
        stylexPlugin,
        {
          debug: true,
          dev: true,
          enableDevClassNames: false,
          runtimeInjection: true,
          ...opts,
        },
      ],
    ],
  });
  return result?.code ?? '';
}

describe('addSourceMapData Windows path normalization', () => {
  afterEach(() => {
    jest.restoreAllMocks();
  });

  test('normalizes Windows backslash separators from package-relative paths', () => {
    jest
      .spyOn(StateManager.prototype, 'getPackageNameAndPath')
      .mockImplementation((filepath) => {
        if (filepath === process.cwd()) {
          return ['root-app', '/workspace'];
        }
        return ['testbench', 'C:\\workspace\\testbench'];
      });
    jest.spyOn(path, 'relative').mockReturnValue('src\\Button.tsx');

    const output = transform(
      `
        import stylex from 'stylex';
        const styles = stylex.create({
          button: {
            color: 'red',
          },
        });
        function Button() {
          return <button {...stylex.props(styles.button)}>Click</button>;
        }
      `,
      {
        filename: 'C:\\workspace\\testbench\\src\\Button.tsx',
      },
    );

    expect(output).toContain('data-style-src="testbench:src/Button.tsx:4"');
    expect(output).not.toContain('\\\\');
  });

  test('normalizes Windows backslash separators from commonJS rootDir relative paths', () => {
    jest
      .spyOn(StateManager.prototype, 'getPackageNameAndPath')
      .mockReturnValue(null);
    jest.spyOn(path, 'relative').mockReturnValue('src\\Button.tsx');

    const output = transform(
      `
        import stylex from 'stylex';
        const styles = stylex.create({
          button: {
            color: 'red',
          },
        });
        function Button() {
          return <button {...stylex.props(styles.button)}>Click</button>;
        }
      `,
      {
        filename: 'C:\\workspace\\testbench\\src\\Button.tsx',
        unstable_moduleResolution: {
          rootDir: 'C:\\workspace\\testbench',
          type: 'commonJS',
        },
      },
    );

    expect(output).toContain('data-style-src="src/Button.tsx:4"');
    expect(output).not.toContain('\\\\');
  });

  test('normalizes Windows node_modules paths to POSIX slashes', () => {
    jest
      .spyOn(StateManager.prototype, 'getPackageNameAndPath')
      .mockReturnValue(null);

    const output = transform(
      `
        import stylex from 'stylex';
        const styles = stylex.create({
          button: {
            color: 'red',
          },
        });
        function Button() {
          return <button {...stylex.props(styles.button)}>Click</button>;
        }
      `,
      {
        filename: 'C:\\repo\\node_modules\\testbench\\src\\Button.tsx',
      },
    );

    expect(output).toContain('data-style-src="testbench:src/Button.tsx:4"');
    expect(output).not.toContain('\\\\');
  });

  test('wraps JSX attribute string values containing backslashes in a JSXExpressionContainer', () => {
    const output = transform(
      `
        import stylex from 'stylex';
        const styles = stylex.create({
          button: {
            color: 'red',
          },
        });
        function Button() {
          return <button {...stylex.props(styles.button)}>Click</button>;
        }
      `,
      {
        debugFilePath: () => 'testbench:src\\Button.tsx',
        filename: '/repo/src/Button.tsx',
      },
    );

    expect(output).toContain(
      'data-style-src={"testbench:src\\\\Button.tsx:4"}',
    );
    expect(output).not.toContain(
      'data-style-src="testbench:src\\\\Button.tsx:4"',
    );
  });
});
