# Next.js example using StyleX

This is a [Next.js](https://nextjs.org/) project bootstrapped with
[`create-next-app`](https://github.com/vercel/next.js/tree/canary/packages/create-next-app)
which then uses the StyleX PostCSS plugin to compile StyleX. It needs no Babel
config, so Next.js keeps compiling the app with SWC.

## Getting Started

First, run the development server:

```bash
npm run example:dev
# or
yarn example:dev
# or
pnpm example:dev
# or
bun example:dev
```

Open [http://localhost:3000](http://localhost:3000) with your browser to see the
result.

You can start editing the page by modifying `app/page.tsx`. The page
auto-updates as you edit the file.

This project uses
[`next/font`](https://nextjs.org/docs/basic-features/font-optimization) to
automatically optimize and load Inter, a custom Google Font.

## Setup

Enabling StyleX compilation involves three steps:

### Define the `postcss.config.js`

```js
const path = require('path');

const dev = process.env.NODE_ENV !== 'production';

module.exports = {
  plugins: {
    '@stylexjs/postcss-plugin': {
      // 'rust' compiles faster and needs @stylexjs/rust-plugin.
      compiler: 'babel',
      include: ['app/**/*.{js,jsx,ts,tsx}', 'components/**/*.{js,jsx,ts,tsx}'],
      // StyleX options. See all options in the babel plugin configuration docs:
      // https://stylexjs.com/docs/api/configuration/babel-plugin/
      dev,
      runtimeInjection: false,
      enableInlinedConditionalMerge: true,
      treeshakeCompensation: true,
      aliases: {
        '@/*': [path.join(__dirname, '*')],
      },
      unstable_moduleResolution: {
        type: 'commonJS',
      },
      useCSSLayers: true,
    },
    autoprefixer: {},
  },
};
```

The `include` property takes a list of glob patterns to find all the files where
styles should be extracted. The other options are StyleX options.

### Wrap the Next.js config with `withStylex`

```js
const { withStylex } = require('@stylexjs/postcss-plugin/next');

module.exports = withStylex({});
```

`withStylex` reads the StyleX options from `postcss.config.js` and compiles
StyleX in the files that import it, with webpack or Turbopack.

### Ensure a CSS file is imported by every route of your app

It's usually best to do this by global layout. The CSS file _must_ contain the
`@stylex` directive.

```css
/**
 * Any reset styles
 */
@layer resets {
  * {
    box-sizing: border-box;
    padding: 0;
    margin: 0;
  }
}

/**
 * The @stylex directive is used by the @stylexjs/postcss-plugin.
 * It is automatically replaced with generated CSS during builds.
 */
@stylex;
```
