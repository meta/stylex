'use strict';
// Babel plugin adapter: a drop-in for @stylexjs/babel-plugin.
//
//   plugins: [['@stylexjs/babel-plugin', opts]]  ->  plugins: [['@stylexjs/rust-plugin/babel', opts]]
//
// At Program enter it compiles the file's text with oxs and applies the compiler's edits to
// Babel's own AST: each replaced span becomes new nodes in place of the nodes it covered,
// removed statements are removed, and inserted statements (hoists, injects, imports) go in
// between. Nodes the edits do not touch keep their positions and comments, so Babel prints the
// file, its comments and its source map itself, and later plugins see the file's positions.
//
// Contract: the same CSS, metadata, class names and errors as @stylexjs/babel-plugin, and JS
// with the same runtime behavior. With StyleX alone in its pass the printed JS matches too.
// With other plugins in the pass StyleX's edits all happen at Program enter, so the JS can be
// shaped differently from Babel's plugin (which folds props() at Program exit, for example).
//
// When an earlier plugin edited the AST before this Program enter, positions no longer match
// the file's text: the adapter prints the AST (keeping lines) and reparses it first. When an
// edit has a shape the AST walk cannot place, the compiled text is reparsed whole.
const { createRequire } = require('node:module');
const nodePath = require('node:path');
const { processStylexRules, transformInBabel, HostThrow, PREFIX, optionErrors } = require('./index.js');

let deps;
// Where the running @babel/core lives. Babel calls this plugin, so its core is already loaded:
// find it in the module cache first, then resolve from the usual places.
function babelCorePaths() {
  const out = [];
  const marker = `${nodePath.sep}@babel${nodePath.sep}core${nodePath.sep}`;
  for (const file of Object.keys(require.cache || {})) {
    if (file.lastIndexOf(marker) >= 0) out.push(file);
  }
  const from = [__dirname, process.cwd()];
  if (require.main && require.main.filename) from.push(nodePath.dirname(require.main.filename));
  for (const dir of from) {
    try {
      out.push(require.resolve('@babel/core', { paths: [dir] }));
    } catch {}
  }
  return out;
}

// @babel/parser and @babel/generator from the host's own @babel/core.
function babelDeps() {
  if (deps) return deps;
  for (const core of babelCorePaths()) {
    try {
      const req = createRequire(core);
      deps = { parser: req('@babel/parser'), generate: req('@babel/generator').default };
      return deps;
    } catch {}
  }
  throw new Error('oxs/babel needs @babel/core, @babel/parser and @babel/generator');
}

// ---------------------------------------------------------------- did an earlier plugin edit?

function passesOf(opts) {
  return [opts.plugins || [], ...(opts.presets || []).map((p) => p.plugins || [])];
}

function hasProgramEnter(plugin) {
  const v = plugin.visitor || {};
  return v.enter != null || (v.Program != null && v.Program.enter != null && [].concat(v.Program.enter).length > 0);
}

// False only when nothing can have run on the AST before this plugin's Program enter.
function mayBeEdited(state) {
  const opts = state.file.opts;
  if (opts.wrapPluginVisitorMethod != null) return true;
  const passes = passesOf(opts);
  const index = passes.findIndex((plugins) => plugins.some((p) => p.key === state.key));
  if (index !== 0) return true;
  let before = true;
  for (const plugin of passes[0]) {
    if (plugin.key === state.key) {
      before = false;
      continue;
    }
    // babel-plugin-syntax-hermes-parser's `pre` only resets its parser options.
    if (plugin.pre != null && plugin.key !== 'syntax-hermes-parser') return true;
    if (before && hasProgramEnter(plugin)) return true;
  }
  return false;
}

const IGNORED = new Set(['loc', 'start', 'end', 'range', 'extra', 'leadingComments', 'trailingComments', 'innerComments', 'comments', 'tokens', 'errors']);

function absent(v) {
  return v == null || v === false || (Array.isArray(v) && v.length === 0);
}

// Structural equality, ignoring positions, comments and parser extras.
function sameTree(a, b) {
  if (a === b) return true;
  if (absent(a) && absent(b)) return true;
  if (typeof a !== 'object' || typeof b !== 'object' || a == null || b == null) {
    return a === b || (Number.isNaN(a) && Number.isNaN(b));
  }
  if (Array.isArray(a)) {
    if (!Array.isArray(b) || a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) if (!sameTree(a[i], b[i])) return false;
    return true;
  }
  if (Array.isArray(b) || a.type !== b.type) return false;
  if (a instanceof RegExp || typeof a.type !== 'string') return JSON.stringify(a) === JSON.stringify(b);
  for (const k of Object.keys(a)) {
    if (IGNORED.has(k) || k[0] === '_') continue;
    if (!sameTree(a[k], b[k])) return false;
  }
  for (const k of Object.keys(b)) {
    if (IGNORED.has(k) || k[0] === '_' || k in a) continue;
    if (!absent(b[k])) return false;
  }
  return true;
}

// ---------------------------------------------------------------- parsing

function pluginName(p) {
  return Array.isArray(p) ? p[0] : p;
}

const parserOptsOf = (file) => file.opts.parserOpts || {};
const sourceTypeOf = (file) => parserOptsOf(file).sourceType ?? file.opts.sourceType ?? 'module';
// A plugin with a parserOverride (babel-plugin-syntax-hermes-parser) parses the file.
const parserOverrides = (file) => (file.opts.plugins || []).filter((p) => p != null && typeof p.parserOverride === 'function');

// The parser plugins for compiled text. A parserOverride (hermes-parser) leaves parserOpts.plugins
// empty, and hermes-parser reads every file as Flow, so then it is Flow throughout. Flow with
// `all` too in a Flow file with an @flow comment: Babel's Flow plugin needs that comment first to
// read `f<T>(x)` as type arguments, and a snippet does not start with it. A .tsx file always has
// JSX: a caller that shares one parserOpts between files (the StyleX PostCSS plugin) can lose
// `jsx` there.
function parserPlugins(file) {
  const plugins = [...(parserOptsOf(file).plugins || [])];
  const names = plugins.map(pluginName);
  if (names.includes('typescript')) {
    if (!names.includes('jsx') && /\.tsx$/.test(file.opts.filename || '')) plugins.push('jsx');
    return plugins;
  }
  if (!names.includes('jsx')) plugins.push('jsx');
  const hermes = parserOverrides(file).length > 0;
  if (hermes || (names.includes('flow') && /@flow\b/.test(file.code))) {
    const i = plugins.findIndex((p) => pluginName(p) === 'flow');
    const flow = ['flow', { ...(i >= 0 && Array.isArray(plugins[i]) ? plugins[i][1] : {}), all: true }];
    if (i >= 0) plugins[i] = flow;
    else plugins.push(flow);
  }
  return plugins;
}

function parserOptions(file, plugins) {
  return {
    ...parserOptsOf(file),
    plugins,
    sourceType: sourceTypeOf(file),
    tokens: false,
  };
}

// Options for snippets of compiled text, parsed out of their context.
function snippetOptions(plugins, sourceType) {
  return {
    plugins,
    sourceType,
    allowReturnOutsideFunction: true,
    allowAwaitOutsideFunction: true,
    allowSuperOutsideMethod: true,
    allowUndeclaredExports: true,
    allowNewTargetOutsideFunction: true,
    allowYieldOutsideFunction: true,
    // For private names used outside their class (checkSnippet).
    errorRecovery: true,
    // Generated nodes carry no comments: the snippet's are dropped anyway.
    attachComment: false,
  };
}

// The file's text parsed again with its own parser (for the "did an earlier plugin edit" check).
function parseOriginal(file) {
  const { parser } = babelDeps();
  for (const p of parserOverrides(file)) {
    try {
      const ast = p.parserOverride(file.code, parserOptsOf(file), parser.parse);
      if (ast != null) return ast;
    } catch {}
  }
  return parser.parse(file.code, parserOptions(file, parserOptsOf(file).plugins || []));
}

// Whole compiled text, with hermes-parser as a last resort (Flow only it reads, such as an
// annotated catch parameter).
function parseWhole(code, file) {
  const { parser } = babelDeps();
  try {
    return parser.parse(code, parserOptions(file, parserPlugins(file)));
  } catch (error) {
    const hermes = hermesParser(file);
    if (hermes == null) throw error;
    return hermes.parse(code, { babel: true, flow: 'all', sourceType: sourceTypeOf(file) });
  }
}

// hermes-parser as babel-plugin-syntax-hermes-parser finds it from the project, or null.
let hermesParserCache;
function hermesParser(file) {
  if (hermesParserCache !== undefined) return hermesParserCache;
  hermesParserCache = null;
  try {
    const paths = [file.opts.cwd || process.cwd(), __dirname];
    const pluginDir = nodePath.dirname(require.resolve('babel-plugin-syntax-hermes-parser/package.json', { paths }));
    hermesParserCache = require(require.resolve('hermes-parser', { paths: [pluginDir, ...paths] }));
  } catch {}
  return hermesParserCache;
}

// babel-plugin-syntax-hermes-parser when it parsed the file (by its own rule), else null.
function hermesPlugin(file) {
  const plugin = (file.opts.plugins || []).find((p) => p != null && p.key === 'syntax-hermes-parser');
  if (plugin == null || /\.tsx?$/.test(file.opts.filename || '')) return null;
  return plugin.options != null && plugin.options.parseLangTypes === 'flow' && !/@flow/.test(file.code) ? null : plugin;
}

// ---------------------------------------------------------------- the compiler's edits

// UTF-8 byte offsets (sorted) to string indexes (UTF-16 units).
function toIndexes(code, offsets) {
  if (Buffer.byteLength(code) === code.length) return offsets;
  const out = new Array(offsets.length);
  let k = 0;
  let byte = 0;
  for (let i = 0; i <= code.length && k < offsets.length; i++) {
    while (k < offsets.length && offsets[k] <= byte) out[k++] = i;
    const c = code.charCodeAt(i);
    if (c < 0x80) byte += 1;
    else if (c < 0x800) byte += 2;
    else if (c >= 0xd800 && c < 0xdc00 && (code.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
      byte += 4;
      i++;
    } else byte += 3;
  }
  while (k < offsets.length) out[k++] = code.length;
  return out;
}

// The compiler's edits in string indexes: {s, e, text, reused}, `reused` holding [start in
// text, source start, length] for source text the compiler put into the replacement as it is.
function editsOf(result, source) {
  const { list, texts } = result.edits;
  const edits = [];
  const offsets = [];
  for (let i = 0, k = 0; i < list.length; k++) {
    const n = list[i + 2];
    const reused = [];
    for (let j = 0; j < n; j++) reused.push(list.slice(i + 3 + 3 * j, i + 6 + 3 * j));
    edits.push({ s: list[i], e: list[i + 1], text: texts[k], reused });
    offsets.push(list[i], list[i + 1]);
    i += 3 + 3 * n;
  }
  // ASCII throughout: bytes are indexes.
  if (Buffer.byteLength(source) === source.length && edits.every((ed) => Buffer.byteLength(ed.text) === ed.text.length)) return edits;
  const idx = toIndexes(source, offsets);
  const sources = [...new Set(edits.flatMap((ed) => ed.reused.map((r) => r[1])))].sort((a, b) => a - b);
  const fromIdx = new Map(toIndexes(source, sources).map((v, i) => [sources[i], v]));
  edits.forEach((ed, k) => {
    ed.s = idx[2 * k];
    ed.e = idx[2 * k + 1];
    ed.reused = ed.reused.map(([o, from, n]) => {
      const [a, b] = toIndexes(ed.text, [o, o + n]);
      return [a, fromIdx.get(from), b - a];
    });
  });
  return edits;
}

const LISTS = new Set(['Program', 'BlockStatement', 'StaticBlock', 'TSModuleBlock']);

function visitorKeys(node) {
  return babelTypes.VISITOR_KEYS[node.type] || [];
}

let babelTypes;

function forEachChild(n, fn) {
  for (const key of visitorKeys(n)) {
    const v = n[key];
    if (Array.isArray(v)) {
      for (const c of v) if (c != null && typeof c.type === 'string') fn(c);
    } else if (v != null && typeof v.type === 'string') fn(v);
  }
}

// Whether a child node holds the edit: an insertion only strictly inside it, so an insertion
// between statements belongs to their list.
function holds(n, s, e) {
  return n != null && typeof n.type === 'string' && n.start != null && (s === e ? n.start < s && s < n.end : n.start <= s && e <= n.end);
}

// A list element's path. `path.get('list.i')` makes Babel build a path for every element of the
// list first, which makes edits in a long list quadratic.
function child(path, key, index) {
  if (index == null) return path.get(key);
  const NodePath = path.constructor;
  if (typeof NodePath.get !== 'function') return path.get(`${key}.${index}`);
  return NodePath.get({ parentPath: path, parent: path.node, container: path.node[key], listKey: key, key: index }).setContext(path.context);
}

// The path of the node that holds [s, e) most tightly, for one plan (the AST does not change
// while it locates). Usually one child holds it. hermes-parser gives the nodes it builds when it
// lowers Flow syntax (a component's forwardRef wrapper) the whole construct's range, so several
// can: the chain to the smallest node wins, then the deepest. A list whose elements are in source
// order is searched by bisection, so a file with thousands of calls in one array stays linear.
function locator(root) {
  const ordered = new WeakMap();
  const inOrder = (list) => {
    let known = ordered.get(list);
    if (known === undefined) {
      known = true;
      for (let i = 0; i < list.length && known; i++) {
        const c = list[i];
        if (c == null || typeof c.type !== 'string' || c.start == null) known = false;
        else if (i > 0 && (c.start < list[i - 1].start || c.end < list[i - 1].end)) known = false;
      }
      ordered.set(list, known);
    }
    return known;
  };
  return (s, e) => {
    const better = (a, b) => (a.size !== b.size ? a.size < b.size : a.depth > b.depth);
    const tightest = (node) => {
      let best = null;
      const consider = (c, step) => {
        if (!holds(c, s, e)) return;
        const below = tightest(c);
        const cand = below.steps.length > 0 ? { size: below.size, depth: below.depth + 1, steps: [step, ...below.steps] } : { size: c.end - c.start, depth: 1, steps: [step] };
        if (best == null || better(cand, best)) best = cand;
      };
      for (const key of visitorKeys(node)) {
        const v = node[key];
        if (!Array.isArray(v)) {
          consider(v, [key]);
          continue;
        }
        let i = 0;
        if (inOrder(v)) {
          // Elements before the first one ending at or after `s` cannot hold it, nor can any
          // starting after `s`.
          let hi = v.length;
          while (i < hi) {
            const mid = (i + hi) >> 1;
            if (v[mid].end < s) i = mid + 1;
            else hi = mid;
          }
          for (; i < v.length && v[i].start <= s; i++) consider(v[i], [key, i]);
        } else {
          for (; i < v.length; i++) consider(v[i], [key, i]);
        }
      }
      return best ?? { size: Infinity, depth: 0, steps: [] };
    };
    let p = root;
    for (const [key, index] of tightest(root.node).steps) p = child(p, key, index);
    return p;
  };
}

class Unplaceable extends Error {}

// `text` with its source runs: [start, end, source start] for the copied runs, `reused` ones too.
function splice(source, from, to, edits) {
  let text = '';
  const runs = [];
  let at = from;
  const copy = (end) => {
    if (end > at) runs.push([text.length, text.length + end - at, at]);
    text += source.slice(at, end);
  };
  for (const ed of edits) {
    copy(ed.s);
    for (const [o, src, n] of ed.reused) runs.push([text.length + o, text.length + o + n, src]);
    text += ed.text;
    at = ed.e;
  }
  copy(to);
  return { text, runs };
}

// Parses the new text of a node in its slot, as the nodes that replace it, or null when this
// kind of slot is not handled (the caller then rewrites the parent).
function parseSlot(path, text, snippet) {
  const { parser } = babelDeps();
  const t = babelTypes;
  const node = path.node;
  const parseExpression = (code) => checkSnippet(parser.parseExpression(code, snippet));
  if (t.isStatement(node)) {
    const nodes = parseStatements(text, snippet);
    if (path.listKey == null && nodes.length !== 1) return null;
    return { nodes, offset: 0 };
  }
  if (isExpressionSlot(node)) {
    const offset = leadLength(text);
    return { nodes: [parseExpression(text.slice(offset))], offset };
  }
  if (isAttribute(node)) {
    const prefix = '<x ';
    try {
      return { nodes: parseExpression(`${prefix}${text} />`).openingElement.attributes, offset: -prefix.length };
    } catch {
      // A JSX string cannot hold the escapes Babel's printer gives an attribute's string (a debug
      // path with a quote in it): read those as JS strings. Positions then move, so nothing is
      // put back from the source.
      const attrs = parseExpression(`${prefix}${jsStringAttributes(text)} />`).openingElement.attributes;
      for (const a of attrs) {
        if (a.type === 'JSXAttribute' && a.value != null && a.value.type === 'JSXExpressionContainer' && a.value.expression.type === 'StringLiteral') a.value = t.stringLiteral(a.value.expression.value);
      }
      return { nodes: attrs, offset: -Infinity };
    }
  }
  if ((t.isObjectProperty(node) || t.isObjectMethod(node) || t.isSpreadElement(node)) && t.isObjectExpression(path.parent)) {
    const prefix = '({';
    return { nodes: parseExpression(`${prefix}${text}})`).properties, offset: -prefix.length };
  }
  if (t.isVariableDeclarator(node)) {
    const prefix = 'var ';
    return { nodes: checkSnippet(parser.parse(`${prefix}${text};`, snippet)).program.body[0].declarations, offset: -prefix.length };
  }
  return null;
}

// The length of the `;` (and space before it) the compiler puts before a replacement that starts
// a statement.
function leadLength(text) {
  const lead = text.match(/^\s*;/);
  return lead ? lead[0].length : 0;
}

const isAttribute = (node) => babelTypes.isJSXAttribute(node) || babelTypes.isJSXSpreadAttribute(node);
// An expression the compiler's text can replace (not the empty expression of `{}` in JSX).
const isExpressionSlot = (node) => babelTypes.isExpression(node) && !babelTypes.isJSXEmptyExpression(node);

// `a="x\"y"` as `a={"x\"y"}`.
function jsStringAttributes(text) {
  let out = '';
  let i = 0;
  while (i < text.length) {
    if (text[i] === '=' && text[i + 1] === '"') {
      let j = i + 2;
      while (j < text.length && text[j] !== '"') j += text[j] === '\\' ? 2 : 1;
      out += `={${text.slice(i + 1, j + 1)}}`;
      i = j + 1;
    } else out += text[i++];
  }
  return out;
}

// The original nodes under `root` that lie in the source ranges of `runs`, by start: they go
// back where the new text holds the source's own text.
function indexNodes(root, runs) {
  const byStart = new Map();
  if (runs.length === 0) return byStart;
  const ranges = runs.map(([a, b, src]) => [src, src + (b - a)]);
  const visit = (n) => {
    if (n.start == null || !ranges.some(([s, e]) => n.start < e && s < n.end)) return;
    const list = byStart.get(n.start);
    if (list == null) byStart.set(n.start, [n]);
    else list.push(n);
    forEachChild(n, visit);
  };
  visit(root);
  return byStart;
}

// Replaces nodes of the parsed text that cover source text with the source's own nodes (their
// positions and comments come along), and gives the rest no position and no comments, as
// Babel's plugin builds its replacements. A position in the parse plus `shift` is one in the text.
// With `place` (a parse of the text at its place in the file), the rest that start in source
// text take their place in the file from it, and only nodes in generated text lose theirs.
function adopt(nodes, runs, shift, byStart, place = null) {
  const used = new Set();
  const original = (n) => {
    if (n.start == null) return null;
    const s = n.start + shift;
    const e = n.end + shift;
    for (const [a, b, src] of runs) {
      if (a <= s && e <= b) {
        const list = byStart.get(src + (s - a));
        if (list == null) return null;
        for (const o of list) {
          // hermes-parser gives the names it makes for a lowered component the component's range
          // (`Drawer` and `Drawer_withRef`): names must match too.
          if (o.end === src + (e - a) && o.type === n.type && o.name === n.name) {
            if (!used.has(o)) {
              used.add(o);
              return o;
            }
            return babelTypes.cloneNode(o, true, false, true);
          }
        }
        return null;
      }
    }
    return null;
  };
  const visit = (n) => {
    if (place == null || !place(n)) {
      n.loc = null;
      n.start = undefined;
      n.end = undefined;
      if (n.extra != null && n.extra.parenthesized) n.extra = { ...n.extra, parenthesized: undefined, parenStart: undefined };
    }
    for (const k of visitorKeys(n)) {
      const v = n[k];
      if (Array.isArray(v)) {
        for (let i = 0; i < v.length; i++) {
          if (v[i] == null || typeof v[i].type !== 'string') continue;
          const o = original(v[i]);
          if (o != null) v[i] = o;
          else visit(v[i]);
        }
      } else if (v != null && typeof v.type === 'string') {
        const o = original(v);
        if (o != null) n[k] = o;
        else visit(v);
      }
    }
  };
  return nodes.map((n) => {
    const o = original(n);
    if (o != null) return o;
    visit(n);
    return n;
  });
}

// Applies `edits` (sorted, not overlapping) to the program at `programPath`, whose positions
// are those of `source`.
function applyEdits(programPath, source, edits, snippet, file) {
  let steps;
  try {
    steps = plan(programPath, source, edits, snippet, file);
  } catch {
    // The whole program at once, by the same last resort.
    steps = [{ at: 0, apply: planStatementEdit(programPath, source, 0, source.length, edits, file) }];
  }
  for (const step of steps) step.apply();
}

// What to do for each edit, before anything changes: the steps, later edits first, so the
// positions of earlier statements stay valid.
function plan(programPath, source, edits, snippet, file) {
  // Each edit goes to the node that holds it most tightly. A statement list takes insertions
  // between its statements and the removal of whole ones.
  const groups = [];
  const byNode = new Map();
  const locate = locator(programPath);
  for (const ed of edits) {
    const path = locate(ed.s, ed.e);
    const list = LISTS.has(path.node.type);
    if (!list && byNode.has(path.node)) {
      byNode.get(path.node).edits.push(ed);
      continue;
    }
    const g = { path, edits: [ed], list };
    if (!list) byNode.set(path.node, g);
    groups.push(g);
  }
  // An edit inside another edit's node is rewritten with that node: each group goes to its
  // outermost ancestor that another edit located.
  const owners = groups.filter((g) => !g.list);
  const roots = [];
  for (const g of groups) {
    let owner = null;
    for (let p = g.list ? g.path : g.path.parentPath; p != null; p = p.parentPath) {
      const o = byNode.get(p.node);
      if (o != null && owners.includes(o)) owner = o;
    }
    if (owner == null) roots.push(g);
    else (owner.absorbed ??= []).push(g);
  }
  for (const g of roots) {
    for (const a of g.absorbed || []) g.edits.push(...a.edits);
    g.edits.sort((a, b) => a.s - b.s || a.e - b.e);
  }
  planExpressions(roots, source, snippet);
  for (const g of roots) {
    g.plan ??= g.list ? planListEdit(g.path, source, g.edits[0], snippet) : planNodeEdit(g.path, source, g.edits, snippet);
  }
  // Edits no snippet parse places go with every other edit in their top-level statements.
  const body = programPath.node.body;
  const regions = [];
  for (const g of roots) {
    if (g.plan.top === undefined) continue;
    if (g.plan.top == null) throw new Unplaceable('no statement');
    const node = g.plan.top.node;
    let from = Math.min(node.start, g.edits[0].s);
    let to = Math.max(node.end, ...g.edits.map((ed) => ed.e));
    // hermes-parser gives one lowered component several statements with its range.
    for (const st of body) if (st.start != null && st.start < to && from < st.end) [from, to] = [Math.min(from, st.start), Math.max(to, st.end)];
    regions.push([from, to]);
  }
  regions.sort((a, b) => a[0] - b[0]);
  const merged = [];
  for (const r of regions) {
    const last = merged[merged.length - 1];
    if (last != null && r[0] < last[1]) last[1] = Math.max(last[1], r[1]);
    else merged.push([...r]);
  }
  const steps = [];
  for (const [from, to] of merged) {
    const inside = roots.filter((g) => g.edits.every((ed) => from <= ed.s && ed.e <= to && !(ed.s === ed.e && (ed.s === from || ed.s === to))));
    for (const g of inside) g.done = true;
    const all = inside.flatMap((g) => g.edits).sort((a, b) => a.s - b.s || a.e - b.e);
    steps.push({ at: from, order: edits.indexOf(all[0]), apply: planStatementEdit(programPath, source, from, to, all, file) });
  }
  for (const g of roots) if (!g.done) steps.push({ at: g.edits[0].s, order: edits.indexOf(g.edits[0]), apply: g.plan.apply });
  // At one place, later edits first too: insertions there then keep their order.
  return steps.sort((a, b) => b.at - a.at || b.order - a.order);
}

// A snippet of a class body can use the class's private names (`this.#on()` in a props() call).
// Out of the class they are the one error a snippet may have: anything else throws.
function checkSnippet(ast) {
  const bad = (ast.errors || []).find((e) => e.reasonCode !== 'InvalidPrivateFieldResolution');
  if (bad != null) throw bad;
  return ast;
}

function parseStatements(text, snippet) {
  const program = checkSnippet(babelDeps().parser.parse(text, snippet)).program;
  // A snippet that starts with a string would read it as a directive.
  if (program.directives.length > 0) throw new Unplaceable('directive in a snippet');
  // The compiler's `;` that keeps spliced text from joining the statement before it.
  return program.body.filter((n) => n.type !== 'EmptyStatement');
}

// An edit between statements of a list, or over whole ones.
function planListEdit(listPath, source, ed, snippet) {
  const list = listPath.node.body;
  const covered = [];
  let at = list.length;
  for (let i = 0; i < list.length; i++) {
    const st = list[i];
    if (st.end <= ed.s && !(st.start >= ed.s && ed.s < ed.e)) continue;
    if (st.start >= ed.e) {
      at = i;
      break;
    }
    if (ed.s <= st.start && st.end <= ed.e) covered.push(i);
    else return { top: topStatement(listPath) };
  }
  // A replacement here covers whole statements and the white space between them.
  if (ed.s < ed.e) {
    const gaps = [ed.s, ...covered.flatMap((i) => [list[i].start, list[i].end]), ed.e];
    for (let k = 0; k < gaps.length; k += 2) if (source.slice(gaps[k], gaps[k + 1]).trim() !== '') return { top: topStatement(listPath) };
  }
  const { text, runs } = splice(source, ed.s, ed.e, [ed]);
  let nodes;
  try {
    nodes = text.trim() === '' ? [] : adopt(parseStatements(text, snippet), runs, 0, new Map());
  } catch {
    return { top: topStatement(listPath) };
  }
  for (const n of nodes) {
    // @babel/helper-module-imports marks the import it adds for Babel's block hoisting (the
    // final sort puts it above unmarked statements), and a script's interop helper prints
    // compact, as Babel's helpers do.
    if (n.type === 'ImportDeclaration' && n.specifiers.length > 0 && n.specifiers[0].type !== 'ImportNamespaceSpecifier') n._blockHoist = 3;
    if (n.type === 'FunctionDeclaration' && n.id != null && n.id.name.startsWith('_interopRequireDefault')) n._compact = true;
  }
  return { apply: () => applyList(listPath, covered, at, nodes) };
}

function applyList(listPath, covered, at, nodes) {
  const list = listPath.node.body;
  if (covered.length > 0) {
    const paths = covered.map((i) => child(listPath, 'body', i));
    forgetBindings(paths[0]);
    if (nodes.length > 0) {
      for (const p of paths.slice(1).reverse()) p.remove();
      track(paths[0].replaceWithMultiple(nodes));
    } else {
      for (const p of paths.reverse()) p.remove();
    }
    return;
  }
  if (nodes.length === 0) return;
  track(at < list.length ? child(listPath, 'body', at).insertBefore(nodes) : listPath.pushContainer('body', nodes));
}

// The edits that replace an expression or JSX attributes, parsed in one go (a parse costs more
// than its text): `[(a\n), <x b\n/>, ...]`. Each element replaces its node. Nothing is planned
// when the batch does not parse.
function planExpressions(groups, source, snippet) {
  const batch = [];
  for (const g of groups) {
    const node = g.path.node;
    const attribute = isAttribute(node);
    if (g.list || !(attribute || isExpressionSlot(node))) continue;
    if (node.start == null || node.start > g.edits[0].s || node.end < Math.max(...g.edits.map((ed) => ed.e))) continue;
    const { text, runs } = splice(source, node.start, node.end, g.edits);
    const lead = attribute ? 0 : leadLength(text);
    batch.push({ g, attribute, text: text.slice(lead), runs, lead });
  }
  if (batch.length < 2) return;
  let code = '[';
  for (const b of batch) {
    code += b.attribute ? '<x ' : '(';
    b.at = code.length;
    code += b.attribute ? `${b.text}\n/>,` : `${b.text}\n),`;
  }
  code += ']';
  let elements;
  try {
    elements = checkSnippet(babelDeps().parser.parseExpression(code, snippet)).elements;
  } catch {
    return;
  }
  if (elements.length !== batch.length) return;
  batch.forEach((b, i) => {
    const parsed = b.attribute ? elements[i].openingElement.attributes : [elements[i]];
    const nodes = adopt(parsed, b.runs, b.lead - b.at, indexNodes(b.g.path.node, b.runs));
    b.g.plan = { apply: () => replaceWith(b.g.path, nodes) };
  });
}

// The top-level statement a path is in, or null for the program.
function topStatement(path) {
  let top = null;
  for (let p = path; !p.isProgram(); p = p.parentPath) top = p;
  return top;
}

// Edits inside one node: the node's text with the edits spliced in, parsed in its slot, or in
// the slot of the nearest ancestor where it parses.
function planNodeEdit(path, source, edits, snippet) {
  const first = edits[0].s;
  const last = Math.max(...edits.map((ed) => ed.e));
  for (let p = path; !p.isProgram(); p = p.parentPath) {
    const node = p.node;
    if (node.start == null || node.end == null || node.start > first || node.end < last) continue;
    const { text, runs } = splice(source, node.start, node.end, edits);
    let parsed;
    try {
      parsed = parseSlot(p, text, snippet);
    } catch {
      parsed = null;
    }
    if (parsed == null) continue;
    const nodes = adopt(parsed.nodes, runs, parsed.offset, indexNodes(node, runs));
    if (nodes.length > 1 && p.listKey == null) continue;
    return { apply: () => replaceWith(p, nodes) };
  }
  return { top: topStatement(path) };
}

function replaceWith(p, nodes) {
  forgetBindings(p);
  if (nodes.length === 0) p.remove();
  else if (nodes.length === 1 && p.listKey == null) track(p.replaceWith(nodes[0]));
  else if (p.listKey != null) track(p.replaceWithMultiple(nodes));
  else throw new Unplaceable('several nodes for one slot');
}

// The last resort for edits no snippet parse places (syntax only the file's own parser reads,
// such as Flow's match expressions under hermes-parser): the top-level statements around them,
// parsed with the file's parser at their place in the file (the text before them blanked), so
// nodes it cannot adopt keep positions in the file. hermes-parser gives one lowered component
// several statements with its range: they go together.
function planStatementEdit(programPath, source, from, to, edits, file) {
  const body = programPath.node.body;
  const keys = [];
  for (let i = 0; i < body.length; i++) if (body[i].start != null && from <= body[i].start && body[i].end <= to) keys.push(i);
  const { text, runs } = splice(source, from, to, edits.map((ed) => keepLines(source, ed)));
  const padded = source.slice(0, from).replace(/[^\n\r]/g, ' ') + text;
  const nodes = parseFile(padded, file).program.body;
  sameGeneratedNames(keys.map((i) => body[i]), nodes);
  const byStart = new Map();
  for (const i of keys) for (const [k, v] of indexNodes(body[i], runs)) byStart.set(k, [...(byStart.get(k) || []), ...v]);
  const shifted = runs.map(([a, b, src]) => [a + from, b + from, src]);
  const toSource = (i, end) => {
    for (const [a, b, src] of shifted) if (a <= i && (end ? i <= b : i < b)) return src + (i - a);
    return null;
  };
  const position = positionIn(source);
  const place = (n) => {
    const start = n.start == null ? null : toSource(n.start, false);
    if (start == null) return false;
    const end = toSource(n.end, true) ?? start;
    n.start = start;
    n.end = Math.max(start, end);
    n.loc = { ...n.loc, start: position(n.start), end: position(n.end) };
    return true;
  };
  const adopted = adopt(nodes, shifted, 0, byStart, place);
  if (keys.length === 0) return () => track(programPath.pushContainer('body', adopted));
  return () => {
    const paths = keys.map((i) => child(programPath, 'body', i));
    for (const q of paths.slice(1).reverse()) q.remove();
    replaceWith(paths[0], adopted);
  };
}

// The edit with as many lines as the text it replaces, so the nodes after it keep their lines:
// line breaks added after it, or taken out of its generated text (outside source text it reused,
// the only place a string can hold one).
function keepLines(source, ed) {
  const lines = (t) => t.split('\n').length - 1;
  let missing = lines(source.slice(ed.s, ed.e)) - lines(ed.text);
  if (missing >= 0) return missing > 0 ? { ...ed, text: ed.text + '\n'.repeat(missing) } : ed;
  const chars = [...ed.text];
  for (let i = 0, u = 0; i < chars.length && missing < 0; u += chars[i].length, i++) {
    if (chars[i] === '\n' && !ed.reused.some(([o, , n]) => o <= u && u < o + n)) {
      chars[i] = ' ';
      missing++;
    }
  }
  return { ...ed, text: chars.join('') };
}

// index -> Babel's {line, column, index} in `source`.
function positionIn(source) {
  const starts = [0];
  for (let i = 0; i < source.length; i++) if (source.charCodeAt(i) === 10) starts.push(i + 1);
  return (index) => {
    let lo = 0;
    let hi = starts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (starts[mid] <= index) lo = mid;
      else hi = mid - 1;
    }
    return { line: lo + 1, column: index - starts[lo], index };
  };
}

// hermes-parser numbers the names it makes when it lowers Flow syntax (`$$gen$m0`) per parse:
// the statements parsed again take the names they had.
function sameGeneratedNames(before, after) {
  const names = (roots) => {
    const out = [];
    for (const r of roots) {
      babelTypes.traverseFast(r, (n) => {
        if (n.type === 'Identifier' && n.name.startsWith('$$gen$') && !out.includes(n.name)) out.push(n.name);
      });
    }
    return out;
  };
  const was = names(before);
  const now = names(after);
  if (was.length !== now.length || was.every((n, i) => n === now[i])) return;
  const rename = new Map(now.map((n, i) => [n, was[i]]));
  for (const r of after) {
    babelTypes.traverseFast(r, (n) => {
      if (n.type === 'Identifier' && rename.has(n.name)) n.name = rename.get(n.name);
    });
  }
}

// `code` parsed with the file's own parser (hermes-parser for one, with Flow on throughout: the
// blanked text has no @flow comment).
function parseFile(code, file) {
  const plugin = hermesPlugin(file);
  const hermes = plugin != null ? hermesParser(file) : null;
  if (hermes != null) return hermes.parse(code, { ...(plugin.options || {}), babel: true, flow: 'all', sourceType: sourceTypeOf(file) });
  return babelDeps().parser.parse(code, parserOptions(file, parserPlugins(file)));
}

// The bindings a replaced declaration made: its replacement declares them again (a new class
// scope registers its name as Babel builds it, which would otherwise be a duplicate).
function forgetBindings(p) {
  if (!p.isDeclaration() && !p.isStatement()) return;
  for (const name of Object.keys(babelTypes.getBindingIdentifiers(p.node, false, true))) {
    const b = p.scope.getBinding(name);
    if (b != null && b.identifier != null && b.path.node != null && p.node.start != null && b.identifier.start >= p.node.start && b.identifier.end <= p.node.end) b.scope.removeBinding(name);
  }
}

// Babel's plugin does not re-crawl the scope after its edits, and neither does the adapter (a
// crawl costs a whole traversal). New declarations get bindings, so later plugins' generated
// names avoid them, and names the new code reads count as references (TypeScript's import
// elision keeps an import that is still read, the injected runtime's among them).
function track(paths) {
  const t = babelTypes;
  for (const p of [].concat(paths ?? [])) {
    if (p.node == null) continue;
    const scope = p.scope;
    if (p.parentPath != null && LISTS.has(p.parent.type) && (p.isVariableDeclaration() || p.isFunctionDeclaration() || p.isClassDeclaration() || p.isImportDeclaration())) {
      const target = p.isVariableDeclaration() && p.node.kind === 'var' ? scope.getFunctionParent() || scope.getProgramParent() : scope;
      if (Object.keys(t.getBindingIdentifiers(p.node)).every((n) => target.getOwnBinding(n) == null)) target.registerDeclaration(p);
    }
    const walk = (n) => {
      if (n !== p.node && n.loc != null) return;
      if (n.type === 'Identifier') {
        const b = scope.getBinding(n.name);
        if (b != null) b.reference(p);
      }
      forEachChild(n, walk);
    };
    walk(p.node);
  }
}

// ---------------------------------------------------------------- import elision

// Babel's plugin compiles later than oxs. A later plugin's Program enter in the same pass
// (TypeScript's import elision) still sees every reference the source had. After the edits, an
// import that only fed stylex.create (a .stylex tokens import) has no references, so TypeScript
// would drop it, and with it the bundler's path to the tokens' CSS. So imports referenced in the
// source but not now get a stand-in statement that references them, `(a, b);`, at the end of the
// body. It is removed when the first statement is visited, which is after every Program enter.
const HELD = '__oxs_held_imports__';

function referencedImports(path) {
  const names = [];
  for (const stmt of path.node.body) {
    if (stmt.type !== 'ImportDeclaration') continue;
    for (const spec of stmt.specifiers) {
      const binding = path.scope.getBinding(spec.local.name);
      // References in types do not count: TypeScript elides an import used only there.
      if (binding != null && binding.referencePaths.some((ref) => !isInType(ref))) names.push(spec.local.name);
    }
  }
  return names;
}

// @babel/plugin-transform-typescript's test for a reference its import elision ignores.
function isInType(ref) {
  switch (ref.parent.type) {
    case 'TSTypeReference':
    case 'TSExpressionWithTypeArguments':
    case 'TSInterfaceHeritage':
    case 'TSClassImplements':
    case 'TSTypeQuery':
      return true;
    case 'TSQualifiedName':
      return ref.parentPath.findParent((p) => p.type !== 'TSQualifiedName').type !== 'TSImportEqualsDeclaration';
    case 'ExportSpecifier':
      return ref.parent.exportKind === 'type' || ref.parentPath.parent.exportKind === 'type';
    default:
      return false;
  }
}

function holdImports(path, names) {
  const t = babelTypes;
  const wanted = new Set(names);
  const held = [];
  for (const stmt of path.node.body) {
    if (stmt.type !== 'ImportDeclaration' || stmt.importKind === 'type') continue;
    for (const spec of stmt.specifiers) {
      if (spec.importKind !== 'type' && wanted.has(spec.local.name)) held.push(spec.local.name);
    }
  }
  if (held.length === 0) return null;
  const ids = held.map((name) => t.identifier(name));
  const stmt = t.expressionStatement(ids.length === 1 ? ids[0] : t.sequenceExpression(ids));
  path.node.body.push(stmt);
  return stmt;
}

function releaseImports(programPath, stmt) {
  const held = programPath.get('body').findLast((p) => p.node === stmt);
  if (held != null) held.remove();
}

// ---------------------------------------------------------------- errors

function toBabelError(error, file) {
  if (error == null || typeof error !== 'object') return error;
  // An imported file's syntax error already has that file's frame and position.
  if (error.code === 'BABEL_PARSE_ERROR') return error;
  const message = String(error.message ?? error);
  const loc = error.loc;
  let wrapped;
  if (loc && typeof loc.line === 'number') {
    const start = { line: loc.line, column: loc.column ?? 0 };
    wrapped = file.buildCodeFrameError({ loc: { start, end: error.endLoc ?? start } }, message, SyntaxError);
  } else {
    wrapped = new SyntaxError(message);
  }
  if (error.code != null) wrapped.code = error.code;
  return wrapped;
}

// A lookup of a reprint's mappings: (line, column) in the print -> the last mapping at or before
// it on its line, or null.
function mappingAt(mappings) {
  const byLine = [];
  for (const m of mappings) if (m.original != null) (byLine[m.generated.line] ??= []).push(m);
  for (const list of byLine) if (list != null) list.sort((x, y) => x.generated.column - y.generated.column);
  return (line, column) => {
    let best = null;
    for (const m of byLine[line] ?? []) {
      if (m.generated.column > column) break;
      best = m;
    }
    return best;
  };
}

// An error in a reprint, at the file's position its mappings give (none without one).
function inFile(error, mappings) {
  const lookup = mappingAt(mappings);
  const at = (loc) => {
    const m = loc == null || typeof loc.line !== 'number' ? null : lookup(loc.line, loc.column ?? 0);
    return m == null ? null : { line: m.original.line, column: m.original.column };
  };
  const loc = at(error.loc);
  return { message: error.message, code: error.code, loc, endLoc: loc == null ? null : at(error.endLoc) };
}

function logError(line) {
  // Babel logs `console.error('[@stylexjs/babel-plugin]', message)`.
  if (line.startsWith(`${PREFIX} `)) console.error(PREFIX, line.slice(PREFIX.length + 1));
  else console.error(line);
}

// Debug data (`file:line` on namespaces and data-style-src) of a reprint: the compiler maps the
// printed lines back through the generator's mappings, as Babel's nodes keep the file's lines.
function lineMapOf(printMap, options) {
  if (printMap == null || !(options.debug || options.dev)) return undefined;
  const out = [];
  for (const m of printMap) {
    if (m.original == null) continue;
    out.push(m.generated.line, m.generated.column, m.original.line);
  }
  return out.length > 0 ? out : undefined;
}

// ---------------------------------------------------------------- the plugin

// The program's text: the file's own, or (after an earlier plugin edited the AST) a print of it
// with the file's lines, which then replaces the program so positions match the text.
function sourceOf(path, state) {
  const file = state.file;
  if (!mayBeEdited(state)) return { code: file.code };
  let original = null;
  try {
    original = parseOriginal(file).program;
  } catch {}
  if (original != null && sameTree(original, path.node)) return { code: file.code };
  return printOf(path, file);
}

function printOf(path, file) {
  const printed = babelDeps().generate(path.node, { comments: true, retainLines: true, sourceMaps: true, sourceFileName: (file.opts.generatorOpts && file.opts.generatorOpts.sourceFileName) || 'unknown' }, file.code);
  return { code: printed.code, printed };
}

function aloneInPass(state) {
  const pass = passesOf(state.file.opts).find((plugins) => plugins.some((p) => p.key === state.key)) || [];
  return pass.every((p) => p.key === state.key || Object.keys(p.visitor || {}).every((k) => k[0] === '_'));
}

// Nodes parsed from a reprint take the file's lines and columns from the reprint's mappings (the
// last mark at or before their start on its line), so later plugins (the JSX development
// transform, coverage) and the source map read the file's positions. A node on a line with no
// mark gets none.
function toFileLines(program, mappings, source) {
  const lookup = mappingAt(mappings);
  const lengths = source.split('\n').map((l) => l.length);
  const at = (pos) => {
    const best = lookup(pos.line, pos.column);
    if (best == null) return null;
    const line = best.original.line;
    return { ...pos, line, column: Math.min(best.original.column + (pos.column - best.generated.column), lengths[line - 1] ?? 0) };
  };
  babelTypes.traverseFast(program, (n) => {
    if (n.loc == null || n.loc.start == null) return;
    const start = at(n.loc.start);
    if (start == null) {
      n.loc = null;
      return;
    }
    n.loc = { ...n.loc, start, end: (n.loc.end && at(n.loc.end)) ?? start };
  });
}

function swapProgram(path, file, program, comments) {
  path.node.body = program.body;
  path.node.directives = program.directives;
  path.node.interpreter = program.interpreter ?? path.node.interpreter;
  path.node.innerComments = program.innerComments;
  path.node.leadingComments = program.leadingComments;
  path.node.trailingComments = program.trailingComments;
  file.ast.comments = comments;
}

// Compiles the program's text (`source`, from sourceOf). Returns the result and the text it
// compiled, with the print it came from if any. Throws what Babel's plugin would, after the
// option diagnostics.
function compileProgram(path, file, options, hermes, source) {
  let { code, printed } = source;
  // Babel's Flow plugin and hermes-parser read `f<T>(x)` as a call only in a file with an @flow
  // comment. A print can lose it (flow-strip-types removes it), so a print of such a file
  // compiles as Flow `all`.
  const plugins = () => {
    const own = parserOptsOf(file).plugins || [];
    if (printed == null || own.some((p) => pluginName(p) === 'typescript') || !/@flow\b/.test(file.code)) return own;
    const flow = own.find((p) => pluginName(p) === 'flow');
    return [...own.filter((p) => p !== flow), ['flow', { ...(Array.isArray(flow) ? flow[1] : {}), all: true }]];
  };
  const compile = () => transformInBabel(options, code, file.opts.filename, plugins(), undefined, printed != null ? lineMapOf(printed.rawMappings, options) : undefined);
  try {
    try {
      return { result: compile(), code, printed };
    } catch (error) {
      // hermes-parser reads some Flow the compiler's own lowering rejects (a key repeated in
      // a match pattern): Babel's AST has it lowered already, so its print compiles.
      if (printed != null || error instanceof HostThrow || !hermes) throw error;
      const first = [code, printed];
      ({ code, printed } = printOf(path, file));
      try {
        return { result: compile(), code, printed };
      } catch (again) {
        // The same error, placed on Babel's AST (hermes-parser's positions), else the first.
        if (again instanceof HostThrow || String(again.message) !== String(error.message)) {
          [code, printed] = first;
          throw error;
        }
        throw again;
      }
    }
  } catch (error) {
    // Babel logs its option diagnostics before it visits the file, so they show even when the
    // file then throws.
    let lines = [];
    try {
      lines = optionErrors(options);
    } catch {}
    for (const line of lines) logError(line);
    // A callback's throw goes out as thrown. Babel adds the file name.
    if (error instanceof HostThrow) throw error.value;
    throw toBabelError(printed == null ? error : inFile(error, printed.rawMappings), file);
  }
}

function stylexOxsPlugin(api, rawOptions) {
  babelTypes = api.types;
  return {
    name: 'stylex',
    visitor: {
      Program: {
        enter(path, state) {
          const file = state.file;
          const source = sourceOf(path, state);
          // Babel reads the plugin options for every file, so changes made in place count.
          const options = { ...(state.opts ?? rawOptions ?? {}), __oxsEdits: true };
          // A file Babel parsed as a script (sourceType 'script', or 'unambiguous' without
          // import/export) allows legacy octal literals and `with`: parse it as a script too.
          if (path.node.sourceType === 'script') options.__oxsScript = true;
          // hermes-parser applies no strict-mode or module checks, so neither does the compiler.
          const hermes = hermesPlugin(file) != null;
          if (hermes) options.__oxsHermesParsed = true;
          const { result, code, printed } = compileProgram(path, file, options, hermes, source);
          for (const line of result.errors) logError(line);
          for (const w of result.warnings) console.warn(w);
          file.metadata.stylex = result.metadata.stylex;
          if (result.code === code) return;
          const snippet = snippetOptions(parserPlugins(file), path.node.sourceType === 'script' ? 'script' : 'module');
          const wasReferenced = referencedImports(path);
          let placed = false;
          if (result.edits != null) {
            try {
              if (printed != null) {
                const ast = parseWhole(code, file);
                swapProgram(path, file, ast.program, ast.comments);
              }
              applyEdits(path, code, editsOf(result, code), snippet, file);
              placed = true;
            } catch (e) {
              if (!(e instanceof Unplaceable) && !(e instanceof SyntaxError)) throw e;
            }
          }
          if (!placed) {
            // The compiled text whole (the compiler could not place its edits in the file).
            const ast = parseWhole(result.code, file);
            swapProgram(path, file, ast.program, ast.comments);
          }
          if (printed != null) toFileLines(path.node, printed.rawMappings, file.code);
          // Alone in its pass, no later Program enter can see the imports, and the plugin has
          // nothing left to visit.
          const alone = aloneInPass(state);
          const held = wasReferenced.length > 0 && !alone ? holdImports(path, wasReferenced) : null;
          if (held != null) state.set(HELD, held);
          // The whole program changed: its scope starts over.
          if (!placed || printed != null) path.scope.crawl();
          if (alone) path.skip();
        },
        exit(path, state) {
          if (state.get(HELD)) {
            releaseImports(path, state.get(HELD));
            state.set(HELD, null);
          }
        },
      },
      'Statement|Directive'(path, state) {
        const held = state.get(HELD);
        if (held) {
          state.set(HELD, null);
          releaseImports(path.findParent((p) => p.isProgram()), held);
        }
      },
    },
  };
}

stylexOxsPlugin.processStylexRules = processStylexRules;
stylexOxsPlugin.withOptions = (options) => [stylexOxsPlugin, options];
stylexOxsPlugin.default = stylexOxsPlugin;
module.exports = stylexOxsPlugin;
