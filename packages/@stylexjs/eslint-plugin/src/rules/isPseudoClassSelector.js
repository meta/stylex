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
import type { Node } from 'estree';
import makeVariableCheckingRule from '../utils/makeVariableCheckingRule';

const SIMPLE_PSEUDO_CLASSES: $ReadOnlySet<string> = new Set([
  ':first-child',
  ':last-child',
  ':only-child',
  ':empty',
  ':hover',
  ':focus',
  ':focus-visible',
  ':focus-within',
  ':active',
  ':visited',
  ':disabled',
]);

const NTH_PSEUDO_CLASSES: $ReadOnlySet<string> = new Set([
  ':nth-child',
  ':nth-of-type',
]);

const SELECTOR_PSEUDO_CLASSES: $ReadOnlySet<string> = new Set([
  ':not',
  ':is',
  ':where',
]);

function findCloseParen(input: string, openIndex: number): number {
  let depth = 1;
  for (let i = openIndex + 1; i < input.length; i++) {
    const ch = input[i];
    if (ch === '(') {
      depth++;
    } else if (ch === ')') {
      depth--;
      if (depth === 0) {
        return i;
      }
    }
  }
  return -1;
}

function isValidPseudoClassSelector(selector: string): boolean {
  if (!selector.startsWith(':')) {
    return false;
  }

  let rest = selector;
  while (rest.length > 0) {
    const match = /^:([a-z-]+)(\()?/.exec(rest);
    if (match == null) {
      return false;
    }

    const name = `:${match[1]}`;
    if (match[2] === '(') {
      const closeIndex = findCloseParen(rest, name.length);
      if (closeIndex === -1) {
        return false;
      }
      const arg = rest.slice(name.length + 1, closeIndex).trim();
      if (arg.length === 0) {
        return false;
      }
      if (SELECTOR_PSEUDO_CLASSES.has(name)) {
        if (!isValidPseudoClassSelector(arg)) {
          return false;
        }
      } else if (!NTH_PSEUDO_CLASSES.has(name)) {
        return false;
      }
      rest = rest.slice(closeIndex + 1);
    } else {
      if (!SIMPLE_PSEUDO_CLASSES.has(name) && !NTH_PSEUDO_CLASSES.has(name)) {
        return false;
      }
      rest = rest.slice(name.length);
    }
  }

  return true;
}

const isPseudoClassSelector: RuleCheck = makeVariableCheckingRule(
  (node: Node, _vars?: Variables): RuleResponse => {
    if (
      node.type === 'Literal' &&
      typeof node.value === 'string' &&
      isValidPseudoClassSelector(node.value)
    ) {
      return undefined;
    }
    return { message: 'a valid pseudo-class selector' };
  },
);

export default isPseudoClassSelector;
