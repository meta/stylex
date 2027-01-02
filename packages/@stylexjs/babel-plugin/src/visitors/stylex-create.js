/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import type { NodePath } from '@babel/traverse';
import type { FunctionConfig } from '../utils/evaluate-path';
import type { InjectableStyle } from '../shared';

import * as t from '@babel/types';
import StateManager from '../utils/state-manager';
import {
  create as stylexCreate,
  firstThatWorks as stylexFirstThatWorks,
  keyframes as stylexKeyframes,
  positionTry as stylexPositionTry,
  when as _stylexWhen,
} from '../shared';
import stylexDefaultMarker from '../shared/stylex-defaultMarker';
import { addSourceMapData } from '../utils/add-sourcemap-data';
import {
  convertToTestStyles,
  injectDevClassNames,
} from '../utils/dev-classname';
import { convertObjectToAST } from '../utils/js-to-ast';
import { messages } from '../shared';
import { evaluateStyleXCreateArg } from './parse-stylex-create-arg';
import { styleCaches } from '../utils/evaluate-path';
import flatMapExpandedShorthands from '../shared/preprocess-rules';
import { hoistExpression, pathReplaceHoisted } from '../utils/ast-helpers';

// Each condition doubles the number of hoisted objects. With more conditions, cache
// the first object for each class string.
const MAX_HOISTED_CONDITIONS = 3;

// Hoists a function that returns the first style it got with the same classes.
function hoistStyleCache(path: NodePath<>, key: string): t.Expression {
  const cache = hoistExpression(path, t.objectExpression([]));
  const style = t.identifier('style');
  const cached = () =>
    t.memberExpression(
      t.cloneNode(cache),
      t.memberExpression(t.cloneNode(style), t.stringLiteral(key), true),
      true,
    );
  const getStyle = t.arrowFunctionExpression(
    [style],
    t.logicalExpression(
      '||',
      cached(),
      t.assignmentExpression('=', cached(), t.cloneNode(style)),
    ),
  );
  styleCaches.add(getStyle);
  return hoistExpression(path, getStyle);
}

function isSafeToSkipNullCheck(expr: t.Expression): boolean {
  if (t.isTemplateLiteral(expr)) return true;

  if (
    t.isStringLiteral(expr) ||
    t.isNumericLiteral(expr) ||
    t.isBooleanLiteral(expr)
  )
    return true;

  if (t.isBinaryExpression(expr)) {
    return ['+', '-', '*', '/', '%', '**'].includes(expr.operator);
  }

  if (t.isUnaryExpression(expr)) {
    return ['-', '+'].includes(expr.operator);
  }

  if (t.isConditionalExpression(expr)) {
    return (
      isSafeToSkipNullCheck(expr.consequent) &&
      isSafeToSkipNullCheck(expr.alternate)
    );
  }

  if (t.isLogicalExpression(expr)) {
    if (expr.operator === '??' || expr.operator === '||') {
      return (
        isSafeToSkipNullCheck(expr.left) || isSafeToSkipNullCheck(expr.right)
      );
    }
    if (expr.operator === '&&') {
      return (
        isSafeToSkipNullCheck(expr.left) && isSafeToSkipNullCheck(expr.right)
      );
    }
  }

  return false;
}

function hasExplicitNullishFallback(expr: t.Expression): boolean {
  if (t.isNullLiteral(expr)) return true;

  if (t.isIdentifier(expr) && expr.name === 'undefined') return true;

  if (t.isUnaryExpression(expr) && expr.operator === 'void') return true;

  if (t.isConditionalExpression(expr)) {
    return (
      hasExplicitNullishFallback(expr.consequent) ||
      hasExplicitNullishFallback(expr.alternate)
    );
  }

  if (t.isLogicalExpression(expr)) {
    return (
      hasExplicitNullishFallback(expr.left) ||
      hasExplicitNullishFallback(expr.right)
    );
  }

  return false;
}

/// This function looks for `stylex.create` calls and transforms them.
/// 1. It finds the first argument to `stylex.create` and validates it.
/// 2. It pre-processes valid-dynamic parts of style object such as custom presets (spreads)
/// 3. It evaluates the style object to get a JS object. This also handles local constants automatically.
/// 4. It uses the `stylexCreate` from `@stylexjs/shared` to transform the JS
///    object and to get a list of injected styles.
/// 5. It converts the resulting Object back into an AST and replaces the call with it.
/// 6. It also inserts `stylex.inject` calls above the current statement as needed.
export default function transformStyleXCreate(
  path: NodePath<t.CallExpression>,
  state: StateManager,
) {
  const { node } = path;

  if (node.type !== 'CallExpression') {
    return;
  }

  if (
    (node.callee.type === 'Identifier' &&
      state.stylexCreateImport.has(node.callee.name)) ||
    (node.callee.type === 'MemberExpression' &&
      node.callee.object.type === 'Identifier' &&
      node.callee.property.type === 'Identifier' &&
      node.callee.property.name === 'create' &&
      state.stylexImport.has(node.callee.object.name))
  ) {
    validateStyleXCreate(path);

    const args: $ReadOnlyArray<
      NodePath<
        | t.Expression
        | t.SpreadElement
        | t.JSXNamespacedName
        | t.ArgumentPlaceholder,
      >,
    > = path.get('arguments');
    const firstArg = args[0];

    state.inStyleXCreate = true;

    const otherInjectedCSSRules: { [propertyName: string]: InjectableStyle } =
      {};

    // eslint-disable-next-line no-inner-declarations
    function keyframes<
      Obj: {
        +[key: string]: { +[k: string]: string | number },
      },
    >(animation: Obj): string {
      const [animationName, injectedStyle] = stylexKeyframes(
        animation,
        state.options,
      );
      otherInjectedCSSRules[animationName] = injectedStyle;
      return animationName;
    }

    // eslint-disable-next-line no-inner-declarations
    function positionTry<
      Obj: {
        +[k: string]: string | number,
      },
    >(fallbackStyles: Obj): string {
      const [positionTryName, injectedStyle] = stylexPositionTry(
        fallbackStyles,
        state.options,
      );
      otherInjectedCSSRules[positionTryName] = injectedStyle;
      return positionTryName;
    }

    const identifiers: FunctionConfig['identifiers'] = {};
    const memberExpressions: FunctionConfig['memberExpressions'] = {};
    const stylexWhen = Object.fromEntries(
      Object.entries(_stylexWhen).map(([key, value]) => [
        key,
        (pseudo: string, marker?: string) =>
          (value as $FlowFixMe)(pseudo, marker ?? state.options),
      ]),
    );
    state.stylexFirstThatWorksImport.forEach((name) => {
      identifiers[name] = { fn: stylexFirstThatWorks };
    });
    state.stylexKeyframesImport.forEach((name) => {
      identifiers[name] = { fn: keyframes };
    });
    state.stylexPositionTryImport.forEach((name) => {
      identifiers[name] = { fn: positionTry };
    });
    state.stylexDefaultMarkerImport.forEach((name) => {
      identifiers[name] = () => stylexDefaultMarker(state.options);
    });
    state.stylexWhenImport.forEach((name) => {
      identifiers[name] = stylexWhen;
    });
    state.stylexImport.forEach((name) => {
      if (memberExpressions[name] == null) {
        memberExpressions[name] = {};
      }
      memberExpressions[name].firstThatWorks = { fn: stylexFirstThatWorks };
      memberExpressions[name].keyframes = { fn: keyframes };
      memberExpressions[name].positionTry = { fn: positionTry };
      memberExpressions[name].defaultMarker = {
        fn: () => stylexDefaultMarker(state.options),
      };
      identifiers[name] = { ...(identifiers[name] ?? {}), when: stylexWhen };
    });
    state.applyStylexEnv(identifiers);

    const { confident, value, fns, reason, deopt } = evaluateStyleXCreateArg(
      firstArg,
      state,
      {
        identifiers,
        memberExpressions,
      },
    );

    if (!confident) {
      throw (deopt ?? path).buildCodeFrameError(
        reason ?? messages.nonStaticValue('create'),
        SyntaxError,
      );
    }
    const plainObject = value;

    // add injection that mark variables used for dynamic styles as `inherits: false`
    const injectedInheritStyles: { [string]: InjectableStyle } = {};
    if (fns != null) {
      const dynamicFnsNames = Object.values(fns)
        ?.map((entry) =>
          Object.entries(entry[1]).map(([variableName, obj]) => ({
            variableName,
            path: obj.path,
          })),
        )
        .flat();

      dynamicFnsNames.forEach(({ variableName, path }) => {
        // Pseudo elements can only access css vars via inheritance
        const isPseudoElement = path.some((p) => p.startsWith('::'));
        injectedInheritStyles[variableName] = {
          priority: 0,
          ltr: `@property ${variableName} { syntax: "*"; inherits: ${isPseudoElement ? 'true' : 'false'};}`,
          rtl: null,
        };
      });
    }

    // eslint-disable-next-line prefer-const
    let [compiledStyles, injectedStylesSansKeyframes, classPathsPerNamespace] =
      stylexCreate(plainObject, state.options);

    const injectedStyles = {
      ...otherInjectedCSSRules,
      ...injectedStylesSansKeyframes,
      ...injectedInheritStyles,
    };

    let varName = null;
    if (path.parentPath.isVariableDeclarator()) {
      const idNode = path.parentPath.node.id;
      if (idNode.type === 'Identifier') {
        varName = idNode.name;
      }
    }

    if (state.isDebug && state.opts.enableDebugDataProp) {
      compiledStyles = {
        ...addSourceMapData(compiledStyles, path, state),
      };
    }
    if (state.isDev && state.opts.enableDevClassNames) {
      compiledStyles = {
        ...injectDevClassNames(compiledStyles, varName, state),
      };
    }
    if (state.isTest) {
      compiledStyles = {
        ...convertToTestStyles(compiledStyles, varName, state),
      };
    }

    if (varName != null && isTopLevel(path)) {
      const stylesToRemember = Object.fromEntries(
        Object.entries(compiledStyles),
      );
      state.styleMap.set(varName, stylesToRemember);
      state.styleVars.set(varName, path.parentPath as $FlowFixMe);
    }

    const resultAst = convertObjectToAST(compiledStyles);

    if (fns != null) {
      const hoistedStyles = new Map<string, t.Expression>();

      resultAst.properties = resultAst.properties.map((prop) => {
        if (t.isObjectProperty(prop)) {
          const key =
            prop.key.type === 'Identifier' && !prop.computed
              ? prop.key.name
              : prop.key.type === 'StringLiteral'
                ? prop.key.value
                : null;
          if (key != null && Object.keys(fns).includes(key)) {
            const [params, inlineStyles] = fns[key];

            const origClassPaths: { [string]: string } = {};

            for (const [className, classPaths] of Object.entries(
              classPathsPerNamespace[key],
            )) {
              origClassPaths[className] = classPaths.join('_');
            }

            let dynamicStyles: $ReadOnlyArray<{
              +expression: t.Expression,
              +key: string,
              +varName: string,
              path: string,
            }> = Object.entries(inlineStyles).map(([varName, v]) => ({
              expression: v.originalExpression,
              key: v.path
                .slice(
                  0,
                  v.path.findIndex(
                    (p) => !p.startsWith(':') && !p.startsWith('@'),
                  ) + 1,
                )
                .join('_'),
              varName,
              path: v.path.join('_'),
            }));

            if (state.options.styleResolution === 'legacy-expand-shorthands') {
              dynamicStyles = legacyExpandShorthands(dynamicStyles);
            }

            const nullishVarExpressions = new Map<string, t.Expression>();
            dynamicStyles.forEach((style) => {
              if (hasExplicitNullishFallback(style.expression)) {
                nullishVarExpressions.set(style.varName, style.expression);
              }
            });

            if (t.isObjectExpression(prop.value)) {
              const value: t.ObjectExpression = prop.value;

              let cssTagValue: t.Expression | t.PatternLike =
                t.booleanLiteral(true);

              const staticProps: Array<t.ObjectProperty> = [];

              const guardedProps: Array<{
                +key: string,
                +classes: ReadonlyArray<{
                  +className: string,
                  +expr: t.Expression | null,
                }>,
                +exprs: ReadonlyArray<t.Expression>,
                +prop: t.ObjectProperty,
              }> = [];

              value.properties.forEach((prop) => {
                if (!t.isObjectProperty(prop) || t.isPrivateName(prop.key)) {
                  return;
                }

                const objProp: t.ObjectProperty = prop;
                const propKey =
                  t.isIdentifier(objProp.key) && !objProp.computed
                    ? objProp.key.name
                    : t.isStringLiteral(objProp.key)
                      ? objProp.key.value
                      : null;

                if (propKey == null) {
                  staticProps.push(objProp);
                  return;
                }

                if (propKey === '$$css') {
                  cssTagValue = objProp.value;
                  return;
                }

                if (t.isNullLiteral(objProp.value)) {
                  staticProps.push(
                    t.objectProperty(objProp.key, t.nullLiteral()),
                  );
                  return;
                }

                const classList = t.isStringLiteral(objProp.value)
                  ? objProp.value.value.split(' ')
                  : [];

                let isStatic = true;
                const controllingExprs: Array<t.Expression> = [];
                const classes: Array<{
                  +className: string,
                  +expr: t.Expression | null,
                }> = [];
                const exprList: t.Expression[] = [];

                classList.forEach((cls, index) => {
                  let expr = dynamicStyles.find(
                    ({ path }) => origClassPaths[cls] === path,
                  )?.expression;

                  if (expr == null && nullishVarExpressions.size > 0) {
                    const injectedStyle = injectedStyles[cls];
                    const rule =
                      injectedStyle != null
                        ? typeof injectedStyle.ltr === 'string'
                          ? injectedStyle.ltr
                          : typeof injectedStyle.rtl === 'string'
                            ? injectedStyle.rtl
                            : null
                        : null;

                    if (rule != null) {
                      const matches = rule.matchAll(
                        /var\((--x-[^,)]+)[^)]*\)/g,
                      );

                      for (const match of matches) {
                        const varExpr = nullishVarExpressions.get(match[1]);
                        if (varExpr != null) {
                          expr = varExpr;
                          break;
                        }
                      }
                    }
                  }

                  const isLast = index === classList.length - 1;
                  const clsWithSpace = isLast ? cls : cls + ' ';

                  if (expr && !isSafeToSkipNullCheck(expr)) {
                    isStatic = false;
                    const value = expr;
                    let condition = controllingExprs.find(
                      (other) =>
                        other === value ||
                        (t.isIdentifier(other) &&
                          t.isIdentifier(value) &&
                          other.name === value.name),
                    );
                    if (condition == null) {
                      condition = value;
                      controllingExprs.push(condition);
                    }
                    classes.push({ className: clsWithSpace, expr: condition });
                    exprList.push(
                      t.conditionalExpression(
                        t.binaryExpression(
                          '!=',
                          t.cloneNode(expr),
                          t.nullLiteral(),
                        ),
                        t.stringLiteral(clsWithSpace),
                        t.stringLiteral(''),
                      ),
                    );
                  } else {
                    classes.push({ className: clsWithSpace, expr: null });
                    exprList.push(t.stringLiteral(clsWithSpace));
                  }
                });

                const joined =
                  exprList.length === 0
                    ? t.stringLiteral('')
                    : exprList.reduce((acc, curr) =>
                        t.binaryExpression('+', acc, curr),
                      );

                if (isStatic) {
                  staticProps.push(t.objectProperty(objProp.key, joined));
                } else {
                  guardedProps.push({
                    key: propKey,
                    classes,
                    exprs: controllingExprs,
                    prop: t.objectProperty(objProp.key, joined),
                  });
                }
              });

              let staticObj = null;
              // Properties with several classes add the debug string once between them.
              const taggedProp = guardedProps.find(
                ({ classes }) => classes.length > 1,
              );

              if (staticProps.length > 0) {
                staticProps.push(
                  t.objectProperty(t.stringLiteral('$$css'), cssTagValue),
                );
                staticObj = t.objectExpression(staticProps);
              }

              // Hoist the outcomes, so that every call returns the same objects and
              // `stylex.props` can cache them.
              const guardedObjs = guardedProps.map((guardedProp) => {
                const { key, classes, exprs, prop } = guardedProp;
                const isSingle = classes.length === 1;
                const $$css =
                  t.isStringLiteral(cssTagValue) &&
                  (isSingle || guardedProp === taggedProp)
                    ? cssTagValue.value
                    : true;
                const hoistStyle = (value: string) => {
                  const id = JSON.stringify([key, value, $$css]);
                  let hoisted = hoistedStyles.get(id);
                  if (hoisted == null) {
                    hoisted = hoistExpression(
                      path,
                      convertObjectToAST({ [key]: value, $$css }),
                    );
                    hoistedStyles.set(id, hoisted);
                  }
                  return t.cloneNode(hoisted);
                };
                if (exprs.length > MAX_HOISTED_CONDITIONS) {
                  const createStyle = t.objectExpression([
                    prop,
                    t.objectProperty(
                      t.identifier('$$css'),
                      typeof $$css === 'string'
                        ? t.stringLiteral($$css)
                        : t.booleanLiteral(true),
                    ),
                  ]);
                  const id = JSON.stringify([key, $$css]);
                  let cache = hoistedStyles.get(id);
                  if (cache == null) {
                    cache = hoistStyleCache(path, key);
                    hoistedStyles.set(id, cache);
                  }
                  return t.callExpression(t.cloneNode(cache), [createStyle]);
                }
                const select = (
                  index: number,
                  nullish: ReadonlyArray<t.Expression>,
                ): t.Expression => {
                  if (index === exprs.length) {
                    return hoistStyle(
                      classes
                        .filter(
                          ({ expr }) => expr == null || !nullish.includes(expr),
                        )
                        .map(({ className }) => className)
                        .join(''),
                    );
                  }
                  const expr = exprs[index];
                  return t.conditionalExpression(
                    t.binaryExpression(
                      '!=',
                      t.cloneNode(expr),
                      t.nullLiteral(),
                    ),
                    select(index + 1, nullish),
                    select(index + 1, [...nullish, expr]),
                  );
                };
                const style = select(0, []);
                return isSingle
                  ? t.logicalExpression(
                      '&&',
                      t.binaryExpression(
                        '!==',
                        t.cloneNode(exprs[0]),
                        t.identifier('undefined'),
                      ),
                      style,
                    )
                  : style;
              });

              // Properties with several classes come last in the class name.
              const [singleObjs, multipleObjs] = [true, false].map((isSingle) =>
                guardedObjs.filter(
                  (_, i) => (guardedProps[i].classes.length === 1) === isSingle,
                ),
              );

              let finalFnValue: t.Expression = t.objectExpression(
                Object.entries(inlineStyles).map(([key, val]) =>
                  t.objectProperty(t.stringLiteral(key), val.expression),
                ),
              );
              if (staticObj != null || guardedObjs.length > 0) {
                finalFnValue = t.arrayExpression(
                  [
                    staticObj && hoistExpression(path, staticObj),
                    ...singleObjs,
                    ...multipleObjs,
                    finalFnValue,
                  ].filter(Boolean),
                );
              }

              prop.value = t.arrowFunctionExpression(params, finalFnValue);
            }
          }
        }

        return prop;
      });
    }

    const listOfStyles = Object.entries(injectedStyles).map(
      ([key, { priority, ...rest }]) => [key, rest, priority],
    );

    state.registerStyles(listOfStyles, path);

    pathReplaceHoisted(path, resultAst);

    if (Object.keys(injectedStyles).length === 0) {
      return;
    }
  }
  state.inStyleXCreate = false;
}

// Validates the first argument to `stylex.create`.
function validateStyleXCreate(path: NodePath<t.CallExpression>) {
  if (path.parentPath == null || path.parentPath.isExpressionStatement()) {
    throw path.buildCodeFrameError(
      messages.unboundCallValue('create'),
      SyntaxError,
    );
  }

  if (path.node.arguments.length !== 1) {
    throw path.buildCodeFrameError(
      messages.illegalArgumentLength('create', 1),
      SyntaxError,
    );
  }

  const arg = path.node.arguments[0];
  if (arg.type !== 'ObjectExpression') {
    throw path.buildCodeFrameError(
      messages.nonStyleObject('create'),
      SyntaxError,
    );
  }

  const hasSpread = arg.properties.some((prop) => t.isSpreadElement(prop));
  if (hasSpread) {
    throw path.buildCodeFrameError(messages.NO_OBJECT_SPREADS, SyntaxError);
  }
}

function legacyExpandShorthands(
  dynamicStyles: $ReadOnlyArray<{
    +expression: t.Expression,
    +key: string,
    +varName: string,
    path: string,
  }>,
): $ReadOnlyArray<{
  +expression: t.Expression,
  +key: string,
  +varName: string,
  path: string,
}> {
  const expandedKeysToKeyPaths = dynamicStyles
    .flatMap(({ key }, i) => {
      return flatMapExpandedShorthands([key, 'p' + i], {
        styleResolution: 'legacy-expand-shorthands',
      });
    })
    .map(([key, value]) => {
      if (typeof value !== 'string') {
        return null;
      }
      const index = parseInt(value.slice(1), 10);
      const thatDynStyle = dynamicStyles[index];
      return {
        ...thatDynStyle,
        key,
        path:
          thatDynStyle.path === thatDynStyle.key
            ? key
            : thatDynStyle.path.includes(thatDynStyle.key + '_')
              ? thatDynStyle.path.replace(thatDynStyle.key + '_', key + '_')
              : thatDynStyle.path.replace('_' + thatDynStyle.key, '_' + key),
      };
    })
    .filter(Boolean);

  return expandedKeysToKeyPaths;
}

function isTopLevel(path: NodePath<>): boolean {
  if (path.isStatement()) {
    return (
      path.parentPath?.isProgram() || path.parentPath?.isExportDeclaration()
    );
  }
  return path.parentPath != null && isTopLevel(path.parentPath);
}
