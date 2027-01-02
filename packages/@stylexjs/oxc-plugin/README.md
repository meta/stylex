# @stylexjs/oxc-plugin

A StyleX compiler written in Rust on [oxc](https://oxc.rs). It takes the same options and
produces the same output as `@stylexjs/babel-plugin`.

This package is experimental. Please report any difference from the Babel plugin.

## Install

```sh
npm install --save-dev @stylexjs/oxc-plugin
```

Prebuilt binaries cover macOS, Linux (glibc and musl) and Windows on x64 and arm64. You don't
need Rust to use it.

The Node adapter and its Babel entry point use the [shared compiler](../../../crates/stylex-compiler)
alongside [`@stylexjs/swc-next-plugin`](../swc-next-plugin), which runs inside Next.js SWC.

## Usage

Use it in place of `@stylexjs/babel-plugin` in your Babel config:

```js
// babel.config.js
module.exports = {
  plugins: [['@stylexjs/oxc-plugin/babel', stylexOptions]],
};
```

With `@stylexjs/unplugin/vite`, use `stylex({ compiler: 'oxc' })`.
With `@stylexjs/rollup-plugin`, use `stylexPlugin({ compiler: 'oxc' })`.
With `@stylexjs/cli`, pass `--compiler oxc`.

With Next.js, use `@stylexjs/postcss-plugin` with `compiler: 'oxc'` and no Babel config:

```js
// postcss.config.js
module.exports = {
  plugins: { '@stylexjs/postcss-plugin': { compiler: 'oxc', ...stylexOptions } },
};

// next.config.js
const { withStylex } = require('@stylexjs/postcss-plugin/next');
module.exports = withStylex({});
```

Or call it directly:

```js
const { transformSync, processStylexRules } = require('@stylexjs/oxc-plugin');

const { code, map, metadata } = transformSync(source, { filename, ...stylexOptions });
const css = processStylexRules(metadata.stylex, { useLayers: true });
```

`transformSync` splices its output into the source, so formatting can differ from Babel's. The
Babel plugin applies the compiler's edits to Babel's own AST and lets Babel print the file.

## Flow

Files with a `@flow` pragma or a `.js.flow` extension are parsed with Flow's own parser, or with
oxc when they only use type syntax TypeScript shares with Flow (the same result, faster).
`component`, `hook` and `match` are lowered the way hermes-parser does it. Set `flow: 'all'` or
`flow: false` to override detection.

## Building

You'll need Node and a Rust toolchain. From the repo root, after `yarn install`:

```sh
yarn workspace @stylexjs/babel-plugin build   # the tests compare against it
yarn workspace @stylexjs/oxc-plugin build
yarn workspace @stylexjs/oxc-plugin test
```

After a `Cargo.lock` change, run `node tools/rust/licenses.cjs` from the repository root to regenerate the license files.

`crates/core` comes from [stylex-swc-plugin](https://github.com/Dwlad90/stylex-swc-plugin) under
the MIT license. See its [NOTICE](../../../crates/core/NOTICE.md).

Known differences from the Babel plugin are listed in [DIFFERENCES.md](DIFFERENCES.md).
