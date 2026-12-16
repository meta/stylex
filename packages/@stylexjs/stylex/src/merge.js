/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 */

'use strict';

type StyleObject = { +[string]: mixed };
type InlineStyle = { [string]: string | number };
type MergeResult = [string, InlineStyle | null, string];
type Node = {
  map: WeakMap<StyleObject, Node> | void,
  result: MergeResult | void,
};

// Every property name gets a small integer id. A merge marks the ids it has
// seen with the current generation, so checking a key is one array read.
const ids: Map<string, number> = new Map();
const marks: Array<number> = [];
let generation = 0;

function idFor(key: string): number {
  let id = ids.get(key);
  if (id === undefined) {
    ids.set(key, (id = ids.size));
    marks.push(0);
  }
  return id;
}

// Results of compiled-only calls, keyed by the path of style objects.
const root: Node = { map: undefined, result: undefined };

// [id, className, id, className, ...] of big compiled styles that are read
// again on every call because an inline style follows them.
const shapes: WeakMap<
  StyleObject,
  Array<number | string | null>,
> = new WeakMap();

function walk(
  styles: $ReadOnlyArray<mixed>,
  parent: Node | void,
  create: boolean,
): Node | void {
  let node = parent;
  // Paths run from the last style, so a call that ends in a dynamic style
  // misses on its first lookup.
  for (let i = styles.length - 1; node !== undefined && i >= 0; i--) {
    const style = styles[i];
    if (style) {
      if (Array.isArray(style)) {
        node = walk(style, node, create);
      } else {
        let map = node.map;
        // $FlowFixMe[incompatible-type] a truthy non-array style is an object
        let next = map && map.get(style);
        if (next === undefined && create) {
          if (map === undefined) {
            map = node.map = new WeakMap();
          }
          // $FlowFixMe[incompatible-type] only compiled-only calls create nodes
          map.set(style, (next = { map: undefined, result: undefined }));
          // A path seen once only registers its start, so one-off calls stay
          // cheap.
          if (node === root) {
            return undefined;
          }
        }
        node = next;
      }
    }
  }
  return node;
}

/**
 * Merges StyleX styles into [className, inlineStyle, debugString].
 * Later styles win, with the same output as styleq. Results of compiled
 * styles are cached by identity, so compiled style objects must never change.
 */
export function merge(styles: $ReadOnlyArray<mixed>): MergeResult {
  const found = walk(styles, root, false);
  return (found && found.result) || compute(styles, found);
}

function compute(
  styles: $ReadOnlyArray<mixed>,
  found: Node | void,
): MergeResult {
  generation++;
  let className = '';
  let inlineStyle: InlineStyle | null = null;
  let debugString = '';
  let compiledOnly = true;
  let pending: Array<StyleObject> | null = null;
  // $FlowFixMe[incompatible-type] other truthy values have no own keys
  const stack: Array<?StyleObject | $ReadOnlyArray<mixed>> = styles.slice();
  while (stack.length > 0) {
    const style = stack.pop();
    if (!style) {
      continue;
    }
    if (Array.isArray(style)) {
      for (let i = 0; i < style.length; i++) {
        // $FlowFixMe[incompatible-type] nested items are checked when popped
        stack.push(style[i]);
      }
      continue;
    }
    const css = style.$$css;
    if (css == null) {
      compiledOnly = false;
      let subStyle: InlineStyle | null = null;
      for (const key in style) {
        const value = style[key];
        if (value !== undefined) {
          const id = idFor(key);
          if (marks[id] !== generation) {
            marks[id] = generation;
            if (value !== null) {
              if (subStyle === null) {
                const empty: InlineStyle = {};
                subStyle = empty;
              }
              // $FlowFixMe[incompatible-type] inline values are passed through as-is
              subStyle[key] = value;
            }
          }
        }
      }
      if (subStyle) {
        inlineStyle = inlineStyle ? { ...subStyle, ...inlineStyle } : subStyle;
      }
      continue;
    }
    if (css !== true) {
      const debug = String(css);
      debugString = debugString ? debug + '; ' + debugString : debug;
    }
    let chunk = '';
    const shape = shapes.get(style);
    if (shape) {
      for (let i = 0; i < shape.length; i += 2) {
        // $FlowFixMe[incompatible-type] even entries are ids
        const id: number = shape[i];
        const value = shape[i + 1];
        if (marks[id] !== generation) {
          marks[id] = generation;
          if (typeof value === 'string') {
            chunk = chunk ? chunk + ' ' + value : value;
          }
        }
      }
    } else {
      let count = 0;
      for (const key in style) {
        const value = style[key];
        if (key === '$$css') {
        } else if (typeof value === 'string' || value === null) {
          const id = idFor(key);
          count++;
          if (marks[id] !== generation) {
            marks[id] = generation;
            if (value !== null) {
              chunk = chunk ? chunk + ' ' + value : value;
            }
          }
        } else {
          console.error(
            `stylex: ${key} typeof ${String(value)} is not "string" or "null".`,
          );
        }
      }
      // Dynamic styles are new objects with few keys, so only big ones stay.
      if (count > 4) {
        if (pending === null) {
          pending = [];
        }
        pending.push(style);
      }
    }
    if (chunk) {
      className = className ? chunk + ' ' + className : chunk;
    }
  }
  const result: MergeResult = [className, inlineStyle, debugString];
  // A call with an inline style can't be cached, so its big compiled styles
  // keep their shapes for the next call.
  if (!compiledOnly && pending !== null) {
    for (let i = 0; i < pending.length; i++) {
      const style = pending[i];
      const shape: Array<number | string | null> = [];
      for (const key in style) {
        const value = style[key];
        if (key !== '$$css' && (typeof value === 'string' || value === null)) {
          shape.push(idFor(key), value);
        }
      }
      shapes.set(style, shape);
    }
  }
  if (compiledOnly) {
    const node = found || walk(styles, root, true);
    if (node) {
      node.result = result;
    }
  }
  return result;
}
