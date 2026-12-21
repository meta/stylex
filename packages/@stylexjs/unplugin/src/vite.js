/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import path from 'node:path';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import { createVitePlugin } from 'unplugin';

import { devInjectMiddleware } from './dev-inject-middleware';
import {
  DEV_CSS_PATH,
  VIRTUAL_STYLEX_RUNTIME_SCRIPT,
  VIRTUAL_STYLEX_CSS_ONLY_SCRIPT,
} from './consts';
import {
  INDEX_CSS_RE,
  STYLE_CSS_RE,
  emitCssPerChunk,
  pickCssAssetFromRollupBundle,
  pickViteLightningcssOptions,
  replaceCssAssetWithHashedCopy,
  unpluginFactory,
} from './core';

// Vite resolves `build.cssMinify` per environment; `false` turns it off.
function resolveViteCssMinify(buildConfig) {
  if (!buildConfig || buildConfig.cssMinify === undefined) return undefined;
  return Boolean(buildConfig.cssMinify);
}

function attachViteHooks(plugin) {
  const cssInjectionTarget = plugin.__stylexCssInjectionTarget;
  const devMode = plugin.__stylexDevMode;
  const stylexPackages = plugin.__stylexPackages;
  const shared = plugin.__stylexGetSharedStore?.();
  let viteServer = null;
  let viteOutDir = null;
  let cssInjectedInGenerateBundle = false;
  let emittedPerChunkCss = false;

  let viteLibMode = true;

  // Vite 6+ builds each environment with its own `build.cssMinify`.
  function syncEnvironmentCssMinify(ctx) {
    const minify = resolveViteCssMinify(ctx?.environment?.config?.build);
    if (minify !== undefined) {
      plugin.__stylexSetBundlerCssOptions?.({ minify });
    }
  }

  return {
    ...plugin,
    config(config) {
      viteLibMode = Boolean(config?.build?.lib);
      // Use the lightningcss options the app wrote (`css.lightningcss`), e.g.
      // its `targets`, so they do not have to be repeated in
      // `lightningcssOptions`. Read before Vite resolves the config, which
      // fills in its own default `targets` when `css.transformer` is
      // 'lightningcss'.
      plugin.__stylexSetBundlerCssOptions?.({
        lightningcss: pickViteLightningcssOptions(config?.css?.lightningcss),
      });
      if (!stylexPackages || stylexPackages.length === 0) return;
      const addExcludes = (existing = []) =>
        Array.from(new Set([...existing, ...stylexPackages]));
      return {
        optimizeDeps: {
          ...(config?.optimizeDeps || {}),
          exclude: addExcludes(config?.optimizeDeps?.exclude || []),
        },
        ssr: {
          ...(config?.ssr || {}),
          optimizeDeps: {
            ...(config?.ssr?.optimizeDeps || {}),
            exclude: addExcludes(config?.ssr?.optimizeDeps?.exclude || []),
          },
        },
      };
    },
    configResolved(config) {
      try {
        viteOutDir = config.build?.outDir || viteOutDir;
      } catch {}
      // Minify StyleX CSS like the rest of the app's CSS in `vite build`
      // (#2023). The dev server keeps readable output.
      plugin.__stylexSetBundlerCssOptions?.({
        minify:
          config.command === 'build'
            ? resolveViteCssMinify(config.build)
            : undefined,
      });
    },
    configureServer(server) {
      viteServer = server;
      if (devMode === 'full') {
        server.middlewares.use(devInjectMiddleware);
      }
      server.middlewares.use((req, res, next) => {
        if (!req.url) return next();
        if (req.url.startsWith(DEV_CSS_PATH)) {
          res.statusCode = 200;
          res.setHeader('Content-Type', 'text/css');
          res.setHeader('Cache-Control', 'no-store');
          const css = plugin.__stylexCollectCss?.();
          res.end(css || '');
          return;
        }
        next();
      });
      if (shared) {
        let lastVersion = shared.version;
        const interval = setInterval(() => {
          const curr = shared.version;
          if (curr !== lastVersion) {
            lastVersion = curr;
            try {
              server.ws.send({
                type: 'custom',
                event: 'stylex:css-update',
              });
            } catch {}
          }
        }, 150);
        // This dev-only polling timer must never keep the process alive. Under
        // Vitest (and Vite middleware mode) the server has no `httpServer`, so
        // the `close` cleanup below is skipped; a still-referenced interval
        // would then leak and hang the process on exit (~10s under
        // `vitest run`) (#1836).
        if (typeof interval.unref === 'function') {
          interval.unref();
        }
        server.httpServer?.once('close', () => clearInterval(interval));
        // Exposed so tests (and hosts that tear the server down without an
        // `httpServer` close event) can observe/clear the timer.
        server.__stylexSharedPollingInterval = interval;
      }
    },
    resolveId(id) {
      if (devMode === 'full' && id === 'virtual:stylex:runtime') {
        return '\0virtual:stylex:runtime';
      }
      if (devMode === 'css-only' && id === 'virtual:stylex:css-only') {
        return '\0virtual:stylex:css-only';
      }
      return null;
    },
    load(id) {
      if (devMode === 'full' && id === '\0virtual:stylex:runtime') {
        return VIRTUAL_STYLEX_RUNTIME_SCRIPT;
      }
      if (devMode === 'css-only' && id === '\0virtual:stylex:css-only') {
        return VIRTUAL_STYLEX_CSS_ONLY_SCRIPT;
      }
      return null;
    },
    transformIndexHtml() {
      if (devMode !== 'full') return null;
      if (!viteServer) return null;
      const base = viteServer.config.base ?? '';
      return [
        {
          tag: 'script',
          attrs: {
            type: 'module',
            src: path.join(base, '/@id/virtual:stylex:runtime'),
          },
          injectTo: 'head',
        },
        {
          tag: 'link',
          attrs: {
            rel: 'stylesheet',
            href: path.join(base, DEV_CSS_PATH),
          },
          injectTo: 'head',
        },
      ];
    },
    async handleHotUpdate(ctx) {
      const base = ctx.server.config.base ?? '';
      const cssMod = ctx.server.moduleGraph.getModuleById(
        path.join(base, 'virtual:stylex:css-module'),
      );
      if (cssMod) {
        ctx.server.moduleGraph.invalidateModule(cssMod);
      }
      try {
        ctx.server.ws.send({
          type: 'custom',
          event: 'stylex:css-update',
        });
      } catch {}
    },
    generateBundle(options, bundle) {
      syncEnvironmentCssMinify(this);
      // Vite drops CSS from server bundles, so per-chunk stylesheets fall
      // back to the aggregated behavior there.
      const server = this.environment?.config?.consumer === 'server';
      // Reset the injection flag per output too, but only with cssCodeSplit
      // on — off must behave as before.
      emittedPerChunkCss =
        !server &&
        viteLibMode &&
        emitCssPerChunk(this, options, bundle, plugin);
      if (plugin.__stylexCssCodeSplit) {
        cssInjectedInGenerateBundle = false;
      }
      if (emittedPerChunkCss) return;
      const css = plugin.__stylexCollectCss?.();
      if (!css) return;
      const target = pickCssAssetFromRollupBundle(bundle, cssInjectionTarget);
      if (target) {
        const current =
          typeof target.source === 'string'
            ? target.source
            : target.source?.toString() || '';
        const nextSource = current ? current + '\n' + css : css;
        replaceCssAssetWithHashedCopy(this, bundle, target, nextSource);
        cssInjectedInGenerateBundle = true;
      }
    },
    async writeBundle(options, bundle) {
      if (emittedPerChunkCss || cssInjectedInGenerateBundle) return;
      syncEnvironmentCssMinify(this);
      const css = plugin.__stylexCollectCss?.();
      if (!css) return;
      const target = pickCssAssetFromRollupBundle(bundle, cssInjectionTarget);
      const outDir =
        options?.dir ||
        (options?.file ? path.dirname(options.file) : viteOutDir);
      if (!outDir) return;
      try {
        await fsp.mkdir(outDir, { recursive: true });
      } catch {}
      let outfile;
      if (!target) {
        try {
          const assetsDir = path.join(outDir, 'assets');
          if (fs.existsSync(assetsDir)) {
            const files = fs
              .readdirSync(assetsDir)
              .filter((f) => f.endsWith('.css') && !f.endsWith('.stylex.css'));
            const pick =
              files.find((f) => INDEX_CSS_RE.test(f)) ||
              files.find((f) => STYLE_CSS_RE.test(f)) ||
              files[0];
            if (pick) outfile = path.join(assetsDir, pick);
          }
        } catch {}
        if (!outfile) {
          const assetsDir = path.join(outDir, 'assets');
          try {
            await fsp.mkdir(assetsDir, { recursive: true });
          } catch {}
          const fallback = path.join(assetsDir, 'stylex.css');
          await fsp.writeFile(fallback, css, 'utf8');
          return;
        }
      } else {
        outfile = path.join(outDir, target.fileName);
      }
      try {
        const current = fs.readFileSync(outfile, 'utf8');
        if (!current.includes(css)) {
          await fsp.writeFile(
            outfile,
            current ? current + '\n' + css : css,
            'utf8',
          );
        }
      } catch {}
    },
  };
}

export default createVitePlugin((options, metaOptions) =>
  attachViteHooks(unpluginFactory(options, metaOptions)),
);
