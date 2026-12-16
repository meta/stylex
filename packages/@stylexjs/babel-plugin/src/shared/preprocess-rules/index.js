/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import type { StyleXOptions, TStyleValue } from '../common-types';

import applicationOrder from './application-order';
import legacyExpandShorthands from './legacy-expand-shorthands';
import propertySpecificity from './property-specificity';

// Logical properties that the shorthand expansion would otherwise rewrite to
// physical properties (width/height, top/bottom, ...). Keep them as written
// when the caller opts into logical properties, so vertical writing modes see
// the block and inline axes they declare.
const logicalPropertiesWithPhysicalAliases: $ReadOnlySet<string> = new Set([
  'blockSize',
  'inlineSize',
  'minBlockSize',
  'minInlineSize',
  'maxBlockSize',
  'maxInlineSize',
  'borderBlockStartColor',
  'borderBlockEndColor',
  'borderBlockStartStyle',
  'borderBlockEndStyle',
  'borderBlockStartWidth',
  'borderBlockEndWidth',
  'containIntrinsicBlockSize',
  'containIntrinsicInlineSize',
  'marginBlockStart',
  'marginBlockEnd',
  'overflowBlock',
  'overflowInline',
  'paddingBlockStart',
  'paddingBlockEnd',
  'scrollMarginBlockStart',
  'scrollMarginBlockEnd',
  'insetBlockStart',
  'insetBlockEnd',
]);

const expansions = {
  'application-order': applicationOrder,
  'property-specificity': propertySpecificity,
  'legacy-expand-shorthands': legacyExpandShorthands,
};

export function getExpandedKeys(
  options: StyleXOptions,
): $ReadOnlyArray<string> {
  return Object.keys(
    expansions[options.styleResolution ?? 'application-order'],
  );
}

export default function flatMapExpandedShorthands(
  objEntry: $ReadOnly<[string, TStyleValue]>,
  options: $ReadOnly<{
    styleResolution: StyleXOptions['styleResolution'],
    propertyValidationMode?: StyleXOptions['propertyValidationMode'],
    useLogicalProperties?: StyleXOptions['useLogicalProperties'],
    ...
  }>,
): $ReadOnlyArray<[string, TStyleValue]> {
  // eslint-disable-next-line prefer-const
  let [key, value] = objEntry;
  if (key.startsWith('var(') && key.endsWith(')')) {
    key = key.slice(4, -1);
  }
  if (
    options.useLogicalProperties &&
    logicalPropertiesWithPhysicalAliases.has(key)
  ) {
    return [[key, value]];
  }
  const expansion: (
    string | number | null,
  ) => $ReadOnlyArray<[string, TStyleValue]> =
    expansions[options.styleResolution ?? 'application-order'][key];
  // $FlowFixMe[constant-condition] - expansion is a function
  if (expansion) {
    if (Array.isArray(value)) {
      throw new Error(
        'Cannot use fallbacks for shorthands. Use the expansion instead.',
      );
    }
    try {
      return expansion(value);
    } catch (error) {
      const validationMode = options.propertyValidationMode ?? 'silent';
      if (validationMode === 'throw') {
        throw error;
      } else if (validationMode === 'warn') {
        console.warn(`[stylex] ${error.message}`);
        return [];
      } else {
        // silent mode - skip the property without any output
        return [];
      }
    }
  }
  return [[key, value]];
}
