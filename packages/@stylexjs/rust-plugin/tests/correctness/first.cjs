// The Babel plugin in a pass of its own, before the other plugins and presets of a case: the
// reference for js/babel.js, which applies all of StyleX's edits at Program enter (the Babel
// plugin folds props() and adds some declarations at Program exit, after the other plugins).
// `transformSync(code, options)` runs the plugins up to the StyleX one in a first pass, then the
// rest of the pipeline on its AST. With `alone`, the plugins before StyleX that do more than
// parse (hermes-parser's parserOverride) go to the second pass too.

function stylexFirst(babel, real, alone = false) {
  const fn = (p) => (Array.isArray(p) ? p[0] : p);
  const isReal = (p) => fn(p) === real || fn(p) === real.default;
  const parses = (p) => {
    const m = typeof fn(p) === 'string' ? require(fn(p)) : fn(p);
    const plugin = m != null && typeof m === 'object' ? m.default ?? m : null;
    return plugin != null && typeof plugin === 'object' && plugin.parserOverride != null;
  };
  return {
    transformSync(code, options) {
      const plugins = options.plugins || [];
      const i = plugins.findIndex(isReal);
      const { presets, plugins: _all, ...base } = options;
      const syntax = /\.tsx?$/.test(options.filename || '') ? ['typescript', 'jsx'] : ['jsx', 'flow'];
      const before = plugins.slice(0, i);
      const firstPlugins = [...(alone ? before.filter(parses) : before), plugins[i]];
      const later = [...(alone ? before.filter((p) => !parses(p)) : []), ...plugins.slice(i + 1)];
      const first = babel.transformSync(code, { ...base, parserOpts: options.parserOpts ?? { plugins: syntax }, plugins: firstPlugins, ast: true, code: false, sourceMaps: false });
      const r = babel.transformFromAstSync(first.ast, code, { ...base, plugins: later, presets });
      r.metadata = { ...r.metadata, stylex: first.metadata.stylex };
      return r;
    },
  };
}

module.exports = { stylexFirst };
