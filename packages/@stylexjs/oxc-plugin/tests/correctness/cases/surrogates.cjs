// Lone surrogates and other invalid UTF-16. Class hashes match Babel's, and code oxs did not
// change keeps its exact code units (no U+FFFD).

const H = "import * as stylex from '@stylexjs/stylex';\n";

function rules(compile, code, opts) {
  try {
    const r = compile(code, opts);
    return {
      rules: r.metadata.stylex.map((x) => [x[0], x[1].ltr]),
      fffd: r.code.includes('\uFFFD'),
      lone: (r.code.match(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g) || []).map((c) =>
        c.charCodeAt(0).toString(16),
      ),
    };
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

// The class names a props() call gives, from the compiled code.
function classNames(compile, code, opts) {
  try {
    const r = compile(code, opts);
    return { classes: (r.code.match(/className: "[^"]*"|"x[a-z0-9]+(?: x[a-z0-9]+)*"/g) || []).sort(), rules: r.metadata.stylex.map((x) => x[0]) };
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

module.exports = {
  'escape-in-value'(compile) {
    return rules(compile, H + "export const s = stylex.create({a: {content: '\"\\uD83D\"'}});\n");
  },
  'escape-low-surrogate'(compile) {
    return rules(compile, H + "export const s = stylex.create({a: {content: '\"\\uDE00x\"'}});\n");
  },
  'escaped-pair-is-not-lone'(compile) {
    return rules(compile, H + "export const s = stylex.create({a: {content: '\"\\uD83D\\uDE00\"'}});\n");
  },
  'folded-slice'(compile) {
    return rules(compile, H + "const e = '\\uD83D\\uDE00';\nexport const s = stylex.create({a: {content: '\"' + e[0] + '\"'}});\n");
  },
  'folded-from-char-code'(compile) {
    return rules(compile, H + "export const s = stylex.create({a: {content: '\"' + String.fromCharCode(0xdc00) + '\"'}});\n");
  },
  'folded-char-code-at'(compile) {
    return rules(compile, H + "const e = '\\uD800';\nexport const s = stylex.create({a: {zIndex: e.charCodeAt(0), width: e.length}});\n");
  },
  'folded-split'(compile) {
    return rules(compile, H + "const e = '\\uD83D\\uDE00'.split('');\nexport const s = stylex.create({a: {content: '\"' + e[1] + e[0] + '\"'}});\n");
  },
  'template-literal'(compile) {
    return rules(compile, H + "export const s = stylex.create({a: {content: `\"\\uD83D${'x'}\"`}});\n");
  },
  'raw-in-literal'(compile) {
    return rules(compile, H + "export const s = stylex.create({a: {content: '\"\uD83D\"'}});\n");
  },
  'raw-outside-stylex'(compile) {
    return rules(compile, H + "const keep = '\uD800';\nexport const s = stylex.create({a: {color: 'red'}});\n");
  },
  'raw-in-comment'(compile) {
    return rules(compile, H + "// note \uDC01 here\nexport const s = stylex.create({a: {color: 'red'}});\n");
  },
  'raw-in-untouched-file'(compile) {
    return rules(compile, "const keep = '\uD800';\nexport default keep;\n");
  },
  'raw-next-to-fffd'(compile) {
    return rules(compile, H + "const keep = '\uD800\uFFFD';\nexport const s = stylex.create({a: {content: '\"\\uFFFD\"'}});\n");
  },
  'key'(compile) {
    return classNames(compile, H + "export const s = stylex.create({'\\uD83D': {color: 'red'}});\nexport const p = stylex.props(s['\\uD83D']);\n");
  },
  'key-dev'(compile) {
    return classNames(compile, H + "export const s = stylex.create({'k\\uD83D': {color: 'red'}});\nexport const p = stylex.props(s['k\\uD83D']);\n", { dev: true });
  },
  'define-vars-value'(compile) {
    return rules(compile, H + "export const v = stylex.defineVars({c: '\"\\uD800\"'});\n", {
      filename: '/app/src/v.stylex.js',
      unstable_moduleResolution: { type: 'commonJS', rootDir: '/app' },
    });
  },
  'env-value'(compile) {
    return rules(compile, H + 'export const s = stylex.create({a: {content: stylex.env.c}});\n', { env: { c: '"\uD83D"' } });
  },
  'env-function-gets-and-returns'(compile) {
    const seen = [];
    const r = rules(compile, H + "export const s = stylex.create({a: {content: stylex.env.f('\\uDBFF')}});\n", {
      env: {
        f: (x) => {
          seen.push(x.length, x.charCodeAt(0));
          return `"${x}x\uDC00"`;
        },
      },
    });
    return { ...r, seen };
  },
  'astral-plane-16'(compile) {
    return rules(compile, H + "const keep = '\u{10F800}\u{10FFFF}';\nexport const s = stylex.create({a: {content: '\"\u{10FABC}\"'}});\n");
  },
  'astral-plane-16-escaped'(compile) {
    return rules(compile, H + "export const s = stylex.create({a: {content: '\"\\u{10F801}\"'}});\n");
  },
  'env-key'(compile) {
    return rules(compile, H + "export const s = stylex.create({a: {content: stylex.env['k\\uD800']}});\n", { env: { 'k\uD800': '"v"' } });
  },
  'process-stylex-rules'(compile, { processStylexRules }) {
    try {
      const r = compile(H + "export const s = stylex.create({a: {content: '\"\\uD83D\"', color: 'red'}});\n");
      const css = processStylexRules(r.metadata.stylex, { useLayers: false });
      return { css, fffd: css.includes('\uFFFD') };
    } catch (e) {
      return { threw: String(e && e.message).split('\n')[0] };
    }
  },
};
