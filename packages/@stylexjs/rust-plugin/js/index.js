'use strict';
// Node entry for @stylexjs/rust-plugin (API in main.js). Compiles main.js and options.js with
// V8's code cache in a per-user temp dir. NODE_DISABLE_COMPILE_CACHE=1 turns it off.
const path = require('node:path');

// Loaded first, so the addon's compiler thread warms up while the JS compiles.
const native = require(path.join(__dirname, 'binding.js'));

const FILES = ['options.js', 'main.js'];
const WRAP = '(function (exports, require, module, __filename, __dirname) {\n';
// Processes that compiled a file and wrote the cache, after which it stays as it is.
const WRITERS = 4;

// Node's flags, which V8's cached data must match, minus `-e`/`-p` code.
function nodeFlags() {
  const out = [];
  const argv = process.execArgv;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '-e' || a === '-p' || a === '--eval' || a === '--print') i++;
    else if (!a.startsWith('--eval=') && !a.startsWith('--print=')) out.push(a);
  }
  return out.join(' ');
}

function loadCached() {
  if (process.env.NODE_DISABLE_COMPILE_CACHE || typeof native.codeCacheRead !== 'function') return null;
  // Under Jest (or any vm context) the code must run in that context, with its require.
  if (!(require instanceof Function)) return null;
  const fs = require('node:fs');
  const os = require('node:os');
  const vm = require('node:vm');
  const files = FILES.map((f) => path.join(__dirname, f));
  const sources = files.map((f) => fs.readFileSync(f, 'utf8'));
  const key = ['3', process.version, process.arch, process.platform, nodeFlags(), process.env.NODE_OPTIONS || '', ...sources].join('\0');
  const uid = typeof process.getuid === 'function' ? process.getuid() : undefined;
  const dir = path.join(os.tmpdir(), uid === undefined ? 'stylex-rust-plugin' : `stylex-rust-plugin-${uid}`);
  let blobs;
  try {
    blobs = native.codeCacheRead(dir, uid, key);
  } catch {}
  const scripts = [];
  const exportsOf = {};
  const req = (id) => (id === './options.js' ? exportsOf['options.js'] : require(id));
  req.resolve = require.resolve;
  // The first blob counts the compiling processes that wrote the cache (the first few add to it).
  if (blobs != null && blobs.length !== files.length + 1) blobs = null;
  const writers = blobs != null ? blobs[0][0] : 0;
  const complete = writers >= WRITERS;
  for (let i = 0; i < files.length; i++) {
    const cachedData = blobs != null ? blobs[i + 1] : undefined;
    const script = new vm.Script(WRAP + sources[i] + '\n})', { filename: files[i], lineOffset: -1, cachedData });
    const fn = script.runInThisContext();
    if (!(fn instanceof Function)) return null;
    const m = { exports: {} };
    fn.call(m.exports, m.exports, req, m, files[i], __dirname);
    exportsOf[FILES[i]] = m.exports;
    scripts.push(script);
  }
  const api = exportsOf['main.js'];
  const usable = blobs != null && !scripts.some((s) => s.cachedDataRejected);
  if (!usable || !complete) {
    // At exit the scripts' cached data also holds the functions compiled since load.
    process.once('exit', () => {
      const compiled = api.transformCount() > 0;
      if (usable && !compiled) return;
      const n = usable ? writers + (compiled ? 1 : 0) : compiled ? 1 : 0;
      try {
        native.codeCacheWrite(dir, uid, key, [Buffer.from([n]), ...scripts.map((s) => s.createCachedData())]);
      } catch {}
    });
  }
  return api;
}

let api = null;
try {
  api = loadCached();
} catch {}
module.exports = api ?? require('./main.js');
// Never runs. Node finds the named exports of a CommonJS module for ESM `import { transformSync }`
// by reading its source, and the line above hides them. This line names them (main.js).
0 && (module.exports = { transformSync: api, createCompiler: api, processStylexRules: api });
