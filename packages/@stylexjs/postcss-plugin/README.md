# @stylexjs/postcss-plugin

## Documentation Website

[https://stylexjs.com](https://stylexjs.com)

## Installation

Install the package by using:

```bash
npm install --save-dev @stylexjs/postcss-plugin autoprefixer
```

or with yarn:

```
yarn add --dev @stylexjs/postcss-plugin autoprefixer
```

Add the following to your `postcss.config.js`

```javascript
// postcss.config.js
module.exports = {
  plugins: {
    '@stylexjs/postcss-plugin': {
      include: ['src/**/*.{js,jsx,ts,tsx}'],
    },
    autoprefixer: {},
  },
};
```

Add the following to your `babel.config.js`

```javascript
import styleXPlugin from '@stylexjs/babel-plugin';

const config = {
  plugins: [
    [
      styleXPlugin,
      {
        // Required for this plugin
        runtimeInjection: false,
        dev: true,
        // Set this to true for snapshot testing
        // default: false
        test: false,
        // Required for CSS variable support
        unstable_moduleResolution: {
          // type: 'commonJS' | 'haste'
          // default: 'commonJS'
          type: 'commonJS',
          // The absolute path to the root directory of your project
          rootDir: __dirname,
        },
      },
    ],
  ],
};

export default config;
```

Add the following to `src/stylex.css`

```css
/**
 * The @stylex directive is used by the @stylexjs/postcss-plugin.
 * It is automatically replaced with generated CSS during builds.
 */
@stylex;
```

Then, import this file from your application entrypoint:

```javascript
// src/index.js
import './stylex.css';
```

## Next.js

Next.js needs no Babel config. Put the StyleX options in `postcss.config.js` and
wrap your Next config with `withStylex`:

```js
// postcss.config.js
module.exports = {
  plugins: {
    '@stylexjs/postcss-plugin': {
      compiler: 'babel', // or 'rust' with @stylexjs/rust-plugin installed
      include: ['app/**/*.{js,jsx,ts,tsx}', 'components/**/*.{js,jsx,ts,tsx}'],
      unstable_moduleResolution: { type: 'commonJS' },
    },
  },
};
```

```js
// next.config.js
const { withStylex } = require('@stylexjs/postcss-plugin/next');

module.exports = withStylex({});
```

Then add `@stylex;` to your global CSS file. `withStylex` reads the options from
your PostCSS config and adds `@stylexjs/postcss-plugin/loader` for webpack and
Turbopack. The loader compiles only the files that import StyleX, so SWC still
compiles the rest of the app. In `node_modules` it compiles only the direct
dependencies that use StyleX (the ones [include](#include) discovers) and
`transpilePackages`. With an explicit `include`, list their files there too so
their CSS is collected. Pass the options as a second argument to override them.
For Turbopack they must be plain data. Turbopack needs Next 15.3 or later.
`withStylex` also takes a Next config function, and returns a config function
when it gets one or when the PostCSS config can only be imported (ESM with
top-level await).

## Plugin Options

### compiler

```js
compiler: 'babel' | 'rust'; // Default: unset
```

When set, the plugin compiles StyleX itself, with the other options here as
StyleX options (`dev`, `aliases`, `unstable_moduleResolution` and so on), and
your Babel config should not include `@stylexjs/babel-plugin`. `'rust'` uses
`@stylexjs/rust-plugin`, which must be installed in your project. It skips Babel
when `babelConfig` has no plugins or presets and no project Babel config
applies. Set `babelConfig.configFile: false` to ignore the project's
`babel.config`.

---

### include

```js
include: string[] // Default: auto-discovered
```

Array of paths or glob patterns to compile.

When omitted, the plugin auto-discovers source files in the project `cwd` and
direct dependencies that use StyleX.

---

### exclude

```js
exclude: string[] // Default: []
```

Array of paths or glob patterns to exclude from compilation. Paths in exclude
take precedence over include.

When `include` is omitted, the plugin automatically excludes common build and
dependency folders (for example `node_modules`, `.next`, `dist`, `build`) to
keep discovery focused on source files.

---

### cwd

```js
cwd: string; // Default: process.cwd()
```

Working directory for the plugin; defaults to process.cwd(). Dependency paths
and Babel config resolution use this value.

---

### babelConfig

```js
babelConfig: object; // Default: {}
```

Options for Babel configuration. By default, the plugin reads from
babel.config.js in your project. For custom configurations, set babelrc: false
and specify desired options. Refer to
[Babel Config Options](https://babeljs.io/docs/options) for available options.

---

### useCSSLayers

```js
useCSSLayers: boolean; // Default: false
```

Enabling this option switches Stylex from using `:not(#\#)` to using `@layers`
for handling CSS specificity.

---

### importSources

```js
importSources: Array<string | { from: string, as: string }>; // Default: ['@stylexjs/stylex', 'stylex']
```

Possible strings where you can import stylex from. Files that do not match the
import sources may be skipped from being processed to speed up compilation.

When omitted, the plugin will infer `importSources` from your
`@stylexjs/babel-plugin` options (if present) and still include the default
StyleX sources.

---

## Debugging auto-discovery

Set `STYLEX_POSTCSS_DEBUG=1` to print resolved plugin inputs, including:

- resolved `importSources` and where they came from
- final `include` and `exclude` globs
- discovered dependency directories
