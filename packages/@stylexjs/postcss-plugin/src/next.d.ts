/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */
import type { PluginOptions } from './index';

/**
 * Adds the StyleX loader to a Next config for webpack and Turbopack. The
 * options default to the `@stylexjs/postcss-plugin` entry of the project's
 * PostCSS config.
 */
export function withStylex<T extends object>(
  nextConfig?: T,
  stylexOptions?: PluginOptions,
): T;
