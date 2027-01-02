/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

const assert = require('node:assert/strict');
const path = require('node:path');
const {
  skippedByWorkspaceFanOut,
} = require('../../../../tools/rust/cargo.cjs');

const root = path.resolve(__dirname, '..');
if (skippedByWorkspaceFanOut(root, 'test')) process.exit(0);

// Load exactly the binary and plugin entry that a Next application would use.
// Native @swc/core can use a different SWC plugin ABI from Next.
const swc = require('next/dist/build/swc');
const plugin = require.resolve('@stylexjs/swc-next-plugin');
const filename = path.join(root, 'page.tsx');

function compile(source, options = {}, enabled = true) {
  return swc.transform(source, {
    filename,
    swcrc: false,
    configFile: false,
    sourceMaps: true,
    jsc: {
      target: 'es2022',
      parser: { syntax: 'typescript', tsx: true },
      experimental: { plugins: enabled ? [[plugin, options]] : [] },
    },
  });
}

async function main() {
  await swc.loadBindings();
  const untouched = 'export const C = (x: string) => <p>{x}</p>;';
  assert.deepEqual(
    await compile(untouched),
    await compile(untouched, {}, false),
  );

  const source = `
    "use client";
    import * as stylex from '@stylexjs/stylex';
    const double = (x: number) => x * 2;
    const s = stylex.create({title: {color: 'red', marginTop: double(4)}});
    export const C = (label: string) => <div sx={s.title}>{label}</div>;
    export const shadow = (s: string) => s;
    export const smile = '😀';
    export const load = () => import(/* webpackChunkName: "lazy" */ './lazy');
  `;
  const result = await compile(source);
  assert.match(result.code, /^"use client"/);
  assert.doesNotMatch(result.code, /stylex\.create|stylex\.props|const s =/);
  assert.match(result.code, /className: "[^"]*x1e2nbdu/);
  assert.match(result.code, /\.x1e2nbdu\{color:red\}/);
  assert.match(result.code, /margin-top:8px/);
  assert.match(result.code, /shadow = \(s\)\s*=>\s*s/);
  assert.match(result.code, /webpackChunkName: "lazy"/);
  assert.deepEqual(JSON.parse(result.map).sources, [filename]);

  const extracted = await compile(source, { runtimeInjection: false });
  assert.doesNotMatch(extracted.code, /stylex-inject|color:red/);
  assert.match(extracted.code, /className: "[^"]*x1e2nbdu/);
  const implicit = await compile('export const C = p => <div sx={p} />');
  assert.match(implicit.code, /stylex\.props\(p\)/);

  const custom = await compile(
    "import {create as make} from 'design'; export const s = make({x:{color:'red'}});",
    { importSources: ['design'], classNamePrefix: 'test' },
  );
  assert.match(custom.code, /\.test\w+\{color:red\}/);
  await assert.rejects(
    compile(
      "import * as stylex from '@stylexjs/stylex'; export const s = stylex.create({x:{color: unknown()}});",
    ),
    /StyleX: Referenced constant is not defined/,
  );
  if (process.argv.includes('--compare-oxc')) {
    const { transformSync } = require('@stylexjs/oxc-plugin');
    const { metadata } = transformSync(source, {
      filename,
      runtimeInjection: false,
    });
    assert.equal(metadata.stylex.length, 2);
    for (const [name, { ltr }] of metadata.stylex) {
      assert.ok(result.code.includes(ltr), ltr);
      assert.ok(extracted.code.includes(name), name);
    }
  }
  console.log('Next.js SWC plugin tests passed');
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
