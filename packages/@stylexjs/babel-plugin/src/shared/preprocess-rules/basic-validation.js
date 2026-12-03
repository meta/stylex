/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import * as messages from '../messages';
import { isPlainObject } from '../utils/object-utils';

// `NaN` and `Infinity` are numbers in JS, but they are not valid CSS values.
// They usually come from arithmetic that could not be evaluated as intended,
// e.g. multiplying imported `defineConsts` values, which compile to strings.
function validateNumber(value: number): void {
  if (!Number.isFinite(value)) {
    throw new Error(messages.ILLEGAL_PROP_NUMBER_VALUE);
  }
}

export function validateNamespace(
  namespace: mixed,
  conditions: $ReadOnlyArray<string> = [],
): void {
  if (!isPlainObject(namespace)) {
    throw new Error(messages.ILLEGAL_NAMESPACE_VALUE);
  }
  const ns: { +[string]: mixed } = namespace;
  for (const key in ns) {
    const val = ns[key];
    if (typeof val === 'number') {
      validateNumber(val);
      continue;
    }
    if (val === null || typeof val === 'string') {
      continue;
    }
    if (Array.isArray(val)) {
      for (const v of val) {
        if (typeof v === 'number') {
          validateNumber(v);
          continue;
        }
        if (v === null || typeof v === 'string') {
          continue;
        }
        throw new Error(messages.ILLEGAL_PROP_ARRAY_VALUE);
      }
      continue;
    }
    if (isPlainObject(val)) {
      if (key.startsWith('@') || key.startsWith(':') || key.startsWith('[')) {
        if (conditions.includes(key)) {
          throw new Error(messages.DUPLICATE_CONDITIONAL);
        }
        validateNamespace(val, [...conditions, key]);
      } else {
        validateConditionalStyles(val as $FlowFixMe);
      }
      continue;
    }

    throw new Error(messages.ILLEGAL_PROP_VALUE);
  }
}

type ConditionalStyles = $ReadOnly<{
  [key: string]: string | number | ConditionalStyles,
}>;

function validateConditionalStyles(
  val: ConditionalStyles,
  conditions: $ReadOnlyArray<string> = [],
): void {
  for (const key in val) {
    const v = val[key];
    if (
      !(
        key.startsWith('@') ||
        key.startsWith(':') ||
        key.startsWith('[') ||
        // This is a placeholder for `defineConsts` values that are later inlined
        key.startsWith('var(--') ||
        key === 'default'
      )
    ) {
      throw new Error(messages.INVALID_PSEUDO_OR_AT_RULE);
    }
    if (conditions.includes(key)) {
      throw new Error(messages.DUPLICATE_CONDITIONAL);
    }
    if (typeof v === 'number') {
      validateNumber(v);
      continue;
    }
    // $FlowFixMe[invalid-compare]
    if (v === null || typeof v === 'string') {
      continue;
    }
    if (Array.isArray(v)) {
      for (const vv of v) {
        if (typeof vv === 'number') {
          validateNumber(vv);
          continue;
        }
        // $FlowFixMe[invalid-compare]
        if (vv === null || typeof vv === 'string') {
          continue;
        }
        throw new Error(messages.ILLEGAL_PROP_VALUE);
      }
      continue;
    }
    if (isPlainObject(v)) {
      validateConditionalStyles(v, [...conditions, key]);
      continue;
    }
    throw new Error(messages.ILLEGAL_PROP_VALUE);
  }
}
