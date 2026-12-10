# @stylexjs/oxc-plugin

A prototype StyleX compiler written in Rust on [oxc](https://oxc.rs). It ships as a Node addon
with a `transformSync` API and a drop-in replacement for `@stylexjs/babel-plugin`. It is
private and not published.

## Status

- Passes 1037 of 1037 tests that the Babel plugin passes in its own Jest suite, with the plugin
  swapped for this one. Golden fixtures pass 8 of 8.
- Agrees with the Babel plugin on 100% of 30,000 fuzzed programs over two seeds.
- Eight example apps (Vite, Vite React, Vite RSC, webpack, Next.js, esbuild, Rspack, React
  Router) build byte-identical CSS and JS bundles.
- Per file, 45x to 70x faster than the Babel plugin on the benchmark fixtures and example apps,
  warm or with a new `classNamePrefix` per call, and faster than #2008 and the fastest other
  native StyleX compiler we compared with on every one of those files. [PERF.md](PERF.md) has
  the numbers. `yarn workspace @stylexjs/oxc-plugin bench` reproduces them.
- `yarn workspace @stylexjs/oxc-plugin build:pgo` makes an opt-in profile-guided build, 10 to
  20% faster with byte-identical output.
- Loading the addon plus the first call takes about 6.4 ms, against about 3 ms for that
  compiler and 13 ms for #2008.

## Build and test

You need Node and a Rust toolchain (1.97 or later, which oxc requires). From the repo root,
after `yarn install`:

```sh
yarn workspace @stylexjs/babel-plugin build   # the reference the tests compare against
yarn workspace @stylexjs/oxc-plugin build     # cargo build --release, copies js/stylex_oxc.node
yarn workspace @stylexjs/oxc-plugin test
```

`test` runs cargo test, the golden fixtures, the Flow fixtures and fuzzers, the js tests, a
fuzz run against the built Babel plugin, and the Babel plugin's Jest suite run twice. One run
uses the real plugin and one uses `js/babel.js`, and every test must end the same way. The root
`build` and `test:packages` scripts skip this package, because it needs Rust.

`.github/workflows/oxc-plugin.yml` runs cargo fmt, clippy `-D warnings`, the build and `test` on
Linux, macOS and Windows. The addon embeds no build-machine paths, and two builds of one commit
are byte-identical (`scripts/check-binary-paths.cjs`). After a `Cargo.lock` change, run
`node scripts/licenses.cjs` to regenerate `THIRD_PARTY_NOTICES.md` and `LICENSE_PROVENANCE.json`.
`test` fails until you do.

Use it from Node or from a Babel config:

```js
const { transformSync, processStylexRules } = require('@stylexjs/oxc-plugin');
const { code, metadata } = transformSync(source, { filename, ...stylexOptions });
// or in babel.config.js, in place of '@stylexjs/babel-plugin', with the same options
plugins: [['@stylexjs/oxc-plugin/babel', stylexOptions]];
```

`yarn workspace @stylexjs/oxc-plugin fuzz --count 5000` runs the fuzzer. `bench` compares speed
with the Babel plugin and other native compilers (see [PERF.md](PERF.md)). `build:pgo` needs `rustup component add llvm-tools` and a built Babel
plugin. It trains on the Babel plugin's test inputs and the Flow fixtures, not on the files the
speed numbers come from.

## Flow

Flow files are detected like Babel's Flow plugin does it. Their types are blanked with Flow's
own Rust parser, and `component`, `hook`, `match` and records are lowered the way
hermes-parser does. See [FLOW.md](FLOW.md). The parser comes from facebook/flow as a git
dependency, because it is not on crates.io yet. It builds on stable Rust.

## Layout

- `crates/core` is the parser-independent StyleX core.
- `crates/stylex_oxc` is the oxc front end and the napi addon.
- `crates/flow_blank` is Flow type blanking and lowering.
- `js` holds the Node API and the Babel plugin.
- `tests` and `tools` hold the golden runner, the Flow corpora, the fuzzer and the perf script.

The code and the notes call the compiler oxs.

## Provenance

`crates/core` is carved from the SWC port in #2008, with the SWC parts removed. Those crates
come from [Dwlad90/stylex-swc-plugin](https://github.com/Dwlad90/stylex-swc-plugin) under the
MIT license. `crates/core/LICENSE`, `NOTICE.md` and `PROVENANCE.md` keep the license, the
third-party notices and the upstream tree ids. `THIRD_PARTY_NOTICES.md` has the license texts
of every crate the addon is built from. The rest was written for this package, with
the Babel plugin as the behavioral spec. It does not use code from any other oxc-based StyleX
compiler.

## Known differences

Output matches the Babel plugin except where [DIFFERENCES.md](DIFFERENCES.md) says otherwise.
Through `transformSync` the output is spliced into the source, so formatting can differ.
Through `js/babel.js` Babel prints it.
