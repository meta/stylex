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
  CallExpression,
  Expression,
  Node,
  ObjectExpression,
  Program,
  PrivateIdentifier,
} from 'estree';
/*:: import { Rule } from 'eslint'; */
import evaluate from './utils/evaluate';
import resolveKey from './utils/resolveKey';
import {
  CSSProperties,
  convertToStandardProperties,
} from './reference/cssProperties';
import createImportTracker from './utils/createImportTracker';

const stylexNoNonstandardStyles = {
  meta: {
    type: 'problem',
    hasSuggestions: true,
    fixable: 'code',
    docs: {
      descriptions:
        'Enforce that you create standard CSS values and properties for stylex',
      category: 'Possible Errors',
      recommended: true,
    },
    schema: [
      {
        type: 'object',
        properties: {
          validImports: {
            type: 'array',
            items: {
              oneOf: [
                { type: 'string' },
                {
                  type: 'object',
                  properties: {
                    from: { type: 'string' },
                    as: { type: 'string' },
                  },
                },
              ],
            },
            default: ['stylex', '@stylexjs/stylex'],
          },
        },
      },
    ],
  },
  create(context: Rule.RuleContext): { ... } {
    type Schema = {
      validImports: Array<
        | string
        | {
            from: string,
            as: string,
          },
      >,
    };
    const {
      validImports: importsToLookFor = ['stylex', '@stylexjs/stylex'],
    }: Schema = context.options[0] || {};
    const importTracker = createImportTracker(importsToLookFor);
    const variables = new Map<string, Expression | 'ARG'>();

    function isStylexCreateCallee(node: Node) {
      return (
        (node.type === 'MemberExpression' &&
          node.object.type === 'Identifier' &&
          importTracker.isStylexDefaultImport(node.object.name) &&
          node.property.type === 'Identifier' &&
          node.property.name === 'create') ||
        (node.type === 'Identifier' &&
          importTracker.isStylexNamedImport('create', node.name))
      );
    }

    function isStylexCreateDeclaration(node: Node) {
      return (
        node &&
        node.type === 'CallExpression' &&
        isStylexCreateCallee(node.callee) &&
        node.arguments.length === 1
      );
    }

    function checkStyleProperty(
      style: Node,
      level: number,
      propName: null | string,
      outerIsPseudoElement: boolean,
    ): void {
      if (style.type !== 'Property') {
        return;
      }
      if (style.value.type === 'ObjectExpression') {
        const styleValue: ObjectExpression = style.value;
        if (
          level > 0 &&
          propName == null &&
          !(outerIsPseudoElement && level === 1)
        ) {
          return;
        }
        const key = style.key;
        if (key.type === 'PrivateIdentifier') {
          return;
        }
        const keyName =
          key.type === 'Literal'
            ? key.value
            : key.type === 'Identifier'
              ? !style.computed
                ? key.name
                : resolveKey(key, variables)
              : null;
        if (
          typeof keyName !== 'string' ||
          (key.type !== 'Literal' && key.type !== 'Identifier')
        ) {
          return;
        }
        return styleValue.properties.forEach((prop) => {
          const nestedKeyName =
            propName ??
            (keyName.startsWith('@') ||
            keyName.startsWith(':') ||
            keyName === 'default'
              ? null
              : keyName);
          if (nestedKeyName == null) {
            return undefined;
          }
          return checkStyleProperty(
            prop,
            level + 1,
            nestedKeyName,
            outerIsPseudoElement || keyName.startsWith('::'),
          );
        });
      }
      let styleKey: Expression | PrivateIdentifier = style.key;
      if (styleKey.type === 'PrivateIdentifier') {
        return;
      }
      if (style.computed && styleKey.type !== 'Literal') {
        const val = evaluate(styleKey, variables);
        if (val != null && val !== 'ARG') {
          styleKey = val;
        }
      }
      const key =
        propName ??
        (styleKey.type === 'Identifier' ? styleKey.name : styleKey.value);
      if (typeof key !== 'string') {
        return;
      }

      if (
        CSSProperties[key] == null &&
        key !== 'animationName' &&
        key !== 'positionTryFallbacks'
      ) {
        const replacementKey =
          style.key.type === 'Identifier' &&
          convertToStandardProperties[style.key.name]
            ? convertToStandardProperties[style.key.name]
            : style.key.type === 'Literal' &&
                typeof style.key.value === 'string' &&
                convertToStandardProperties[style.key.value]
              ? convertToStandardProperties[style.key.value]
              : null;

        let originalKey = '';

        if (style.key.type === 'Identifier') {
          originalKey = style.key.name;
        } else if (
          style.key.type === 'Literal' &&
          typeof style.key.value === 'string'
        ) {
          originalKey = style.key.value;
        }
        if (
          replacementKey &&
          (style.key.type === 'Identifier' || style.key.type === 'Literal')
        ) {
          return context.report({
            node: style.key,
            loc: style.key.loc,
            message: `The key "${originalKey}" is not a standard CSS property. Did you mean "${replacementKey}"?`,
            fix: (fixer) => {
              return fixer.replaceText(style.key, replacementKey);
            },
          } as Rule.ReportDescriptor);
        }
        return;
      }
      if (
        (key === 'float' || key === 'clear') &&
        style.value.type === 'Literal' &&
        typeof style.value.value === 'string' &&
        (style.value.value === 'start' || style.value.value === 'end')
      ) {
        const replacement =
          style.value.value === 'start' ? 'inline-start' : 'inline-end';
        return context.report({
          node: style.value,
          loc: style.value.loc,
          message: `The value "${style.value.value}" is not a standard CSS value for "${key}". Did you mean "${replacement}"?`,
          fix: (fixer) => fixer.replaceText(style.value, `'${replacement}'`),
          suggest: [
            {
              desc: `Replace "${style.value.value}" with "${replacement}"?`,
              fix: (fixer) =>
                fixer.replaceText(style.value, `'${replacement}'`),
            },
          ],
        } as Rule.ReportDescriptor);
      }
    }

    return {
      ImportDeclaration: importTracker.ImportDeclaration,
      Program(node: Program) {
        // Keep track of all the top-level local variable declarations
        // This is because stylex allows you to use local constants in your styles
        for (const statement of node.body) {
          if (statement.type !== 'VariableDeclaration') {
            continue;
          }
          for (const decl of statement.declarations) {
            if (decl.id.type === 'Identifier' && decl.init != null) {
              variables.set(decl.id.name, decl.init);
            }
          }
        }
      },
      CallExpression(node: CallExpression) {
        if (!isStylexCreateDeclaration(node)) {
          return;
        }
        const namespaces = node.arguments[0];
        if (namespaces.type !== 'ObjectExpression') {
          return;
        }

        namespaces.properties.forEach((property) => {
          // we only care about properties with object values
          if (property.type !== 'Property') {
            return;
          }

          let styles = property.value;

          if (
            styles.type === 'ArrowFunctionExpression' &&
            (styles.body.type === 'ObjectExpression' ||
              // $FlowFixMe[invalid-compare]
              (styles.body.type === 'TSAsExpression' &&
                // $FlowFixMe[invalid-compare]
                styles.body.expression.type === 'ObjectExpression'))
          ) {
            styles =
              // $FlowFixMe[invalid-compare] TSAsExpression is relevant to the context of typescript
              styles.body.type === 'TSAsExpression'
                ? styles.body.expression
                : styles.body;
          } else if (styles.type !== 'ObjectExpression') {
            return;
          }

          styles.properties.forEach((prop) =>
            checkStyleProperty(prop, 0, null, false),
          );
        });
      },
      'Program:exit'() {
        importTracker.clear();
        variables.clear();
      },
    };
  },
};
export default stylexNoNonstandardStyles as typeof stylexNoNonstandardStyles;
/* eslint-enable object-shorthand */
