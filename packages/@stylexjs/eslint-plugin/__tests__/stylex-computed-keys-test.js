/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

jest.disableAutomock();

const { RuleTester } = require('eslint');
const validStyles = require('../src/stylex-valid-styles').default;
const nonstandardStyles =
  require('../src/stylex-no-nonstandard-styles').default;

const tester = new RuleTester({
  parser: require.resolve('hermes-eslint'),
  parserOptions: { ecmaVersion: 6, sourceType: 'module' },
});
const code = (body) => `import * as stylex from '@stylexjs/stylex'; ${body}`;

tester.run('computed property keys', validStyles, {
  valid: [
    code(
      "const property = 'color'; stylex.create({root: {[property]: 'red'}});",
    ),
    code(`const property = 'color'; const alias = property;
      stylex.create({root: {[alias]: 'red'}});`),
    code(`const property = 'colro'; { const property = 'color';
      stylex.create({root: {[property]: 'red'}}); }`),
    code(`const property = 'color'; const alias = property;
      function build(property) { return stylex.create({root: {[alias]: 'red'}}); }`),
    code(`const property = 'color'; function build() { const alias = property;
      { const property = alias; return stylex.create({root: {[property]: 'red'}}); } }`),
    code(`const property = 'color';
      stylex.create({root: {[property]: {default: 'red', ':hover': 'blue'}}});`),
    code(`const property = 'color'; const condition = ':focus';
      stylex.create({root: {[property]: {
        default: 'red',
        [stylex.when.ancestor(':hover')]: {default: 'blue', [condition]: 'green'},
      }}});`),
    {
      code: code(`const property = ('color' as const) satisfies string;
        stylex.create({root: {[property]: 'red'}});`),
      parser: require.resolve('@typescript-eslint/parser'),
    },
  ],
  invalid: [
    {
      code: code(`const condition = ':focus'; function build(condition) {
        return stylex.create({root: {color: {
          default: 'red',
          [stylex.when.ancestor(':hover')]: {default: 'blue', [condition]: 'green'},
        }}}); }`),
      errors: [{ message: 'Computed key cannot depend on function argument' }],
    },
    {
      code: code(`const property = 'color'; function build(property) {
        return stylex.create({root: {[property]: 'red'}}); }`),
      errors: [{ message: 'Computed key cannot depend on function argument' }],
    },
    {
      code: code(`const property = 'color'; { const property = 'colro';
        stylex.create({root: {[property]: 'red'}}); }`),
      errors: [{ message: 'This is not a key that is allowed by stylex' }],
    },
    {
      code: code(`let property = 'color'; property = 'width';
        stylex.create({root: {[property]: 'red'}});`),
      errors: [{ message: 'Computed key cannot be resolved.' }],
    },
    {
      code: code(`const property = alias; const alias = property;
        stylex.create({root: {[property]: 'red'}});`),
      errors: [{ message: 'Computed key cannot be resolved.' }],
    },
    {
      code: code(`const property = alias; const alias = property;
        stylex.create({root: {[property]: {default: 'red'}}});`),
      errors: [{ message: 'Keys must be strings' }],
    },
    {
      code: code(`const property = getProperty();
        stylex.create({root: {[property]: 'red'}});`),
      errors: [{ message: 'Computed key cannot be resolved.' }],
    },
  ],
});

tester.run('computed nonstandard property keys', nonstandardStyles, {
  valid: [
    code(`const property = 'float'; function build(property) {
      return stylex.create({root: {[property]: 'start'}}); }`),
    code(`const property = alias; const alias = property;
      stylex.create({root: {[property]: {default: 'start'}}});`),
  ],
  invalid: [
    {
      code: code(`const property = 'float';
        stylex.create({root: {[property]: {default: 'start'}}});`),
      output: code(`const property = 'float';
        stylex.create({root: {[property]: {default: 'inline-start'}}});`),
      errors: [
        {
          message: /inline-start/,
          suggestions: [
            {
              desc: 'Replace "start" with "inline-start"?',
              output: code(`const property = 'float';
        stylex.create({root: {[property]: {default: 'inline-start'}}});`),
            },
          ],
        },
      ],
    },
    {
      code: code(
        "const property = 'float'; stylex.create({root: {[property]: 'start'}});",
      ),
      output: code(
        "const property = 'float'; stylex.create({root: {[property]: 'inline-start'}});",
      ),
      errors: [
        {
          message: /inline-start/,
          suggestions: [
            {
              desc: 'Replace "start" with "inline-start"?',
              output: code(
                "const property = 'float'; stylex.create({root: {[property]: 'inline-start'}});",
              ),
            },
          ],
        },
      ],
    },
  ],
});
