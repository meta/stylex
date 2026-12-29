/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

const { Linter } = require('eslint');
const { configs, rules } = require('../src/index');

const lint = (code, ...overrides) =>
  new Linter({ configType: 'flat' }).verify(code, [
    configs.recommended,
    ...overrides,
  ]);

const invalidStyles = `
  import * as stylex from '@stylexjs/stylex';
  export const styles = stylex.create({
    main: { colr: 'red' },
  });
`;

const unsortedStyles = `
  import * as stylex from '@stylexjs/stylex';
  export const styles = stylex.create({
    main: { display: 'flex', alignItems: 'center' },
  });
`;

describe('recommended config', () => {
  test('only enables rules that the plugin exports', () => {
    const names = Object.keys(configs.recommended.rules).map((name) =>
      name.replace('@stylexjs/', ''),
    );
    expect(Object.keys(rules)).toEqual(expect.arrayContaining(names));
  });

  test('reports invalid styles as errors', () => {
    expect(lint(invalidStyles)).toEqual([
      expect.objectContaining({
        ruleId: '@stylexjs/valid-styles',
        severity: 2,
      }),
    ]);
  });

  test('reports unsorted keys as warnings', () => {
    expect(lint(unsortedStyles)).toEqual([
      expect.objectContaining({ ruleId: '@stylexjs/sort-keys', severity: 1 }),
    ]);
  });

  test('lets a later config override a rule', () => {
    expect(
      lint(unsortedStyles, { rules: { '@stylexjs/sort-keys': 'off' } }),
    ).toEqual([]);
  });
});
