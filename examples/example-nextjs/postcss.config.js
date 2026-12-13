/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 *
 */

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
