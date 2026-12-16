/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import { createWebpackPlugin } from 'unplugin';

import { INDEX_CSS_RE, STYLE_CSS_RE, unpluginFactory } from './core';

export function attachWebpackHooks(plugin, hookName = 'webpack') {
  const cssInjectionTarget = plugin.__stylexCssInjectionTarget;

  return {
    ...plugin,
    // Webpack's persistent cache skips transform for unchanged modules, so
    // each module keeps its rules in its build info, which the cache saves.
    async transform(code, id) {
      const result = await plugin.transform.call(this, code, id);
      const { loaderContext } = this.getNativeBuildContext?.() ?? {};
      const buildInfo = loaderContext?._module?.buildInfo;
      if (buildInfo != null) {
        const rules = plugin.__stylexGetSharedStore().rulesById.get(id);
        buildInfo.stylex = rules == null ? undefined : { id, rules };
      }
      return result;
    },
    [hookName](compiler) {
      const PLUGIN_NAME = '@stylexjs/unplugin';
      compiler.hooks.thisCompilation.tap(PLUGIN_NAME, (compilation) => {
        plugin.__stylexResetState?.();
        // StyleX CSS is added after CSS minimizers run, so follow
        // `optimization.minimize` (on by default in production mode).
        plugin.__stylexSetBundlerCssOptions?.({
          minify: compiler.options?.optimization?.minimize,
        });

        const wp = compiler.webpack || compiler.rspack || undefined;
        const stage = wp?.Compilation?.PROCESS_ASSETS_STAGE_SUMMARIZE;
        const tapOptions =
          stage != null ? { name: PLUGIN_NAME, stage } : PLUGIN_NAME;
        const toRawSource = (content) => {
          const RawSource = wp?.sources?.RawSource;
          return RawSource
            ? new RawSource(content)
            : { source: () => content, size: () => Buffer.byteLength(content) };
        };
        // Before module concatenation hides modules from the compilation.
        compilation.hooks.finishModules.tap(PLUGIN_NAME, (modules) => {
          const { rulesById } = plugin.__stylexGetSharedStore();
          for (const module of modules) {
            const stylex = module.buildInfo?.stylex;
            if (stylex != null && !rulesById.has(stylex.id)) {
              rulesById.set(stylex.id, stylex.rules);
            }
          }
        });
        compilation.hooks.processAssets.tap(tapOptions, (assets) => {
          const css = plugin.__stylexCollectCss?.();
          if (!css) return;

          const cssAssets = Object.keys(assets).filter((f) =>
            f.endsWith('.css'),
          );
          if (cssAssets.length === 0) {
            compilation.warnings.push(
              new Error(
                '[stylex] No CSS asset found to inject into. Skipping.',
              ),
            );
            return;
          }

          const pickName =
            (typeof cssInjectionTarget === 'function' &&
              cssAssets.find((f) => cssInjectionTarget(f))) ||
            cssAssets.find((f) => INDEX_CSS_RE.test(f)) ||
            cssAssets.find((f) => STYLE_CSS_RE.test(f)) ||
            cssAssets[0];

          const asset = compilation.getAsset(pickName);
          if (!asset) return;
          const existing = asset.source.source().toString();
          const next = existing ? existing + '\n' + css : css;
          compilation.updateAsset(pickName, toRawSource(next));
        });
      });
    },
  };
}

export default createWebpackPlugin((options, metaOptions) =>
  attachWebpackHooks(unpluginFactory(options, metaOptions)),
);
