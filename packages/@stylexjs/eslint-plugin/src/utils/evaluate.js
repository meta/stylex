/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import type { Expression, Pattern, Literal } from 'estree';
import type { Variables } from '../stylex-valid-styles';
import type { SourceCode } from 'eslint/eslint-rule';

export default function evaluate(
  node: Expression | Pattern,
  variables?: Variables,
  sourceCode?: SourceCode,
): null | Literal | 'ARG' {
  const visited = new Set<Expression | Pattern>();
  let current = node;
  while (!visited.has(current)) {
    visited.add(current);
    if (
      // $FlowFixMe[invalid-compare]
      current.type === 'TSSatisfiesExpression' ||
      // $FlowFixMe[invalid-compare]
      current.type === 'TSAsExpression'
    ) {
      current = current.expression;
      continue;
    }
    if (current.type === 'Identifier') {
      let existingVar;
      if (sourceCode != null) {
        // Follow each binding in its declaration's scope, including aliases.
        let scope = sourceCode.getScope(current);
        while (!scope.set.has(current.name)) {
          const upper = scope.upper;
          if (upper == null) {
            break;
          }
          scope = upper;
        }
        const variable = scope.set.get(current.name);
        if (variable == null || variable.defs.length !== 1) {
          return null;
        }
        const def = variable.defs[0];
        if (def.type === 'Parameter') {
          return 'ARG';
        }
        if (
          def.node.type !== 'VariableDeclarator' ||
          def.node.id.type !== 'Identifier' ||
          variable.references.some((ref) => ref.isWrite() && !ref.init)
        ) {
          return null;
        }
        existingVar = def.node.init;
      } else {
        existingVar = variables?.get(current.name);
      }
      if (existingVar === 'ARG') {
        return 'ARG';
      }
      if (existingVar != null) {
        current = existingVar;
        continue;
      }
    }
    return current.type === 'Literal' ? current : null;
  }
  return null;
}
