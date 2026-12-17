/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */
import type { PluginCreator } from 'postcss';
import type { Options as StyleXOptions } from '@stylexjs/babel-plugin';

export type PluginOptions = Partial<StyleXOptions> & {
  /**
   * Compile StyleX in this plugin instead of your Babel config's StyleX plugin.
   * `'rust'` needs `@stylexjs/rust-plugin` installed in the project.
   */
  compiler?: 'babel' | 'rust';
  cwd?: string;
  babelConfig?: {
    plugins?: ReadonlyArray<unknown>;
    presets?: ReadonlyArray<unknown>;
    configFile?: string | false;
    [option: string]: unknown;
  };
  include?: ReadonlyArray<string>;
  exclude?: ReadonlyArray<string>;
  useCSSLayers?: boolean;
};

declare const plugin: PluginCreator<PluginOptions>;
export = plugin;
