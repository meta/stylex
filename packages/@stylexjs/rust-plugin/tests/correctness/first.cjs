// Runs the Babel plugin in a pass of its own before the other plugins, the reference for
// js/babel.js, which applies all StyleX edits at Program enter. With `alone`, plugins before
// StyleX that do more than parse go to the second pass too.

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
