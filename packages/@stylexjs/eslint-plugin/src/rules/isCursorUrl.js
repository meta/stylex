/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import type {
  RuleCheck,
  RuleResponse,
  Variables,
} from '../stylex-valid-styles';
import type { Node, SimpleLiteral } from 'estree';
import parser from 'postcss-value-parser';
import makeVariableCheckingRule from '../utils/makeVariableCheckingRule';

type ValueNode = $ReadOnly<{
  type: string,
  value: string,
  nodes?: $ReadOnlyArray<ValueNode>,
  ...
}>;

function isUrl(node: ValueNode): boolean {
  if (node.type !== 'function' || node.value.toLowerCase() !== 'url') {
    return false;
  }
  const args = node.nodes ?? [];
  if (args.length !== 1) {
    return false;
  }
  const [arg] = args;
  // An unquoted url cannot contain whitespace: `url(a b)` is invalid
  return (
    arg.type === 'string' || (arg.type === 'word' && !/\s/.test(arg.value))
  );
}

function isCSSNumber(node: ValueNode): boolean {
  if (node.type !== 'word') {
    return false;
  }
  const parsed = parser.unit(node.value);
  return parsed !== false && parsed.unit === '';
}

function isCursorImage(nodes: $ReadOnlyArray<ValueNode>): boolean {
  if (nodes.length === 1) {
    return isUrl(nodes[0]);
  }
  return (
    nodes.length === 3 &&
    isUrl(nodes[0]) &&
    isCSSNumber(nodes[1]) &&
    isCSSNumber(nodes[2])
  );
}

// [<url> [<x> <y>]?,]+ <keyword>: the trailing fallback keyword is required
export default function isCursorUrl(keywordRule: RuleCheck): RuleCheck {
  function checkCursor(node: Node, variables?: Variables): RuleResponse {
    if (node.type === 'Literal' && typeof node.value === 'string') {
      const segments: Array<Array<ValueNode>> = [[]];
      for (const valueNode of parser(node.value).nodes) {
        if (valueNode.type === 'div' && valueNode.value === ',') {
          segments.push([]);
        } else if (valueNode.type !== 'space') {
          segments[segments.length - 1].push(valueNode);
        }
      }
      const fallback = segments.pop();
      if (
        segments.length > 0 &&
        segments.every(isCursorImage) &&
        fallback?.length === 1 &&
        fallback[0].type === 'word'
      ) {
        const keyword: SimpleLiteral = {
          type: 'Literal',
          value: fallback[0].value,
        };
        if (keywordRule(keyword, variables) === undefined) {
          return undefined;
        }
      }
    }
    return { message: 'a url() followed by a fallback keyword' };
  }
  return makeVariableCheckingRule(checkCursor);
}
