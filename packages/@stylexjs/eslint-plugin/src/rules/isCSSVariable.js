/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

'use strict';

import type {
  RuleCheck,
  RuleResponse,
  Variables,
} from '../stylex-valid-styles';
import type { Expression, Pattern } from 'estree';
import evaluate from '../utils/evaluate';
import makeVariableCheckingRule from '../utils/makeVariableCheckingRule';

// A string literal, or a template literal whose expressions all resolve to
// constant strings or numbers.
function resolveString(
  node: Expression | Pattern,
  variables?: Variables,
): null | string {
  if (node.type === 'Literal') {
    return typeof node.value === 'string' ? node.value : null;
  }
  if (node.type !== 'TemplateLiteral') {
    return null;
  }
  let value = node.quasis[0].value.cooked;
  for (let i = 0; i < node.expressions.length; i++) {
    const resolved = evaluate(node.expressions[i], variables);
    const part = resolved != null && resolved !== 'ARG' ? resolved.value : null;
    const next = node.quasis[i + 1].value.cooked;
    if (
      value == null ||
      next == null ||
      (typeof part !== 'string' && typeof part !== 'number')
    ) {
      return null;
    }
    value += String(part) + next;
  }
  return value ?? null;
}

function isCSSVariable(
  node: Expression | Pattern,
  variables?: Variables,
): RuleResponse {
  const val = resolveString(node, variables);
  if (
    val != null &&
    val.startsWith('var(') &&
    val.endsWith(')') &&
    val.substring(4, val.length - 1).match(/--\S/) !== null // too many characters are valid css variables, lets just check for --
  ) {
    return undefined;
  }
  return {
    message: 'a CSS Variable',
  };
}

export default makeVariableCheckingRule(isCSSVariable) as RuleCheck;
