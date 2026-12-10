/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import type { Identifier } from 'estree';
import type { Variables } from '../stylex-valid-styles';
import type { SourceCode } from 'eslint/eslint-rule';
import evaluate from './evaluate';

export default function resolveKey(
  property: Identifier,
  variables?: Variables,
  sourceCode?: SourceCode,
): ?string {
  const resolved = evaluate(property, variables, sourceCode);
  return resolved != null &&
    resolved !== 'ARG' &&
    typeof resolved.value === 'string'
    ? resolved.value
    : undefined;
}
