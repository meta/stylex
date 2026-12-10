#!/usr/bin/env node
/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Builds corpus.json from #2008's tests (meta/stylex `feat/stylex-rust-port`,
// packages/@stylexjs/rust-plugin). Two sources:
//   static   every string literal in its Rust tests, goldens, Flow tests and JS suites that is a
//            whole StyleX program, run under two option profiles.
//   capture  JSON lines recorded while its own suites ran: every Rust-side transform
//            (source, filename, serialized options) and every @babel/core call that ran the
//            StyleX plugin (code, filename, plugin options).
//   node tests/corpus2008/extract.cjs --src <rust-plugin dir> [--capture a.jsonl,b.jsonl] [--out corpus.json]
// The corpus is committed. The gate runs it with run.cjs and never needs #2008.

const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');

const argv = process.argv.slice(2);
const arg = (k, d) => (argv.includes(k) ? argv[argv.indexOf(k) + 1] : d);
const src = path.resolve(arg('--src'));
// --capture takes files or directories of JSON lines (capture/out/*.jsonl).
const captures = (arg('--capture', '') || '')
  .split(',')
  .filter(Boolean)
  .flatMap((p) => (fs.statSync(p).isDirectory() ? fs.readdirSync(p).sort().filter((f) => f.endsWith('.jsonl')).map((f) => path.join(p, f)) : [p]));
// The suite a capture file came from: rust.<pid>.jsonl, addon-<suite>.<pid>.jsonl,
// babel-rust.jsonl (the Rust tests' Babel oracles), babel-<suite>.jsonl.
function labelOf(file) {
  const base = path.basename(file).replace(/(\.\d+)?\.jsonl$/, '');
  if (base === 'rust') return null;
  if (base === 'babel-rust') return 'rust oracle';
  return base.replace(/^(addon|babel)-/, 'tests/') + '.cjs';
}
const out = path.resolve(arg('--out', path.join(__dirname, 'corpus.json')));

// ------------------------------------------------------------------ string literals

function rustStrings(text) {
  const outs = [];
  let i = 0;
  const n = text.length;
  while (i < n) {
    const c = text[i];
    if (c === '/' && text[i + 1] === '/') {
      while (i < n && text[i] !== '\n') i++;
      continue;
    }
    if (c === '/' && text[i + 1] === '*') {
      const e = text.indexOf('*/', i + 2);
      i = e < 0 ? n : e + 2;
      continue;
    }
    if (c === "'") {
      // char literal or lifetime
      const m = /^'(\\.|\\u\{[0-9a-fA-F]+\}|[^'\\])'/.exec(text.slice(i, i + 12));
      i += m ? m[0].length : 1;
      continue;
    }
    if ((c === 'r' || (c === 'b' && text[i + 1] === 'r')) && !/[\w]/.test(text[i - 1] || '')) {
      const m = /^b?r(#*)"/.exec(text.slice(i, i + 40));
      if (m) {
        const close = '"' + m[1];
        const start = i + m[0].length;
        const e = text.indexOf(close, start);
        if (e < 0) break;
        outs.push(text.slice(start, e));
        i = e + close.length;
        continue;
      }
    }
    if (c === '"') {
      let j = i + 1;
      let s = '';
      while (j < n && text[j] !== '"') {
        if (text[j] === '\\') {
          const d = text[j + 1];
          if (d === 'n') s += '\n';
          else if (d === 't') s += '\t';
          else if (d === 'r') s += '\r';
          else if (d === '0') s += '\0';
          else if (d === '\\' || d === '"' || d === "'") s += d;
          else if (d === '\n') {
            j += 2;
            while (j < n && /\s/.test(text[j])) j++;
            continue;
          } else if (d === 'u' && text[j + 2] === '{') {
            const e = text.indexOf('}', j);
            s += String.fromCodePoint(parseInt(text.slice(j + 3, e), 16));
            j = e + 1;
            continue;
          } else if (d === 'x') {
            s += String.fromCharCode(parseInt(text.slice(j + 2, j + 4), 16));
            j += 4;
            continue;
          } else s += d;
          j += 2;
          continue;
        }
        s += text[j++];
      }
      outs.push(s);
      i = j + 1;
      continue;
    }
    i++;
  }
  return outs;
}

// JS: '…', "…" and `…` without substitutions (a template with ${} is kept up to nothing).
function jsStrings(text) {
  const outs = [];
  let i = 0;
  const n = text.length;
  let prevSignificant = '';
  while (i < n) {
    const c = text[i];
    if (c === '/' && text[i + 1] === '/') {
      while (i < n && text[i] !== '\n') i++;
      continue;
    }
    if (c === '/' && text[i + 1] === '*') {
      const e = text.indexOf('*/', i + 2);
      i = e < 0 ? n : e + 2;
      continue;
    }
    if (c === '/' && /[(,=:[!&|?{};+\-*%<>~^]|^$/.test(prevSignificant)) {
      // regex literal
      let j = i + 1;
      let cls = false;
      while (j < n && text[j] !== '\n') {
        if (text[j] === '\\') j += 2;
        else if (text[j] === '[') (cls = true), j++;
        else if (text[j] === ']') (cls = false), j++;
        else if (text[j] === '/' && !cls) break;
        else j++;
      }
      i = j + 1;
      prevSignificant = 'a';
      continue;
    }
    if (c === "'" || c === '"' || c === '`') {
      let j = i + 1;
      let s = '';
      let subst = false;
      let depth = 0;
      while (j < n) {
        const d = text[j];
        if (c === '`' && d === '$' && text[j + 1] === '{' && depth === 0) {
          subst = true;
          // skip the substitution, nested braces counted roughly
          let k = j + 2;
          let b = 1;
          while (k < n && b > 0) {
            if (text[k] === '{') b++;
            else if (text[k] === '}') b--;
            k++;
          }
          s += '\u0000SUBST\u0000';
          j = k;
          continue;
        }
        if (d === c) break;
        if (d === '\n' && c !== '`') break;
        if (d === '\\') {
          const e = text[j + 1];
          const map = { n: '\n', t: '\t', r: '\r', b: '\b', f: '\f', v: '\v', 0: '\0' };
          if (e in map) s += map[e];
          else if (e === '\n') {
            /* line continuation */
          } else if (e === 'u') {
            if (text[j + 2] === '{') {
              const end = text.indexOf('}', j);
              s += String.fromCodePoint(parseInt(text.slice(j + 3, end), 16));
              j = end + 1;
              continue;
            }
            s += String.fromCharCode(parseInt(text.slice(j + 2, j + 6), 16));
            j += 6;
            continue;
          } else if (e === 'x') {
            s += String.fromCharCode(parseInt(text.slice(j + 2, j + 4), 16));
            j += 4;
            continue;
          } else s += e;
          j += 2;
          continue;
        }
        s += d;
        j++;
      }
      outs.push(subst ? null : s);
      if (subst) outs.push(...s.split('\u0000SUBST\u0000'));
      i = j + 1;
      prevSignificant = 'a';
      continue;
    }
    if (!/\s/.test(c)) prevSignificant = /[\w$)\]]/.test(c) ? 'a' : c;
    i++;
  }
  return outs.filter((s) => s != null);
}

function jsonStrings(text) {
  const outs = [];
  try {
    const walk = (v) => {
      if (typeof v === 'string') outs.push(v);
      else if (Array.isArray(v)) v.forEach(walk);
      else if (v && typeof v === 'object') Object.values(v).forEach(walk);
    };
    walk(JSON.parse(text));
  } catch {}
  return outs;
}

// A whole StyleX program: imports or requires StyleX and calls an API on it.
function isProgram(s) {
  if (s.length < 30 || s.length > 200000) return false;
  if (!/@stylexjs\/stylex|['"]stylex['"]|@stylexjs\/open-props|\.stylex['"]/.test(s)) return false;
  if (!/\bimport\b|\brequire\s*\(/.test(s)) return false;
  return /\b(create|props|attrs|defineVars|defineConsts|createTheme|keyframes|firstThatWorks|positionTry|viewTransitionClass|defineMarker|when|unstable_\w+|env|types|include)\b/.test(s);
}

function walk(dir, files = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true }).sort((x, y) => (x.name < y.name ? -1 : 1))) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) {
      if (e.name === 'node_modules' || e.name === 'target' || e.name === '.git') continue;
      walk(p, files);
    } else files.push(p);
  }
  return files;
}

// Test sources only: crate tests, test modules, goldens, fixtures, JS suites.
function isTestFile(rel) {
  if (/^crates\/flow-parser\//.test(rel) && !/test/.test(rel)) return false;
  if (/^(tests|examples|scripts)\//.test(rel)) return true;
  if (/(^|\/)(tests?|goldens|fixtures)(\/|$)|_tests?\.rs$|tests\.rs$|_test\.rs$/.test(rel)) return true;
  if (/\.(rs)$/.test(rel)) return true; // inline #[cfg(test)] modules hold most crate inputs
  return false;
}

const sha = (s) => crypto.createHash('sha256').update(s).digest('hex');

const cases = new Map();
function add(c) {
  const key = sha(JSON.stringify([c.code, c.filename, c.options, c.syntax, c.sourceType ?? null]));
  if (cases.has(key)) {
    const prev = cases.get(key);
    if (!prev.origins.includes(c.origin) && prev.origins.length < 4) prev.origins.push(c.origin);
    return;
  }
  cases.set(key, { key, ...c, origins: [c.origin] });
}

// ------------------------------------------------------------------ static
const PROFILES = {
  base: { unstable_moduleResolution: { type: 'commonJS' } },
  dev: {
    dev: true,
    runtimeInjection: true,
    enableDebugClassNames: true,
    enableDebugDataProp: true,
    unstable_moduleResolution: { type: 'haste' },
  },
};

function syntaxOf(code, rel) {
  if (/\.tsx?$/.test(rel) || /\b(interface|type)\s+\w+\s*=?\s*[{<]|\bas const\b|: React\.|<\w+>\(/.test(code)) {
    if (!/@flow/.test(code)) return 'typescript';
  }
  return 'flow';
}

let staticFiles = 0;
for (const file of walk(src)) {
  const rel = path.relative(src, file).split(path.sep).join('/');
  if (!isTestFile(rel)) continue;
  if (!/\.(rs|cjs|js|mjs|json|txt|tsx?|jsx)$/.test(rel)) continue;
  let text;
  try {
    text = fs.readFileSync(file, 'utf8');
  } catch {
    continue;
  }
  if (!/stylex/.test(text)) continue;
  let strings;
  if (rel.endsWith('.rs')) strings = rustStrings(text);
  else if (rel.endsWith('.json')) strings = jsonStrings(text);
  else if (/^(tests|scripts)\/|\.cjs$|\.mjs$/.test(rel) || !/(goldens|fixtures)\//.test(rel)) strings = jsStrings(text);
  else strings = [text];
  // fixture/golden source files are programs themselves
  if (/(fixtures|goldens)\//.test(rel) && /\.(js|jsx|tsx?|mjs)$/.test(rel)) strings.push(text);
  let any = false;
  for (const s of strings) {
    if (!isProgram(s)) continue;
    any = true;
    const syntax = syntaxOf(s, rel);
    for (const [profile, options] of Object.entries(PROFILES)) {
      add({
        source: 'static',
        origin: `${rel} [${profile}]`,
        code: s,
        filename: syntax === 'typescript' ? '/corpus2008/src/file.tsx' : '/corpus2008/src/file.js',
        options,
        syntax,
      });
    }
  }
  if (any) staticFiles++;
}

// ------------------------------------------------------------------ captures
// Rewrite machine paths in filenames and options to a virtual root.
function devirt(v) {
  if (typeof v === 'string') {
    let s = v.split(src).join('/corpus2008/pkg').split(path.resolve(src, '../../..')).join('/corpus2008/repo');
    s = s.replace(/^\/tmp\/[^/]+/, '/corpus2008/tmp').replace(/\/data\/users\/[^"\s]*?\/(rust-plugin|stylex)\//g, '/corpus2008/pkg/');
    return s;
  }
  if (Array.isArray(v)) return v.map(devirt);
  if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, devirt(x)]));
  return v;
}

let captured = 0;
let notReplayable = 0;
for (const f of captures) {
  const label = labelOf(f);
  for (const line of fs.readFileSync(f, 'utf8').split('\n')) {
    if (!line) continue;
    let r;
    try {
      r = JSON.parse(line);
    } catch {
      continue;
    }
    captured++;
    if (r.via === 'rust') {
      // A host env with live callbacks or a resolver the Rust test built cannot be replayed.
      // The addon always lends a host (exe `node`); a Rust test's own host is not replayable.
      if (r.hasEnv || r.hasResolver || (r.hasHost && !label)) {
        notReplayable++;
        continue;
      }
      const test = r.thread && r.thread !== 'main' ? r.thread : '';
      const exe = String(r.exe || '').replace(/-[0-9a-f]{16}$/, '');
      const fname = devirt(r.filename || '/corpus2008/src/file.js');
      add({
        source: 'rust',
        origin: label || `${exe}${test ? ` > ${test}` : ''}`,
        code: r.source,
        filename: fname,
        ...(() => {
          const h = harnessKeys(devirt(cleanRust(r.options || {})));
          return { options: h.options, ...(h.sourceType ? { sourceType: h.sourceType } : {}) };
        })(),
        syntax: /\.tsx?$/.test(fname) ? 'typescript' : 'flow',
      });
    } else {
      const syn = (r.syntax || []).join(' ');
      const syntax = /typescript/.test(syn) || /\.tsx?$/.test(r.filename || '') ? 'typescript' : /hermes/.test(syn) ? 'hermes' : 'flow';
      add({
        source: 'babel',
        origin: label && label !== 'rust oracle' ? label : r.script && r.script !== '-e' ? r.script : 'rust oracle',
        code: r.code,
        filename: devirt(r.filename || '/corpus2008/src/file.js'),
        ...(() => {
          const h = harnessKeys(devirt(r.options || {}));
          return { options: h.options, ...(h.sourceType || r.sourceType ? { sourceType: h.sourceType || r.sourceType } : {}) };
        })(),
        syntax,
        hasFn: !!r.hasFn,
      });
    }
  }
}

// #2008's own harness keys (`__sourceType`, `__verifyOutput`, ...) are not plugin options. Only
// the source type matters to Babel; it moves to the case.
function harnessKeys(o) {
  const out = {};
  let sourceType = null;
  for (const [k, v] of Object.entries(o || {})) {
    if (k === '__sourceType') sourceType = v;
    else if (!k.startsWith('__')) out[k] = v;
  }
  return { options: out, sourceType };
}

// Rust's serialized options use null for unset fields. Babel sees an absent key.
function cleanRust(o) {
  if (Array.isArray(o)) return o.map(cleanRust);
  if (o && typeof o === 'object') {
    const r = {};
    for (const [k, v] of Object.entries(o)) if (v !== null) r[k] = cleanRust(v);
    return r;
  }
  return o;
}

// Resource-limit inputs (deep nesting, huge files) belong to the depth tests in tests/robust.
const MAX = 16 * 1024;
let tooBig = 0;
for (const [k, c] of cases) {
  // Deep-nesting tests hit the JS or native stack limit nondeterministically.
  if (c.code.length + JSON.stringify(c.options).length > MAX || c.origins.some((o) => /resource_limits|rust_api_stack/.test(o))) {
    cases.delete(k);
    tooBig++;
  }
}
// Stable ids: the origin plus a content hash.
const list = [...cases.values()].map((c) => ({
  id: `${c.key.slice(0, 12)}`,
  source: c.source,
  origin: c.origins[0],
  origins: c.origins,
  code: c.code,
  filename: c.filename,
  options: c.options,
  syntax: c.syntax,
  ...(c.sourceType && c.sourceType !== 'module' ? { sourceType: c.sourceType } : {}),
  ...(c.hasFn ? { hasFn: true } : {}),
}));
list.sort((a, b) => (a.id < b.id ? -1 : 1));
fs.writeFileSync(
  out,
  `{"from":"meta/stylex feat/stylex-rust-port (86aa3b91) packages/@stylexjs/rust-plugin","cases":[\n${list.map((c) => JSON.stringify(c)).join(',\n')}\n]}\n`,
);
console.log(`static files ${staticFiles}, captured lines ${captured} (${notReplayable} not replayable), over ${MAX} bytes or resource-limit tests ${tooBig}, cases ${list.length}`);
const by = {};
for (const c of list) by[c.source] = (by[c.source] || 0) + 1;
console.log(by);
