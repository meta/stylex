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

// The result of merging a sequence of compiled styles, from last to first.
// `first` is the result for the first style seen before them, `firstStyle`.
// Both are kept in memory as long as the node.
// `next` holds the results for the other ones. In the root it holds null for a
// style that was seen only once.
type CacheNode = {
  +className: string,
  +debugString: string,
  firstStyle: StyleObject | null,
  first: CacheNode | null,
  next: WeakMap<StyleObject, CacheNode | null> | null,
};

// Where to go on in an array once the array nested in it is done
type Position = {
  +list: $ReadOnlyArray<mixed>,
  +index: number,
  +outer: Position | null,
};

// [id, className, id, className, ...]
type Shape = Array<$FlowFixMe>;

const root: CacheNode = {
  className: '',
  debugString: '',
  // Never set here, so that styles used only once can be garbage collected
  firstStyle: null,
  first: null,
  next: new WeakMap(),
};

const shapes: WeakMap<StyleObject, Shape> = new WeakMap();

// Every property name gets a small integer id. A merge marks the ids it has
// seen with its own number, so checking a property is one array read.
// The array starts large because growing it as ids are added is slower.
const ids: Map<string, number> = new Map();
// A getter can start another merge while the outer call owns its marks.
let freeMarks: Array<number> | null = new Array<number>(512).fill(0);
let generation = 0;
// Results of calls nested deeper than this are not looked up, so `findNode`
// can't overflow the stack.
const MAX_DEPTH = 100;

function idFor(key: string): number {
  let id = ids.get(key);
  if (id === undefined) {
    id = ids.size;
    ids.set(key, id);
  }
  return id;
}

// Returns whether this is the first time the merge sees the property.
function mark(marks: Array<number>, id: number, current: number): boolean {
  if (marks[id] === current) {
    return false;
  }
  marks[id] = current;
  return true;
}

function nextNode(node: CacheNode, style: StyleObject): ?CacheNode {
  return node.firstStyle === style
    ? node.first
    : node.next && node.next.get(style);
}

// Returns the cached result for all of the styles. Only compiled styles are in
// the cache, so nothing has to be read from the styles themselves.
function findNode(
  styles: $ReadOnlyArray<mixed>,
  parent: CacheNode,
  depth: number,
): ?CacheNode {
  let node: ?CacheNode = parent;
  for (let i = styles.length - 1; node && i >= 0; i--) {
    const item = styles[i];
    if (item) {
      if (Array.isArray(item)) {
        node = depth < MAX_DEPTH ? findNode(item, node, depth + 1) : null;
      } else {
        // $FlowFixMe[incompatible-type] other truthy values are never found
        node = nextNode(node, item);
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
  const node = findNode(styles, root, 0);
  return node ? [node.className, null, node.debugString] : compute(styles);
}

function saveShape(style: StyleObject): void {
  const shape = [] as Shape;
  for (const key in style) {
    const value = style[key];
    if (key !== '$$css' && (typeof value === 'string' || value === null)) {
      shape.push(idFor(key), value);
    }
  }
  shapes.set(style, shape);
}

function compute(styles: $ReadOnlyArray<mixed>): MergeResult {
  const marks = freeMarks || [];
  freeMarks = null;
  const current = ++generation;
  let className = '';
  let inlineStyle: InlineStyle | null = null;
  let debugString = '';
  // The current position in the cache
  let node: CacheNode | null = root;
  let isDynamic = false;

  // Iterate over styles from last to first, without copying any array
  let list: $ReadOnlyArray<mixed> = styles;
  let index = styles.length;
  let outer: Position | null = null;
  while (index > 0 || outer) {
    if (index === 0 && outer) {
      list = outer.list;
      index = outer.index;
      outer = outer.outer;
    }
    const item = list[--index];
    if (item == null || typeof item !== 'object') {
      continue;
    }
    if (Array.isArray(item)) {
      if (index > 0) {
        outer = { list, index, outer };
      }
      list = item;
      index = item.length;
      continue;
    }

    const style: StyleObject = item;
    const css = style.$$css;
    if (css == null) {
      let subStyle: InlineStyle | null = null;
      for (const key in style) {
        const value = style[key];
        if (value !== undefined && mark(marks, idFor(key), current)) {
          // Results can't be reused after this
          node = null;
          isDynamic = true;
          if (value !== null) {
            if (subStyle === null) {
              subStyle = {} as InlineStyle;
            }
            // $FlowFixMe[incompatible-type] inline values are passed through as-is
            subStyle[key] = value;
          }
        }
      }
      if (subStyle) {
        inlineStyle = inlineStyle ? { ...subStyle, ...inlineStyle } : subStyle;
      }
      continue;
    }

    const cached = node && nextNode(node, style);

    // Mark the properties, and collect the class names of those that the merge
    // had not seen. Reading a style's properties is slow, so they are remembered
    // for a style that was found in the cache, and for the big ones if
    // `isDynamic`.
    let chunk = '';
    const shape = shapes.get(style);
    if (shape && cached) {
      // The class names are already in the cached result
      for (let i = 0; i < shape.length; i += 2) {
        marks[shape[i]] = current;
      }
    } else if (shape) {
      for (let i = 0; i < shape.length; i += 2) {
        const value = shape[i + 1];
        if (mark(marks, shape[i], current) && value !== null) {
          chunk += chunk ? ' ' + value : value;
        }
      }
    } else {
      let count = 0;
      for (const key in style) {
        count++;
        const value = style[key];
        if (key === '$$css') {
          continue;
        }
        if (typeof value === 'string' || value === null) {
          const id = idFor(key);
          if (mark(marks, id, current) && value !== null) {
            chunk += chunk ? ' ' + value : value;
          }
        } else if (!cached) {
          console.error(
            `stylex: ${key} typeof ${String(value)} is not "string" or "null".`,
          );
        }
      }
      // Styles made on every call are usually small, and saving them is wasted.
      if (cached || (isDynamic && count > 4)) {
        saveShape(style);
      }
    }

    if (cached) {
      node = cached;
      className = cached.className;
      debugString = cached.debugString;
      continue;
    }
    if (chunk) {
      className = className ? chunk + ' ' + className : chunk;
    }
    if (css !== true) {
      const debug = String(css);
      debugString = debugString ? debug + '; ' + debugString : debug;
    }

    if (node) {
      const parent = node;
      // If the last style is new, only note that it was seen. This keeps
      // one-off calls cheap.
      node =
        parent === root && cached === undefined
          ? null
          : {
              className,
              debugString,
              firstStyle: null,
              first: null,
              next: null,
            };
      if (parent !== root && parent.first === null) {
        parent.firstStyle = style;
        parent.first = node;
      } else {
        parent.next = parent.next || new WeakMap();
        parent.next.set(style, node);
      }
    }
  }
  freeMarks = marks;
  return [className, inlineStyle, debugString];
}
