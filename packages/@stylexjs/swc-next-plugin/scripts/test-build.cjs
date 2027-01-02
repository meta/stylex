/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

// A single transform can succeed even when SWC cannot deserialize some of
// Next's own modules. Build a page through both SWC and the PostCSS scanner.
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

const scratch = path.resolve(__dirname, '../.build');
fs.mkdirSync(scratch, { recursive: true });
const cwd = fs.mkdtempSync(path.join(scratch, 'next-'));
const write = (name, text) => fs.writeFileSync(path.join(cwd, name), text);

try {
  fs.mkdirSync(path.join(cwd, 'app'));
  write('package.json', '{"name":"stylex-swc-test","private":true}');
  write(
    'next.config.js',
    `module.exports = {
    experimental: { swcPlugins: [['@stylexjs/swc-next-plugin', {runtimeInjection: false}]] }
  };`,
  );
  write(
    'postcss.config.js',
    `module.exports = {
    plugins: {'@stylexjs/postcss-plugin': {
      compiler: 'oxc', runtimeInjection: false, include: ['app/**/*.jsx']
    }}
  };`,
  );
  write('app/globals.css', '@stylex;');
  write(
    'app/layout.jsx',
    `
    import './globals.css';
    export default function Layout({children}) {
      return <html><body>{children}</body></html>;
    }
  `,
  );
  write(
    'app/page.jsx',
    `
    import * as stylex from '@stylexjs/stylex';
    import Button from './Button';
    const s = stylex.create({ title: {color: 'red'} });
    export default function Page() {
      return <main sx={s.title}><Button /></main>;
    }
  `,
  );
  write(
    'app/Button.jsx',
    `
    'use client';
    import * as stylex from '@stylexjs/stylex';
    const s = stylex.create({ button: {color: 'blue'} });
    export default function Button() {
      return <button {...stylex.props(s.button)}>Click</button>;
    }
  `,
  );
  execFileSync(
    process.execPath,
    [require.resolve('next/dist/bin/next'), 'build', '--webpack'],
    {
      cwd,
      env: {
        ...process.env,
        NODE_ENV: 'production',
        NEXT_TELEMETRY_DISABLED: '1',
      },
      stdio: 'inherit',
    },
  );
  const html = fs.readFileSync(
    path.join(cwd, '.next/server/app/index.html'),
    'utf8',
  );
  const dir = path.join(cwd, '.next/static/css');
  const css = fs
    .readdirSync(dir)
    .filter((f) => f.endsWith('.css'))
    .map((f) => fs.readFileSync(path.join(dir, f), 'utf8'))
    .join('');
  for (const [tag, color] of [
    ['main', 'red'],
    ['button', 'blue'],
  ]) {
    const match = html.match(new RegExp(`<${tag} class="(\\w+)"`));
    assert.ok(match, `Missing class on <${tag}>`);
    assert.ok(css.includes(`.${match[1]}{color:${color}}`), css);
  }
  console.log('Next.js production HTML and extracted CSS agree');
} finally {
  fs.rmSync(cwd, { recursive: true, force: true });
}
