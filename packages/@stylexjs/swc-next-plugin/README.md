# @stylexjs/swc-next-plugin

The experimental `@stylexjs/swc-next-plugin` compiles StyleX in Next.js using
[SWC plugins](https://nextjs.org/docs/architecture/nextjs-compiler#swc-plugins-experimental).
It runs the same Rust compiler as `@stylexjs/oxc-plugin` inside WebAssembly.

## Next.js App Router

Install `@stylexjs/stylex` in your application. For a static stylesheet,
install the SWC plugin, PostCSS plugin and OXC compiler as development dependencies.

```sh
npm install -D @stylexjs/swc-next-plugin @stylexjs/postcss-plugin @stylexjs/oxc-plugin
```

Use SWC for the JavaScript transform and PostCSS for CSS extraction. Omit the
`withStylex` wrapper and any StyleX Babel plugin so each module is transformed
once. Keep the compiler options identical in both configurations.

```js
// stylex.options.js
module.exports = {
  dev: process.env.NODE_ENV === 'development',
  runtimeInjection: false,
};
```

```js
// next.config.js
const options = require('./stylex.options');
module.exports = {
  experimental: {
    swcPlugins: [['@stylexjs/swc-next-plugin', options]],
  },
};
```

```js
// postcss.config.js
module.exports = {
  plugins: {
    '@stylexjs/postcss-plugin': {
      ...require('./stylex.options'),
      compiler: 'oxc',
      include: ['app/**/*.{js,jsx,ts,tsx}', 'components/**/*.{js,jsx,ts,tsx}'],
    },
  },
};
```

Adjust `include` to cover every file that declares styles. Add `@stylex;` to a
global CSS file imported by your root layout. PostCSS scans the source and
replaces the directive with the matching rules.

## Runtime injection

For client-only usage, configure `swcPlugins: [['@stylexjs/swc-next-plugin', {}]]`
without PostCSS. The plugin defaults to `runtimeInjection: true` because SWC
has no Babel metadata channel. Server Components need a separate CSS extraction
step so their styles reach the browser.

## Compatibility

This build targets Next.js 16.4.5 and `swc_core` 79. SWC's plugin interface is
experimental. Check compatibility before changing Next.js versions.

The plugin accepts JSON options. JavaScript callbacks, expressions requiring
Node's regular expression or locale APIs, and Flow input require the OXC adapter.
For projects that depend on Node filesystem resolution of imported theme files,
use the PostCSS plugin's `withStylex` loader with `compiler: 'oxc'`.

## Building from this repository

Install the repository dependencies first. Run these commands from the repository root.

```sh
rustup target add wasm32-wasip1
yarn workspace @stylexjs/swc-next-plugin build
yarn workspace @stylexjs/swc-next-plugin test
```

With the OXC package built, add `--compare-oxc` to the test command to check
that the extracted CSS matches the rules emitted by SWC. Run
`yarn workspace @stylexjs/swc-next-plugin test:build` to check the HTML and
extracted stylesheet of a production Next.js app.
