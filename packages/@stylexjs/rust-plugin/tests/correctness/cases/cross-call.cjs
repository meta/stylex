// State that outlives one transform: the compiler cache, cached file reads and option objects
// reused or changed between files. Each case compiles more than once in one process.

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const H = "import * as stylex from '@stylexjs/stylex';\n";
const css = (r) => r.metadata.stylex.map((x) => x[1].ltr).join(' ');
function tryCss(compile, code, opts) {
  try {
    return css(compile(code, opts));
  } catch (e) {
    // Babel puts the file name first.
    return `threw: ${String(e.message).split('\n')[0].replace(/^.*a\.js: /, '')}`;
  }
}

module.exports = {
  // 0 and -0 are different env values, so they need different compilers.
  'env-negative-zero'(compile) {
    const code = H + "export const s = stylex.create({a: {width: Object.is(stylex.env.z, -0) ? '1px' : '2px'}});\n";
    return [0, -0, 0].map((z) => css(compile(code, { env: { z } })));
  },

  // A value nested deep in env, changed in place between files.
  'deep-env-changed-in-place'(compile) {
    const env = { t: { a: { b: { c: { d: { e: { f: { color: 'red' } } } } } } } };
    const opts = { env };
    const code = H + 'export const s = stylex.create({x: {color: stylex.env.t.a.b.c.d.e.f.color}});\n';
    const seen = [css(compile(code, opts))];
    env.t.a.b.c.d.e.f.color = 'blue';
    seen.push(css(compile(code, opts)));
    return seen;
  },

  // An env object with a getter is read live, each time a file reads it.
  'env-with-getter'(compile) {
    let color = 'red';
    const env = {
      get color() {
        return color;
      },
    };
    const code = H + 'export const s = stylex.create({x: {color: stylex.env.color}});\n';
    const seen = [tryCss(compile, code, { env })];
    color = 'blue';
    seen.push(tryCss(compile, code, { env }));
    return seen;
  },

  // An imported file fixed with an edit of the same size, its modification time kept (a
  // checkout or copy that preserves times, or two writes within the clock's resolution).
  'imported-file-same-size-edit'(compile) {
    const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'oxs-cross-call-')));
    try {
      fs.writeFileSync(path.join(root, 'package.json'), '{"name":"p"}');
      const file = path.join(root, 'b.stylex.js');
      const bad = "export const c = 'red' +; \n";
      const good = "export const c = 'red';   \n";
      const when = new Date(Date.now() - 60_000);
      const code = H + "import {c} from './b.stylex.js';\nexport const s = stylex.create({a: {color: c}});\n";
      const opts = { filename: path.join(root, 'a.js'), unstable_moduleResolution: { type: 'experimental_crossFileParsing', rootDir: root } };
      const seen = [];
      for (const text of [bad, good]) {
        fs.writeFileSync(file, text);
        fs.utimesSync(file, when, when);
        seen.push(tryCss(compile, code, opts));
      }
      return seen;
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  },

  // A file with a lone surrogate, then files with the character that stands for it inside the
  // compiler (U+10F800): cached rules and keys from one must not serve the other.
  'lone-surrogate-then-u10f800'(compile) {
    const file = (text) => H + `export const s = stylex.create({a: {fontFamily: '${text}', ['colo${text}']: 'red'}});\n`;
    return ['a\uD800', 'a\u{10F800}', 'a\uD800'].map((t) => {
      const r = compile(file(t));
      return [css(r), r.code.match(/k[A-Za-z0-9]+(?=:)/g)];
    });
  },

  // Two env objects alike except where a cycle points back: different options.
  'env-cycles-to-different-objects'(compile) {
    const code = H + 'export const s = stylex.create({x: {color: stylex.env.a.p.c}});\n';
    const one = { a: { c: 'red' } };
    one.a.p = one.a;
    const two = { a: { c: 'red' } };
    two.a.p = two;
    return [tryCss(compile, code, { env: one }), tryCss(compile, code, { env: two })];
  },
};
