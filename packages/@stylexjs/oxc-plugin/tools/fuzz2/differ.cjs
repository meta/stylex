'use strict';
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Differential check of one StyleX program: the Babel plugin at this checkout against oxs's
// Babel drop-in (js/babel.js). Both run through @babel/core, so both outputs are Babel-printed.
// Used by tests/corpus2008/run.cjs and tools/fuzz2/run.cjs. Shares nothing with tools/fuzz.
//
// A case: { code, filename, options, syntax: 'flow'|'typescript'|'hermes', files?: [{path, code}] }
// `files` are other modules of the app (themes, constants). They are written under a scratch
// root, `$ROOT` in filenames and options is replaced with it, each side compiles them too, and
// their rules go into the CSS before the main file's.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');

const CSS_CONFIGS = [{ useLayers: false }, { useLayers: true, enableLTRRTLComments: true }, { useLayers: false, legacyDisableLayers: true, useLegacyClassnamesSort: true }];
const CRASH = /Maximum call stack|Cannot read properties|Cannot read property|is not a function|is not iterable|undefined is not|Cannot convert|Invalid array length/;
const ORDER = ['oxs-crash', 'oxs-only-error', 'babel-only-error', 'both-throw-diff', 'metadata-diff', 'css-diff', 'code-diff', 'metadata-order', 'warning-diff', 'error-loc-diff', 'format-diff', 'cssproc-diff'];

function createDiffer({ pkg, oxsPkg = pkg, cacheDir = '' }) {
  const repo = path.resolve(pkg, '../../..');
  const pluginRoot = path.join(repo, 'packages/@stylexjs/babel-plugin');
  const req = (m) => require(require.resolve(m, { paths: [pluginRoot] }));
  const babel = req('@babel/core');
  const parser = req('@babel/parser');
  const generate = req('@babel/generator').default;
  const realMod = require(path.join(pluginRoot, 'lib/index.js'));
  const real = realMod.default ?? realMod;
  const oxs = require(path.join(oxsPkg, 'js/babel.js'));
  const oxsProcess = require(path.join(oxsPkg, 'js/index.js')).processStylexRules;
  let hermes = null;
  try {
    hermes = require.resolve('babel-plugin-syntax-hermes-parser', { paths: [pluginRoot, repo] });
  } catch {}
  const realHash = crypto.createHash('sha256').update(fs.readFileSync(path.join(pluginRoot, 'lib/index.js'))).digest('hex').slice(0, 16);
  if (cacheDir) fs.mkdirSync(cacheDir, { recursive: true });
  const scratch = path.join(os.tmpdir(), `oxs-differ-${process.getuid ? process.getuid() : 0}`);

  function revive(v, root) {
    if (typeof v === 'string') return root ? v.split('$ROOT').join(root) : v;
    if (Array.isArray(v)) return v.map((x) => revive(x, root));
    if (v && typeof v === 'object') {
      if ('__fn' in v) {
        try {
          // Captured callbacks often use Node's `path`; give them that much scope.
          return new Function('path', 'require', `return (${v.__fn});`)(path, require);
        } catch {
          return () => {
            throw new Error('differ: function not replayable');
          };
        }
      }
      if ('__re' in v) {
        const m = /^\/(.*)\/(\w*)$/s.exec(v.__re);
        return m ? new RegExp(m[1], m[2]) : new RegExp(v.__re);
      }
      if ('__undef' in v) return undefined;
      if ('__num' in v) return Number(v.__num);
      const o = {};
      for (const [k, x] of Object.entries(v)) o[k] = revive(x, root);
      return o;
    }
    return v;
  }

  function parseSetup(c) {
    const ts = c.syntax === 'typescript';
    const tsx = ts && !/\.ts$/.test(c.filename || '');
    if (c.syntax === 'hermes' && hermes) return { parser: 'hermes', plugins: [hermes], parserPlugins: [] };
    if (ts) return { parser: 'babel-ts', plugins: [], parserPlugins: tsx ? ['jsx', 'typescript'] : ['typescript'] };
    if (c.strictParse) return { parser: 'babel-flow', plugins: [], parserPlugins: ['jsx', 'flow'] };
    try {
      parser.parse(c.code, { sourceType: c.sourceType || 'module', plugins: ['jsx', 'flow'] });
      return { parser: 'babel-flow', plugins: [], parserPlugins: ['jsx', 'flow'] };
    } catch {
      try {
        parser.parse(c.code, { sourceType: c.sourceType || 'module', plugins: ['jsx', 'typescript'] });
        return { parser: 'babel-ts', plugins: [], parserPlugins: ['jsx', 'typescript'] };
      } catch {}
      if (hermes) return { parser: 'hermes', plugins: [hermes], parserPlugins: [] };
      return { parser: 'babel-flow', plugins: [], parserPlugins: ['jsx', 'flow'] };
    }
  }

  function materialize(c) {
    if (!c.files || !c.files.length) return null;
    const h = crypto.createHash('sha256').update(JSON.stringify(c.files)).digest('hex').slice(0, 16);
    const root = path.join(scratch, h);
    if (!fs.existsSync(path.join(root, '.done'))) {
      for (const f of c.files) {
        const p = path.join(root, f.path);
        fs.mkdirSync(path.dirname(p), { recursive: true });
        fs.writeFileSync(p, f.code);
      }
      fs.writeFileSync(path.join(root, '.done'), '');
    }
    return root;
  }

  const unroot = (s, root) => (root ? String(s).split(root).join('$ROOT') : String(s));
  const normPath = (s) => s.replace(/\/corpus2008\/[^\s'"`:)]*/g, 'PATH').replace(new RegExp(`${scratch.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}/[0-9a-f]+`, 'g'), '$ROOT');

  function normMsg(e, root) {
    const raw = unroot(String((e && e.message) ?? e), root);
    return normPath(raw.split('\n')[0].replace(/^(unknown file|unknown|\/[^:]*|\$ROOT[^:]*|[A-Za-z]:\\[^:]*): /, ''));
  }

  function run(plugin, proc, c, setup, root) {
    const warnings = [];
    const saved = [console.warn, console.error, console.log];
    console.warn = console.error = console.log = (...a) => warnings.push(normPath(unroot(a.map(String).join(' '), root)));
    const options = revive(c.options || {}, root);
    const compile = (code, filename) =>
      babel.transformSync(code, {
        babelrc: false,
        configFile: false,
        filename,
        sourceType: c.sourceType || 'module',
        highlightCode: false,
        parserOpts: { plugins: setup.parserPlugins },
        plugins: [...setup.plugins, [plugin, options]],
      });
    try {
      const r = compile(c.code, revive(c.filename, root));
      const metadata = r.metadata?.stylex ?? [];
      let all = metadata;
      const extra = [];
      for (const f of c.files || []) {
        if (!/\.stylex\.[jt]sx?$|\.[jt]sx?$/.test(f.path) || f.noCompile) continue;
        try {
          const e = compile(f.code, path.join(root, f.path));
          all = [...(e.metadata?.stylex ?? []), ...all];
          extra.push(unroot(e.code, root));
        } catch (err) {
          extra.push(`ERROR: ${normMsg(err, root)}`);
        }
      }
      // Rules reach processStylexRules as JSON in real builds (and from the Babel cache here).
      all = JSON.parse(JSON.stringify(all));
      const css = CSS_CONFIGS.map((cfg) => {
        try {
          return proc(all, cfg);
        } catch (e) {
          return `ERROR: ${normMsg(e, root)}`;
        }
      });
      return { ok: true, code: unroot(r.code, root), metadata: JSON.parse(unroot(JSON.stringify(metadata), root)), all, css, extra, warnings };
    } catch (e) {
      const raw = String(e && e.message);
      return {
        ok: false,
        error: normMsg(e, root),
        errorType: e && e.constructor ? e.constructor.name : 'unknown',
        errorCode: e && e.code,
        errorLine: (raw.match(/^> +(\d+) \|/m) || [])[1] ?? (raw.match(/\((\d+):\d+\)/) || [])[1] ?? null,
        warnings,
      };
    } finally {
      [console.warn, console.error, console.log] = saved;
    }
  }

  function canon(code, setup) {
    try {
      const ast = parser.parse(code, { sourceType: 'module', plugins: setup.parserPlugins.length ? setup.parserPlugins : ['jsx', 'flow'] });
      return generate(ast, { compact: true, comments: false }).code;
    } catch {
      return null;
    }
  }

  function firstDiff(a, b) {
    const la = String(a).split('\n');
    const lb = String(b).split('\n');
    for (let i = 0; i < Math.max(la.length, lb.length); i++) {
      if (la[i] !== lb[i]) return { line: i + 1, babel: (la[i] ?? '').slice(0, 240), oxs: (lb[i] ?? '').slice(0, 240) };
    }
    return null;
  }

  function babelSide(c, setup, root) {
    const key =
      cacheDir && !c.hasFn
        ? crypto.createHash('sha256').update(realHash).update(JSON.stringify([c.code, c.filename, c.options, c.syntax, c.files, setup])).digest('hex')
        : null;
    const cfile = key ? path.join(cacheDir, key.slice(0, 2), key + '.json') : null;
    if (cfile && fs.existsSync(cfile)) {
      try {
        return JSON.parse(fs.readFileSync(cfile, 'utf8'));
      } catch {}
    }
    const a = run(real, real.processStylexRules, c, setup, root);
    if (cfile) {
      fs.mkdirSync(path.dirname(cfile), { recursive: true });
      fs.writeFileSync(cfile, JSON.stringify(a));
    }
    return a;
  }

  function evaluate(c, { full = false } = {}) {
    const setup = parseSetup(c);
    const root = materialize(c);
    const a = babelSide(c, setup, root);
    if (!a.ok && /differ: function not replayable/.test(a.error)) {
      return { primary: 'not-replayable', kinds: ['not-replayable'], detail: { babel: a.error } };
    }
    if (!a.ok && (a.errorCode === 'BABEL_PARSE_ERROR' || /^Unexpected token|^Missing semicolon|^Unterminated/.test(a.error))) {
      return { primary: 'invalid-input', kinds: ['invalid-input'], detail: { babel: a.error }, ...(full ? { babel: a, setup } : {}) };
    }
    if (!a.ok && (['TypeError', 'RangeError', 'ReferenceError'].includes(a.errorType) || CRASH.test(a.error))) {
      return { primary: 'babel-crash', kinds: ['babel-crash'], detail: { babel: a.error }, ...(full ? { babel: a, setup } : {}) };
    }
    const b = run(oxs, oxsProcess, c, setup, root);
    const kinds = [];
    const detail = {};
    if (a.ok && b.ok) {
      if (a.code !== b.code) {
        const ca = canon(a.code, setup);
        kinds.push(ca != null && ca === canon(b.code, setup) ? 'format-diff' : 'code-diff');
        detail.code = firstDiff(a.code, b.code);
      }
      if ((a.extra || []).join('\n') !== (b.extra || []).join('\n') && !kinds.includes('code-diff')) {
        kinds.push('code-diff');
        detail.extra = firstDiff(a.extra.join('\n'), b.extra.join('\n'));
      }
      const ma = JSON.stringify(a.metadata);
      const mb = JSON.stringify(b.metadata);
      if (ma !== mb) {
        const sa = a.metadata.map((x) => JSON.stringify(x)).sort().join('\n');
        const sb = b.metadata.map((x) => JSON.stringify(x)).sort().join('\n');
        kinds.push(sa === sb ? 'metadata-order' : 'metadata-diff');
        detail.metadata = firstDiff(a.metadata.map((x) => JSON.stringify(x)).join('\n'), b.metadata.map((x) => JSON.stringify(x)).join('\n'));
      }
      for (let k = 0; k < a.css.length; k++) {
        if (a.css[k] !== b.css[k]) {
          kinds.push('css-diff');
          detail.css = { config: k, ...firstDiff(a.css[k], b.css[k]) };
          break;
        }
      }
      // oxs's CSS processor on Babel's own rules isolates the processor.
      for (let k = 0; k < a.css.length; k++) {
        let p;
        try {
          p = oxsProcess(a.all, CSS_CONFIGS[k]);
        } catch (e) {
          p = `ERROR: ${normMsg(e, root)}`;
        }
        if (p !== a.css[k]) {
          kinds.push('cssproc-diff');
          detail.cssproc = { config: k, ...firstDiff(a.css[k], p) };
          break;
        }
      }
      if (a.warnings.join('\n') !== b.warnings.join('\n')) {
        kinds.push('warning-diff');
        detail.warnings = { babel: a.warnings.slice(0, 3), oxs: b.warnings.slice(0, 3) };
      }
    } else if (!a.ok && !b.ok) {
      if (a.error !== b.error) {
        kinds.push('both-throw-diff');
        detail.error = { babel: a.error.slice(0, 300), oxs: b.error.slice(0, 300) };
      } else if (a.errorLine != null && b.errorLine != null && a.errorLine !== b.errorLine) {
        kinds.push('error-loc-diff');
        detail.error = { babel: a.errorLine, oxs: b.errorLine };
      }
    } else {
      kinds.push(a.ok ? 'oxs-only-error' : 'babel-only-error');
      detail.error = a.ok ? { oxs: b.error.slice(0, 300) } : { babel: a.error.slice(0, 300) };
    }
    // Hermes (Babel's Flow runtime-syntax parser) skips JS early errors that oxs reports.
    if (kinds[0] === 'oxs-only-error' && setup.parser === 'hermes' && /strict mode|has already been declared|Duplicate|Redefinition|Legacy octal|'with'/i.test(b.error)) {
      kinds[0] = 'hermes-lenient';
    }
    const primary = ['hermes-lenient', ...ORDER].find((k) => kinds.includes(k)) ?? (a.ok ? 'identical' : 'both-throw-same');
    const r = { primary, kinds, detail: Object.keys(detail).length ? detail : undefined };
    if (full) Object.assign(r, { babel: { ...a, all: undefined }, oxs: { ...b, all: undefined }, setup });
    return r;
  }

  return { evaluate, parseSetup };
}

// Not compared and not ids: inputs that do not parse, crashes inside the Babel plugin, early
// errors only hermes-parser skips, and captured env callbacks that close over test state.
const NOT_COMPARED = new Set(['invalid-input', 'babel-crash', 'hermes-lenient', 'not-replayable']);
const PASS = new Set(['identical', 'both-throw-same']);

module.exports = { createDiffer, NOT_COMPARED, PASS };
