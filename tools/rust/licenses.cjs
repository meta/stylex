/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// Generates THIRD_PARTY_NOTICES.md and LICENSE_PROVENANCE.json from both plugins' Cargo packages.
//   node tools/rust/licenses.cjs [--check]

const { execFileSync } = require('node:child_process');
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const repoRoot = path.resolve(__dirname, '../..');
const SUPPLEMENT = require('./licenses-supplement.json');
const targets = [
  { name: 'oxc-plugin', crate: 'stylex_oxc', target: 'all' },
  {
    name: 'swc-next-plugin',
    crate: 'stylex_swc_next',
    target: 'wasm32-wasip1',
  },
];

const LICENSE_FILE =
  /^(licen[cs]e|copying|notice|unlicense|copyright)([-.].*)?$/i;
const COPYRIGHT = /^\s*(copyright\b(?!\s+and\s+permission)|\(c\)\s*\d|©)/i;
const TEMPLATE =
  /^\s*copyright\s+(\[yyyy\]\s+\[name of copyright owner\]|\{yyyy\}\s+\{name of copyright owner\})\s*$/i;
const TITLE = /^(the\s+)?mit\s+license(\s+\(mit\))?\.?$/i;
const APACHE_END = 'END OF TERMS AND CONDITIONS';
// The Apache-2.0 appendix is instructions plus a notice template. Filled-in copyright lines are
// kept per crate.
const APPENDIX =
  /^(APPENDIX: How to apply|To apply the Apache License|Licensed under the Apache License, Version 2\.0 \(the "License"\)|you may not use this file|You may obtain a copy|https?:\/\/www\.apache\.org\/licenses\/LICENSE-2\.0$|Unless required by applicable law|distributed under the License|WITHOUT WARRANTIES OR CONDITIONS|See the License for|limitations under the License)/;

const sha256 = (data) => crypto.createHash('sha256').update(data).digest('hex');
// Code-unit order, the same on every machine and locale.
const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const posix = (p) => p.split(path.sep).join('/');
const paragraphs = (text) =>
  text
    .replace(/\r\n?/g, '\n')
    .split(/\n[ \t]*\n/)
    .map((p) => p.replace(/^\n+|\s+$/g, ''))
    .filter((p) => p.trim() !== '');
// Whitespace, URL scheme and template bracket style do not change a text.
const normalize = (text) =>
  text
    .replace(/https:\/\//g, 'http://')
    .replace(
      /\{yyyy\} \{name of copyright owner\}/g,
      '[yyyy] [name of copyright owner]',
    )
    .replace(/"\{\}"/g, '"[]"')
    .replace(/(apache\.org\/licenses\/)LICENSE-2\.0(\s+TERMS)/g, '$1$2')
    .replace(/\s+/g, ' ')
    .trim();

// Splits a license file into copyright paragraphs and license text units.
function decompose(text) {
  const copyright = [];
  const units = [];
  let body = [];
  const isApache =
    /^\s*Apache License\s+Version 2\.0/.test(text) && text.includes(APACHE_END);
  let inAppendix = false;
  const appendix = [];
  const tail = [];
  for (const raw of paragraphs(text)) {
    const p = raw.trim();
    if (isApache && inAppendix) {
      if (TEMPLATE.test(p) || APPENDIX.test(p.replace(/\s+/g, ' ')))
        appendix.push(raw);
      else if (COPYRIGHT.test(p)) copyright.push(raw);
      else tail.push(raw);
      continue;
    }
    if (TEMPLATE.test(p) && isApache) continue;
    const lines = raw.split('\n');
    if (
      body.length === 0 &&
      TITLE.test(lines[0].trim()) &&
      lines.length > 1 &&
      lines.slice(1).every((l) => COPYRIGHT.test(l))
    ) {
      copyright.push(lines.slice(1).join('\n'));
      continue;
    }
    if (body.length === 0 && TITLE.test(p)) continue;
    if (COPYRIGHT.test(p)) {
      copyright.push(raw);
      continue;
    }
    body.push(raw);
    if (isApache && p.endsWith(APACHE_END)) {
      units.push(body.join('\n\n'));
      body = [];
      inAppendix = true;
    }
  }
  if (body.length) units.push(body.join('\n\n'));
  if (tail.length) units.push(tail.join('\n\n'));
  // An Apache-2.0 text is grouped by its terms and shown with its appendix.
  const display = units.map((u, i) =>
    i === 0 && appendix.length ? [u, ...appendix].join('\n\n') : u,
  );
  return { copyright, units, display };
}

function cargoJson(args) {
  // Plain output whatever CARGO_TERM_COLOR says.
  const env = { ...process.env, CARGO_TERM_COLOR: 'never' };
  return execFileSync('cargo', args, {
    cwd: repoRoot,
    encoding: 'utf8',
    maxBuffer: 1 << 28,
    env,
  });
}

function packages(crate, target) {
  const tree = cargoJson([
    'tree',
    '--locked',
    '-p',
    crate,
    '--edges',
    'normal',
    '--target',
    target,
    '--prefix',
    'none',
    '--format',
    '{p}',
    '--color',
    'never',
  ])
    .split('\n')
    .map((l) => l.replace(/ \(.*$/, '').trim())
    .filter(Boolean);
  const wanted = new Set(tree);
  const meta = JSON.parse(
    cargoJson([
      'metadata',
      '--locked',
      '--format-version',
      '1',
      '--color',
      'never',
    ]),
  );
  const found = meta.packages.filter((p) =>
    wanted.has(`${p.name} v${p.version}`),
  );
  if (found.length !== wanted.size) {
    const known = new Set(found.map((p) => `${p.name} v${p.version}`));
    const missing = [...wanted].filter((id) => !known.has(id));
    throw new Error(
      `cargo metadata is missing packages of the tree: ${missing.join(', ')}`,
    );
  }
  return found.sort(
    (a, b) => compare(a.name, b.name) || compare(a.version, b.version),
  );
}

function kind(pkg) {
  if (pkg.source == null) return 'path';
  if (pkg.source.startsWith('registry+')) return 'registry';
  if (pkg.source.startsWith('git+')) return 'git';
  return pkg.source;
}

function sourceLabel(pkg) {
  const k = kind(pkg);
  if (k === 'registry')
    return pkg.source ===
      'registry+https://github.com/rust-lang/crates.io-index'
      ? 'crates.io'
      : pkg.source;
  if (k === 'git') return pkg.source.replace(/^git\+/, '');
  return 'this repository';
}

function licenseFiles(dir, recursive) {
  const out = [];
  for (const entry of fs
    .readdirSync(dir, { withFileTypes: true })
    .sort((a, b) => compare(a.name, b.name))) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory() && recursive) out.push(...licenseFiles(full, true));
    else if (entry.isFile() && LICENSE_FILE.test(entry.name)) out.push(full);
  }
  return out;
}

// The license files of a package:
// - registry: anywhere in the package.
// - git: the crate's directory, else the nearest ancestor up to the checkout root.
// - path (this repository): the crate's directory, else the nearest ancestor up to the repo root.
// A supplement entry stands in for a package that ships no license file.
function sources(pkg) {
  const dir = path.dirname(pkg.manifest_path);
  const k = kind(pkg);
  const read = (file, base) => {
    let bytes = fs.readFileSync(file);
    // Files of this repository may be checked out with CRLF. Hash them as committed (LF).
    if (k === 'path')
      bytes = Buffer.from(bytes.toString('utf8').replace(/\r\n/g, '\n'));
    return {
      file: posix(path.relative(base, file)),
      sha256: sha256(bytes),
      text: bytes.toString('utf8'),
    };
  };
  if (k === 'registry') return licenseFiles(dir, true).map((f) => read(f, dir));
  let top = repoRoot;
  if (k === 'git') {
    top = dir;
    while (
      !fs.existsSync(path.join(top, '.cargo-ok')) &&
      path.dirname(top) !== top
    )
      top = path.dirname(top);
  }
  for (let up = dir; ; up = path.dirname(up)) {
    const files = licenseFiles(up, false);
    if (files.length) return files.map((f) => read(f, top));
    if (up === top || path.dirname(up) === up) break;
  }
  return [];
}

function generate(crate, target, used) {
  const groups = new Map(); // normalized text -> { id, variants, crates, copyright }
  const group = (key) => {
    if (!groups.has(key)) {
      groups.set(key, {
        key,
        id: sha256(key).slice(0, 8),
        variants: new Map(),
        crates: new Set(),
        copyright: new Map(),
      });
    }
    return groups.get(key);
  };
  const addCopyright = (g, para, label) => {
    if (!g.copyright.has(para)) g.copyright.set(para, new Set());
    g.copyright.get(para).add(label);
  };
  const rows = [];
  const pending = [];
  for (const pkg of packages(crate, target)) {
    const label = `${pkg.name} ${pkg.version}`;
    const row = {
      name: pkg.name,
      version: pkg.version,
      license: pkg.license ?? '',
      source: sourceLabel(pkg),
      files: [],
      groups: new Set(),
    };
    rows.push(row);
    const files = sources(pkg);
    if (files.length === 0) {
      const id = `${pkg.name}@${pkg.version}`;
      const s = SUPPLEMENT[id];
      if (!s) {
        throw new Error(
          `no license text for ${label}. Add it to tools/rust/licenses-supplement.json as "${id}".`,
        );
      }
      used.add(id);
      row.files.push({ path: s.source, sha256: s.sha256, supplement: true });
      if (!s.text) {
        pending.push({ row, label, s });
        continue;
      }
      if (sha256(s.text) !== s.sha256)
        throw new Error(`Invalid license hash for ${id}`);
      files.push({ text: s.text });
    }
    for (const f of files) {
      if (f.file) row.files.push({ path: f.file, sha256: f.sha256 });
      const { copyright, units, display } = decompose(f.text);
      const keys = units.map((u, i) => {
        const g = group(normalize(u));
        g.variants.set(display[i], (g.variants.get(display[i]) ?? 0) + 1);
        g.crates.add(label);
        row.groups.add(g);
        return g;
      });
      const owner = keys[0] ?? group('');
      for (const c of copyright) addCopyright(owner, c, label);
    }
  }
  // Supplement entries name license texts by the SPDX id of a text another package ships.
  const bySpdx = {
    MIT: 'fe2a9817987f862eaced948f0468c7f51d2fedfc48c5c505b246a49a3870e9a5',
    'Apache-2.0':
      '59d8f0ba87ad9a2f1a431123c8d16646e5b89ba53653e818f16d136d77263c99',
  };
  for (const { row, label, s } of pending) {
    const found = s.licenses.map((spdx) =>
      [...groups.values()].find((g) => sha256(g.key) === bySpdx[spdx]),
    );
    if (found.some((g) => g == null))
      throw new Error(
        `${label}: no package in the graph ships the ${s.licenses.join(', ')} text`,
      );
    for (const g of found) {
      g.crates.add(label);
      row.groups.add(g);
    }
    for (const c of s.copyright ?? []) addCopyright(found[0], c, label);
  }
  return {
    rows,
    groups: [...groups.values()].filter((g) => g.crates.size > 0),
  };
}

const byCount = (a, b) => b.crates.size - a.crates.size || compare(a.id, b.id);

function render({ rows, groups }, SCOPE, wasm) {
  groups.sort(byCount);
  const flow = rows.find((r) => r.name === 'flow_parser');
  const out = [
    '# Third-party notices',
    '',
    '<!-- Generated by tools/rust/licenses.cjs. Do not edit. -->',
    '',
    wasm
      ? 'The SWC plugin (`stylex_swc_next.wasm`) is MIT licensed (the repository `LICENSE`). It is'
      : 'The native addon (`js/stylex_oxc.node`) is MIT licensed (the repository `LICENSE`). It is',
    `built from the Cargo packages below: every package in \`${SCOPE}\`, which also`,
    'covers procedural macros and target-specific crates. `LICENSE_PROVENANCE.json` names the file',
    'each text comes from.',
    '',
    '- The StyleX core in `crates/core` comes from',
    '  [stylex-swc-plugin](https://github.com/Dwlad90/stylex-swc-plugin) through the previous',
    '  version of this package, under the MIT license. `crates/core/LICENSE` has its license and copyright, and',
    '  `crates/core/NOTICE.md` its attributions (StyleX, styleq, postcss-value-parser). Both are',
    '  reproduced below.',
    ...(wasm
      ? []
      : [
          `- Flow's Rust parser (\`flow_parser\`, \`flow_data_structure_wrapper\`) comes from`,
          `  [facebook/flow](https://github.com/facebook/flow)${flow ? ` at \`${flow.source.replace(/^.*#/, '').slice(0, 10)}\`` : ''}, under the MIT license in`,
          "  that repository's `LICENSE`, reproduced below.",
          "- On most targets the addon allocates through mimalloc. `libmimalloc-sys` compiles Microsoft's",
          '  mimalloc C sources (MIT).',
        ]),
    '',
    'Texts that differ only in whitespace, URL scheme, a license title or the Apache-2.0 appendix',
    "template appear once. Each package's copyright lines are kept verbatim.",
    '',
    '| Package | Declared license | Source | Texts |',
    '|---|---|---|---|',
    ...rows.map(
      (r) =>
        `| ${r.name} ${r.version} | ${r.license ? r.license.replace(/[\\|]/g, '\\$&') : 'not declared'} | ${r.source === 'crates.io' || r.source === 'this repository' ? r.source : 'git'} | ${[
          ...r.groups,
        ]
          .sort(byCount)
          .map((g) => g.id)
          .join(', ')} |`,
    ),
  ];
  for (const g of groups) {
    const [text] = [...g.variants].sort(
      (a, b) => b[1] - a[1] || b[0].length - a[0].length || compare(a[0], b[0]),
    )[0] ?? [''];
    out.push(
      '',
      `## Text ${g.id}`,
      '',
      `Packages: ${[...g.crates].join(', ')}`,
    );
    if (text) out.push('', '```text', text, '```');
    if (g.copyright.size) {
      const lines = [...g.copyright]
        .map(
          ([para, crates]) =>
            `${[...crates].join(', ')}:\n  ${para.split('\n').join('\n  ')}`,
        )
        .sort(compare);
      out.push('', 'Copyright notices:', '', '```text', ...lines, '```');
    }
  }
  return out.join('\n').replace(/[ \t]+$/gm, '') + '\n';
}

function provenance({ rows }, SCOPE) {
  const lines = rows.map((r) =>
    JSON.stringify({
      name: r.name,
      version: r.version,
      license: r.license,
      source: r.source,
      files: r.files,
    }),
  );
  return `{\n  "scope": ${JSON.stringify(SCOPE)},\n  "packages": [\n    ${lines.join(',\n    ')}\n  ]\n}\n`;
}

function outputs() {
  const used = new Set();
  const files = targets.flatMap(({ name, crate, target }) => {
    const root = path.join(repoRoot, 'packages/@stylexjs', name);
    const scope = `cargo tree -p ${crate} -e normal --target ${target}`;
    const result = generate(crate, target, used);
    return [
      [
        path.join(root, 'THIRD_PARTY_NOTICES.md'),
        render(result, scope, target !== 'all'),
      ],
      [path.join(root, 'LICENSE_PROVENANCE.json'), provenance(result, scope)],
    ];
  });
  const unused = Object.keys(SUPPLEMENT).filter(
    (id) => !id.startsWith('//') && !used.has(id),
  );
  if (unused.length)
    throw new Error(
      `tools/rust/licenses-supplement.json has entries for packages not in the graph: ${unused.join(', ')}`,
    );
  return files;
}

function main() {
  const files = outputs();
  if (process.argv.includes('--check')) {
    const stale = files.filter(
      ([file, text]) =>
        !fs.existsSync(file) ||
        fs.readFileSync(file, 'utf8').replace(/\r\n/g, '\n') !== text,
    );
    if (stale.length) {
      console.error(
        `Out of date: ${stale.map(([f]) => path.relative(repoRoot, f)).join(', ')}. Cargo.lock or a license file changed. ` +
          'Run `node tools/rust/licenses.cjs` from the repository root and commit the result.',
      );
      process.exit(1);
    }
    console.log(`License inventory is current for both plugins.`);
  } else {
    for (const [file, text] of files) fs.writeFileSync(file, text);
    console.log(
      `Wrote ${files.map(([f]) => path.relative(repoRoot, f)).join(' and ')}.`,
    );
  }
}

if (require.main === module) main();
module.exports = { decompose, normalize, outputs };
