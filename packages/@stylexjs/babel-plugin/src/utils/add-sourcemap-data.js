/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

import type { NodePath } from '@babel/traverse';
import type { TraceMap } from '@jridgewell/trace-mapping';
import type { CompiledNamespaces, MutableCompiledNamespaces } from '../shared';

import * as t from '@babel/types';
import { AnyMap, traceSegment } from '@jridgewell/trace-mapping';
import path from 'node:path';
import url from 'node:url';
import StateManager from './state-manager';

function getPackagePrefix(absolutePath: string): ?string {
  const nodeModulesIndex = absolutePath.indexOf('node_modules');
  if (nodeModulesIndex !== -1) {
    const packageName = absolutePath.substring(
      nodeModulesIndex + 'node_modules'.length + 1,
    );
    return packageName.split(path.sep)[0];
  }
  return undefined;
}

function getShortPath(relativePath: string, state: StateManager): string {
  if (
    state.options.unstable_moduleResolution?.type === 'commonJS' &&
    state.options.unstable_moduleResolution?.rootDir
  ) {
    const appRootPath = state.options.unstable_moduleResolution?.rootDir;
    return path.relative(appRootPath, relativePath);
  }

  // Normalize slashes in the path and truncated
  return relativePath.split(path.sep).slice(-2).join('/');
}

function createShortFilename(
  absolutePath: string,
  state: StateManager,
): string {
  if (typeof state.options.debugFilePath === 'function') {
    return state.options.debugFilePath(absolutePath);
  }

  const cwdPackage = state.getPackageNameAndPath(process.cwd());
  const packageDetails = state.getPackageNameAndPath(absolutePath);
  if (packageDetails) {
    const [packageName, packageRootPath] = packageDetails;
    const relativePath = path.relative(packageRootPath, absolutePath);
    if (cwdPackage && cwdPackage[0] === packageName) {
      return relativePath;
    }
    return `${packageName}:${relativePath}`;
  }

  // Construct a path based on package, moduleType, and file
  const packagePrefix = getPackagePrefix(absolutePath);
  if (packagePrefix) {
    const shortPath = getShortPath(absolutePath, state);
    return `${packagePrefix}:${shortPath}`;
  } else {
    const isHaste = state.options.unstable_moduleResolution?.type === 'haste';
    if (isHaste) {
      return path.basename(absolutePath);
    }
    return getShortPath(absolutePath, state);
  }
}

type OriginalPosition = $ReadOnly<{ filename: string, line: number }>;

/**
 * Parses the input source map. It is only used for debug data, so a map that
 * can't be parsed is ignored.
 */
function parseInputMap(
  inputMap: ?{ toObject(): { +[string]: unknown }, ... },
): ?TraceMap {
  if (inputMap == null) {
    return null;
  }
  try {
    return new AnyMap(inputMap.toObject());
  } catch {
    return null;
  }
}

/**
 * Tools use a placeholder when a transform is not given a filename, e.g.
 * 'unknown' (Babel) or '<stdin>' (esbuild).
 */
function isPlaceholderSource(source: ?string): boolean {
  return !source || source === 'unknown' || /^<.*>$/.test(source);
}

/**
 * Finds the original file and line of a position in the file being compiled.
 * Relative sources are relative to that file. Returns null if there is no
 * mapping, or if the source is not a file, e.g. a 'webpack://' URL.
 */
function getOriginalPosition(
  inputMap: TraceMap,
  position: { +line: number, +column: number, ... },
  filename: string,
): ?OriginalPosition {
  try {
    const segment = traceSegment(inputMap, position.line - 1, position.column);
    if (segment == null || segment.length === 1) {
      return null;
    }
    const line = segment[2] + 1;
    if (isPlaceholderSource(inputMap.sources[segment[1]])) {
      return { filename, line };
    }
    const source = inputMap.resolvedSources[segment[1]];
    if (source.startsWith('file:///')) {
      return { filename: url.fileURLToPath(source), line };
    }
    if (/^[\w+.-]+:\/\//.test(source)) {
      return null;
    }
    return { filename: path.resolve(path.dirname(filename), source), line };
  } catch {
    return null;
  }
}

/**
 * Adds sourceMap data to objects created with stylex.create.
 * Populates the '$$css' property, which the runtime uses to produce a
 * debug string.
 */
export function addSourceMapData(
  obj: CompiledNamespaces,
  babelPath: NodePath<t.CallExpression>,
  state: StateManager,
): CompiledNamespaces {
  const result: MutableCompiledNamespaces = {};
  // $FlowFixMe[prop-missing] (this repo's flow_modules types for babel are incomplete)
  const currentFile = babelPath.hub.file;
  const sourceMap = currentFile.codeMap;
  const inputMap = parseInputMap(currentFile.inputMap);
  for (const [key, value] of Object.entries(obj)) {
    // Find the line number of a given style object
    const styleNodePath = babelPath
      // $FlowFixMe[prop-missing]
      .get('arguments.0.properties')
      // $FlowFixMe[incompatible-use]
      .find((prop: NodePath<t.Property>) => {
        const k = prop.node.key;
        return (
          // string and number properties (normalized to string)
          (t.isIdentifier(k) && k.name === key) ||
          (t.isStringLiteral(k) && k.value === key) ||
          (t.isNumericLiteral(k) && String(k.value) === key)
        );
      });

    if (styleNodePath) {
      const generatedLineNumber = styleNodePath.node.loc?.start.line;

      // Find the original line number in the source
      let originalLineNumber = generatedLineNumber;
      let originalFilename = currentFile.opts.filename || '';
      if (sourceMap && originalLineNumber) {
        const originalPosition = sourceMap.originalPositionFor({
          line: generatedLineNumber,
          column: styleNodePath.node.loc?.start.column,
        });
        if (originalPosition && originalPosition.line !== null) {
          originalLineNumber = originalPosition.line;
        } else {
          console.warn(
            `Could not determine original line number for key: ${key}`,
          );
        }
      } else if (inputMap && styleNodePath.node.loc) {
        const originalPosition = getOriginalPosition(
          inputMap,
          styleNodePath.node.loc.start,
          originalFilename,
        );
        if (originalPosition != null) {
          originalFilename = originalPosition.filename;
          originalLineNumber = originalPosition.line;
        }
      }

      // Add the file name and line number information to the compiled style
      const shortFilename = createShortFilename(originalFilename, state);
      result[key] = {
        ...value,
        $$css:
          shortFilename !== '' && originalLineNumber
            ? `${shortFilename}:${originalLineNumber}`
            : true,
      };
    } else {
      // fallback in case no sourcemap data is found
      result[key] = value;
    }
  }
  return result;
}
