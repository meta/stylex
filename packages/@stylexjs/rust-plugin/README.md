# @stylexjs/rust-plugin

A native Rust implementation of the StyleX compiler. It takes the same options as
`@stylexjs/babel-plugin` and produces the same output; the Babel plugin's
unchanged test suite runs against it. The compiler core is based on
[stylex-swc-plugin](https://github.com/Dwlad90/stylex-swc-plugin) by Vladislav
Buinovski (MIT); see `THIRD_PARTY_NOTICES.md`. It is vendored in `crates/` at
0.19.2 with the changes listed in `crates/PROVENANCE.md`.

The package is private: the native addon is built from source
(`npm run build:native`); no prebuilt binaries are published.

## Usage

```js
const { transformSync, processStylexRules } = require('@stylexjs/rust-plugin');

const { code, map, metadata } = transformSync(source, {
  filename: '/src/Button.js',
  sourceMaps: true,
  unstable_moduleResolution: { type: 'commonJS', rootDir: process.cwd() },
});
const css = processStylexRules(metadata.stylex, { useLayers: true });
```

Function-valued options (`env` functions, custom module resolution,
`debugFilePath`) are called on the calling JavaScript thread.

When other Babel plugins must run first, use the Babel adapter in place of
`@stylexjs/babel-plugin`:

```js
plugins: [myPlugin, [require('@stylexjs/rust-plugin/babel'), stylexOptions]];
```

## Parsers

The compiler has two parser front ends: [SWC](https://swc.rs) and
[oxc](https://oxc.rs). Both produce the same output; the rest of the compiler is
shared. SWC is the default.

```js
transformSync(source, { filename, parser: 'oxc' });
```

- `parser`: `'swc'` or `'oxc'`. Without it, the `STYLEX_PARSER` environment
  variable decides, else the default (SWC when the build includes it, else
  oxc). An unknown name, or a parser the build does not include, is an error.
- `parsers()` returns the parsers the build includes, default first.
- Flow: oxc does not parse Flow. With `parser: 'oxc'`, a `.js` file without
  Flow syntax is read by oxc as it is; any other file is read by Flow's own
  parser, its Flow-only syntax is replaced with spaces, and oxc reads the
  rest. Spans stay those of the original text, so the output keeps every type.
  Flow the oxc front end does not support (a few `match` patterns) goes to
  SWC's Flow parser when the build includes SWC; a build with oxc only
  reports it as an error.
- The oxc front end also hands SWC the rare inputs it cannot take exactly as
  Babel does: raw `>` or `}` in JSX text, and nesting past its stack bounds
  (including very many unclosed brackets in one element's JSX text). A build
  with oxc only reports those as errors.

Builds choose which parsers to compile in, with Cargo features `frontend-swc`
and `frontend-oxc` (both on by default), or for the Node addon
`STYLEX_NATIVE_PARSERS`:

```bash
STYLEX_NATIVE_PARSERS=oxc npm run build:native --workspace @stylexjs/rust-plugin       # oxc only
STYLEX_NATIVE_PARSERS=swc npm run build:native --workspace @stylexjs/rust-plugin       # SWC only
cargo build --release --no-default-features --features node,frontend-oxc               # same, from Cargo
```

An oxc-only build links no SWC parser, codegen or transforms (it keeps the
SWC AST crates the compiler core works on) and is smaller; it reads Flow with
Flow's parser. Design and measurements: `docs/oxc-front-end.md`.

## Differences from the Babel plugin

- A shadowed `stylex` import or namespace parameter is left as authored.
- Styles that read function parameters, local types or `this` stay in their scope.
- Spread in array literals and in arguments to pure builtins evaluates.
- Optional member reads (`obj?.color`) evaluate.
- `==` and `!=` use JavaScript semantics.
- Functions defined in the file and called later evaluate; a read before its declaration is refused in every order.
- Property reads on arrow functions are refused.
- `stylex.when.ancestor(1)` reports an error instead of crashing.
- Theme variable groups joined or converted to text through array helpers (`[colors].map(g => g).join('')`) are refused; token reads through them work.
- `stylex.props`/`attrs` calls with nested conditional dynamic styles stay runtime calls.
- An inline object passed as `sx` compiles to its styles (the Babel plugin emits `style="[object Object]"`).
- `experimental_crossFileParsing` imports compile as `commonJS` ones do; the Babel plugin rejects every imported file in this mode.
- StyleX code another plugin adds during the traversal is compiled; the Babel plugin can leave it uncompiled.
- A `defineConsts` value of `NaN` or `±Infinity` is the string `"NaN"` or `"Infinity"` in the metadata, where Babel has the number; the generated code and CSS are the same.
- In the Babel adapter, a later plugin that rewrites a definition another depends on fails the build (copied, rather than moved, compiled nodes are not detected).

## Development

```bash
npm run build:native --workspace @stylexjs/rust-plugin   # release build, copies native/*.node
npm run test:native --workspace @stylexjs/rust-plugin    # Rust tests, native API, Babel suite
npm run test:parity --workspace @stylexjs/rust-plugin -- babel  # reference run of the Babel suite
npm run bench --workspace @stylexjs/rust-plugin          # whole-file timings against Babel
```

- `THIRD_PARTY_NOTICES.md`: licenses of the native addon's dependencies.
