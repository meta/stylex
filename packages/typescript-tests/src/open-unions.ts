/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 *
 */

import * as stylex from '@stylexjs/stylex';
import type {
  CSSProperties,
  StaticStyles,
  StyleXStyles,
  StyleXVar,
} from '@stylexjs/stylex';

/* eslint-disable no-unused-vars */

/**
 * `(string & {})` OPEN UNIONS
 *
 * `StyleXCSSTypes.d.ts` uses `(string & {})` instead of a bare `string` so that
 * literal members survive in the union (and keep their editor autocomplete)
 * while arbitrary strings are still accepted. Flow cannot express this, so
 * `gen-types` replaces `string` when it translates the Flow types.
 */

// Arbitrary strings are still accepted -- the union is genuinely open.
const arbitrary: CSSProperties = {
  appearance: 'some-future-value',
  filter: 'blur(2px) saturate(1.5)',
  color: 'oklch(0.7 0.1 200)',
  height: 'calc(100% - 10px)',
};

// `var()` references are accepted on open properties.
const vars: CSSProperties = {
  color: 'var(--my-color)',
  filter: 'var(--my-filter)',
};

// `null` remains assignable. This is significant in StyleX: `null` is how a
// property is unset, e.g. in a conditional style. `{}` in TypeScript excludes
// `null`, so this asserts that the `string & {}` intersection did not leak into
// the `null` member of the `all` type.
const nulls: CSSProperties = {
  appearance: null,
  color: null,
  filter: null,
  height: null,
  display: null,
};

// The global keywords from `all` survive alongside `(string & {})`.
const globals: CSSProperties = {
  color: 'inherit',
  height: 'initial',
  filter: 'unset',
};

// Literal members are preserved rather than being absorbed by `string`.
// NOTE: do not use `NonNullable` to strip `null` here -- it is defined as
// `T & {}` in TypeScript >=4.9, and that intersection distributes over the
// union and flattens `'textfield' | (string & {})` back down to `string`,
// which would make this assertion fail.
type Strip<T> = T extends null | undefined ? never : T;
type Appearance = Strip<CSSProperties['appearance']>;
const literalsSurvive: Extract<Appearance, 'textfield'> = 'textfield';

// ...and a typo is not one of the literals.
// @ts-expect-error - 'textfeild' is a typo, not a member of the union.
const typoRejected: Extract<Appearance, 'textfeild'> = 'textfeild';

// Unions with numbers keep their literals too.
type FontWeight = Strip<CSSProperties['fontWeight']>;
const boldSurvives: Extract<FontWeight, 'bold'> = 'bold';
const numericWeight: FontWeight = 700;
const customWeight: FontWeight = 'var(--weight)';

// `color` is only `string` in the Flow types. It keeps the global keywords.
type Color = Strip<CSSProperties['color']>;
const inheritSurvives: Extract<Color, 'inherit'> = 'inherit';

// Values of another type are still rejected.
// @ts-expect-error - Numbers are not valid colors.
const invalidColor: CSSProperties = { color: 123 };

// A bare `string` type is NOT assignable to a *closed* union, proving the
// distinction between open and closed properties is still enforced.
declare const someString: string;
// @ts-expect-error - `backfaceVisibility` is a closed union.
const closedStillClosed: CSSProperties = { backfaceVisibility: someString };

// `null` unsetting inside a real `stylex.create` call with conditions.
const styles = stylex.create({
  conditional: (isActive: boolean) => ({
    color: isActive ? 'red' : null,
    appearance: isActive ? 'none' : null,
  }),
});

// Styles typed with `CSSProperties` can be passed on as plain strings.
declare const colorStyles: StyleXStyles<Pick<CSSProperties, 'color'>>;
const stringStyles: StyleXStyles<{ color?: string | null }> = colorStyles;
declare const staticColorStyles: StaticStyles<Pick<CSSProperties, 'color'>>;
const staticStringStyles: StaticStyles<{ color?: string | null }> =
  staticColorStyles;

// A plain `string` variable is accepted too, not only literals.
const plainString: CSSProperties = { color: someString, height: someString };

// Styles that use a variable match props typed with it.
const colorVars = stylex.defineVars({ color: 'red' });
const varStyles = stylex.create({ root: { color: colorVars.color } });
const varProp: StyleXStyles<{ color: StyleXVar<string> }> = varStyles.root;
const staticVarProp: StaticStyles<{ color: typeof colorVars.color }> =
  varStyles.root;

// Style functions keep literal types, like static styles do.
const functions = stylex.create({
  red: (width: number) => ({ color: 'red', width }),
  green: (width: number) => ({ color: 'green', width }),
});
type RedOrBlue = StyleXStyles<{ color: 'red' | 'blue'; width: number }>;
const red: RedOrBlue = functions.red(1);
// @ts-expect-error - 'green' is not accepted.
const green: RedOrBlue = functions.green(1);
// Different values can be assigned to the same variable with `StyleXStyles`.
let either: StyleXStyles = functions.red(1);
either = functions.green(1);

// The inferred types can be written to a declaration file.
export const colorStyle = stylex.create({
  root: (color: CSSProperties['color']) => ({ color: color ?? null }),
});
export const closedStyle = stylex.create({
  root: (visibility: CSSProperties['backfaceVisibility']) => ({
    backfaceVisibility: visibility ?? null,
  }),
});

// Declaration files built with `moduleResolution: 'node10'` use this path.
export type { CSSProperties as CJSCSSProperties } from '@stylexjs/stylex/lib/cjs/types/StyleXCSSTypes';
