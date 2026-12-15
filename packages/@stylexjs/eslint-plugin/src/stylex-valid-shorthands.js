/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

'use strict';

import type { CallExpression, Node, Property, ObjectExpression } from 'estree';
import {
  createBlockInlineTransformer,
  createSpecificTransformer,
  createDirectionalTransformer,
} from './utils/splitShorthands.js';
import { CANNOT_FIX, isSingleToken } from './utils/splitShorthands.js';
import getSourceCode from './utils/getSourceCode';
import getNodeIndentation from './utils/getNodeIndentation';
import createImportTracker from './utils/createImportTracker';
/*:: import { Rule } from 'eslint'; */

const legacyNameMapping: $ReadOnly<{ [key: string]: ?string }> = {
  marginStart: 'marginInlineStart',
  marginEnd: 'marginInlineEnd',
  marginHorizontal: 'marginInline',
  marginVertical: 'marginBlock',
  paddingStart: 'paddingInlineStart',
  paddingEnd: 'paddingInlineEnd',
  paddingHorizontal: 'paddingInline',
  paddingVertical: 'paddingBlock',
  gridColumnGap: 'columnGap',
  gridRowGap: 'rowGap',
  borderStart: 'borderInlineStart',
  borderEnd: 'borderInlineEnd',
};

const shorthandAliases: $ReadOnly<{
  [string]: ?ReturnType<typeof createSpecificTransformer>,
}> = {
  background: createSpecificTransformer('background'),
  font: createSpecificTransformer('font'),
  borderColor: createSpecificTransformer('border-color'),
  borderWidth: createSpecificTransformer('border-width'),
  borderStyle: createSpecificTransformer('border-style'),
  borderTop: createSpecificTransformer('border-top'),
  borderRight: createSpecificTransformer('border-right'),
  borderBottom: createSpecificTransformer('border-bottom'),
  border: createSpecificTransformer('border'),
  borderLeft: createSpecificTransformer('border-left'),
  borderRadius: createSpecificTransformer('border-radius'),
  cornerShape: createSpecificTransformer('corner-shape'),
  gridArea: createSpecificTransformer('grid-area'),
  gridColumn: createSpecificTransformer('grid-column'),
  gridRow: createSpecificTransformer('grid-row'),
  gridTemplate: createSpecificTransformer('grid-template'),
  outline: createSpecificTransformer('outline'),
  animation: createSpecificTransformer('animation'),
  flex: createSpecificTransformer('flex'),
  gap: createSpecificTransformer('gap'),
  gridGap: createSpecificTransformer('gap'),
  margin: createDirectionalTransformer('margin', 'Block', 'Inline'),
  padding: createDirectionalTransformer('padding', 'Block', 'Inline'),
  marginBlock: createBlockInlineTransformer('margin', 'Block'),
  marginInline: createBlockInlineTransformer('margin', 'Inline'),
  paddingBlock: createBlockInlineTransformer('padding', 'Block'),
  paddingInline: createBlockInlineTransformer('padding', 'Inline'),
};

// Ignores keys inherited from Object.prototype, such as `constructor`.
function own<T>(map: $ReadOnly<{ [string]: ?T }>, key: string): ?T {
  return Object.prototype.hasOwnProperty.call(map, key) ? map[key] : null;
}

const stylexValidShorthands = {
  meta: {
    type: 'error',
    docs: {
      description:
        'Require shorthand properties to be split into individual properties',
      recommended: false,
      url: 'https://github.com/facebook/stylex/tree/main/packages/@stylexjs/eslint-plugin',
    },
    fixable: 'code',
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
          allowImportant: {
            type: 'boolean',
            default: false,
          },
          preferInline: {
            type: 'boolean',
            default: false,
          },
        },
        additionalProperties: false,
      },
    ],
  },
  create(context: Rule.RuleContext): { ... } {
    const options = context.options[0] || {};
    const { validImports: importsToLookFor = ['stylex', '@stylexjs/stylex'] } =
      options;
    const allowImportant = options.allowImportant || false;
    const preferInline = options.preferInline || false;

    const importTracker = createImportTracker(importsToLookFor);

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

    function getKeyName(property: Property): ?string {
      if (property.computed) {
        // can't resolve computed keys
        return null;
      }
      if (property.key.type === 'Identifier') {
        return property.key.name;
      }
      if (
        property.key.type === 'Literal' &&
        typeof property.key.value === 'string'
      ) {
        return property.key.value;
      }
      return null;
    }

    function reportLegacyName(property: Property, key: string) {
      const replacement = own(legacyNameMapping, key);
      if (replacement != null) {
        context.report({
          node: property,
          message: `Use "${replacement}" instead of legacy formats like "${key}" to adhere to logical property naming.`,
          fix: (fixer) => fixer.replaceText(property.key, replacement),
        });
      }
    }

    // `propName` is set inside a property's conditional value, where the keys
    // are conditions rather than properties.
    function validateObject(obj: ObjectExpression, propName: ?string) {
      for (const prop of obj.properties) {
        if (prop.type === 'SpreadElement') {
          continue;
        }
        if (prop.value.type !== 'ObjectExpression') {
          validateProperty(prop, propName);
          continue;
        }
        const key = getKeyName(prop);
        if (propName == null && key != null && !/^[:@[]/.test(key)) {
          reportLegacyName(prop, key);
          validateObject(prop.value, key);
        } else {
          validateObject(prop.value, propName);
        }
      }
    }

    function validateProperty(property: Property, propName: ?string) {
      const key = propName ?? getKeyName(property);
      if (key == null) {
        return;
      }
      if (propName == null) {
        reportLegacyName(property, key);
      }

      const shorthandAliasesForKey = own(shorthandAliases, key);

      if (
        typeof key !== 'string' ||
        property.value.value === null ||
        shorthandAliasesForKey == null
      ) {
        return;
      }

      const v = property.value.value;
      if (typeof v !== 'string' && typeof v !== 'number') {
        return;
      }

      if ((key === 'flex' || key === 'gridArea') && isSingleToken(String(v))) {
        return;
      }

      const newValues = shorthandAliasesForKey(v, allowImportant, preferInline);

      const isUnfixableError =
        newValues.length === 1 && newValues[0]?.[1] === CANNOT_FIX;

      if (
        !newValues ||
        (newValues.length === 1 &&
          newValues[0][0] === key &&
          (newValues[0][1] === property.value.value ||
            newValues[0][1] === property.value?.value?.toString() ||
            newValues[0][1] === parseInt(property.value?.value, 10)) &&
          !isUnfixableError)
      ) {
        return;
      }

      if (
        key === 'gap' &&
        newValues.length === 2 &&
        newValues.every(
          ([, val]) =>
            val === property.value.value ||
            val === Number(property.value.value),
        )
      ) {
        return;
      }

      context.report({
        node: property,
        message: `Property shorthands using multiple values like "${key}: ${String(property.value.value)}" are not supported in StyleX. Separate into individual properties.`,
        data: {
          property: key,
        },
        // A conditional value can't be split in place.
        fix:
          !isUnfixableError && propName == null
            ? (fixer) => {
                const sourceCode = getSourceCode(context);

                const startNodeIndentation = getNodeIndentation(
                  sourceCode,
                  property,
                );
                const newLineAndIndent = `\n${startNodeIndentation}`;

                const newPropertiesText = newValues
                  .map(
                    ([key, value], index) =>
                      `${index > 0 ? newLineAndIndent : ''}${key as $FlowFixMe}: ${typeof value === 'string' ? `'${value}'` : value}`,
                  )
                  .join(',');

                return fixer.replaceText(property, newPropertiesText);
              }
            : null,
      });
    }

    return {
      ImportDeclaration: importTracker.ImportDeclaration,
      CallExpression(
        node: $ReadOnly<{ ...CallExpression, ...Rule.NodeParentExtension }>,
      ) {
        const isStyleXCall = isStylexCreateCallee(node.callee);

        if (!isStyleXCall) {
          return;
        }

        const namespacesObj = node.arguments[0];
        if (namespacesObj?.type !== 'ObjectExpression') {
          return;
        }

        for (const namespaceProp of namespacesObj.properties) {
          if (namespaceProp.type !== 'Property') {
            continue;
          }

          if (namespaceProp.value.type === 'ObjectExpression') {
            validateObject(namespaceProp.value, null);
          }
        }
      },
      'Program:exit'() {
        importTracker.clear();
      },
    };
  },
};

export default stylexValidShorthands as typeof stylexValidShorthands;
