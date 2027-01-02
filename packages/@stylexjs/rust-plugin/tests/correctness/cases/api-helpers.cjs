// Each API's evaluator knows its own StyleX helpers, as Babel's visitor for it configures
// `evaluate()`: create() does not know unstable_conditional, keyframes() and positionTry() only
// know firstThatWorks, and only create() knows when.*.

const H = "import * as stylex from '@stylexjs/stylex';\n";

// A theme file with what Babel needs to hash its variables.
const THEME = { filename: '/app/src/t.stylex.js', unstable_moduleResolution: { type: 'commonJS', rootDir: '/app' } };

function outcome(compile, code, options, extras) {
  try {
    const r = compile(H + code, options || {});
    // Theme cases compare the stylesheet, which drops the keyframes a createTheme() reads twice.
    if (options === THEME) return { css: extras.processStylexRules(r.metadata.stylex) };
    return { rules: r.metadata.stylex.map((x) => x[1].ltr) };
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  }
}

function themeWith(overrides) {
  return `export const tokens = stylex.defineVars({fade: 'none'});
export function f() {
  const fade = stylex.keyframes({'50%': {opacity: stylex.firstThatWorks('var(--x)', '0.5')}});
  const alias = fade;
  const theme = stylex.createTheme(tokens, ${overrides});
  return theme;
}
`;
}

// Bound, not returned: Babel leaves a returned call at runtime.
function transitionWith(init) {
  return `export function f() {
  const fallback = ${init};
  const transition = stylex.viewTransitionClass({group: {positionTryFallbacks: fallback}});
  return transition;
}
`;
}

const conditional = "stylex.unstable_conditional({default: 'red', '@media (min-width: 1px)': 'blue'})";
const programs = {
  'create-conditional': [`export const s = stylex.create({a: {color: ${conditional}}});\n`],
  'dynamic-conditional': [`export const s = stylex.create({a: (w) => ({width: w, color: ${conditional}})});\n`],
  'keyframes-conditional': [`export const k = stylex.keyframes({from: {color: ${conditional}}});\n`],
  // Babel's own visitor has already replaced the binding's call with its value.
  'keyframes-marker-binding': ['const marker = stylex.defaultMarker();\nexport const k = stylex.keyframes({from: {fontFamily: Object.keys(marker)[0]}});\n'],
  'keyframes-marker-in-object': [
    'const markers = {parent: stylex.defaultMarker()};\nexport const k = stylex.keyframes({from: {opacity: markers.parent.$$css ? 0 : 1}});\n',
  ],
  // Only a whole initializer is compiled on its own.
  // Babel has not replaced a defaultMarker() inside the call it is compiling.
  'define-vars-marker-object': ['const values = {a: Object.keys(stylex.defaultMarker())[0]};\nexport const tokens = stylex.defineVars(values);\n', THEME],
  'define-vars-mutated-object': ["const x = {color: 'red'}; x.color = 'blue'; export const t = stylex.defineVars(x);", THEME],
  'define-vars-mutated-after-use': ["const x = {color: 'red'}; export const t = stylex.defineVars(x); delete x.color;", THEME],
  'define-vars-mutated-default': ["const x = {default: 'red'}; (x).default = 'blue'; export const t = stylex.defineVars({color: x});", THEME],
  'define-vars-reassigned-function': ["let f = () => 'red'; f = () => 'blue'; export const t = stylex.defineVars({color: f});", THEME],
  'define-vars-before-declaration': ["export const t = stylex.defineVars(x); const x = {color: 'red'};", THEME],
  'define-vars-nested-mutated-object': ["const x = {size: 1}; x.size++; export const t = stylex.unstable_defineVarsNested(x);", THEME],
  'theme-mutated-overrides': [
    "export const t = stylex.defineVars({color: 'green'}); const x = {color: 'red'}; Object.assign((x), {color: 'blue'}); export const dark = stylex.createTheme(t, x);",
    THEME,
  ],
  'theme-nested-reassigned-overrides': [
    "export const t = stylex.unstable_defineVarsNested({color: 'green'}); let x = {color: 'red'}; x = {color: 'blue'}; export const dark = stylex.unstable_createThemeNested(t, x);",
    THEME,
  ],
  'theme-shadowed-overrides': [
    `const x = {color: 'red'};
export const t = stylex.defineVars({color: 'green'});
export function f() {
  const x = {color: 'blue'};
  const dark = stylex.createTheme(t, x);
  return dark;
}`,
    THEME,
  ],
  'define-vars-unchanged-bindings': [
    "const f = () => 'red'; const x = {color: f, size: stylex.types.length(2)}; function edit(x) { x.size++; } export const t = stylex.defineVars(x);",
    THEME,
  ],
  'keyframes-inline-marker': ['export const k = stylex.keyframes({from: {opacity: stylex.defaultMarker().$$css ? 0 : 1}});\n'],
  'keyframes-in-expression': [
    "const fade = stylex.keyframes({from: {opacity: 0}}) + '';\nexport const k = stylex.keyframes({from: {'--animation': fade}});\n",
  ],
  'theme-keyframes-binding': [themeWith('{fade}'), THEME],
  'theme-keyframes-alias': [themeWith('{fade: alias}'), THEME],
  // A cast initializer is not compiled on its own.
  'view-transition-position-try-cast': [
    `// @flow\n${transitionWith('(stylex.positionTry({top: 10}): string)')}`,
  ],
  'view-transition-position-try-parenthesized': [transitionWith('(stylex.positionTry({top: 10}))')],
  'view-transition-position-try-parenthesized-lines': [transitionWith('(\n    stylex.positionTry({top: 10}) // fallback\n  )')],
  // Babel has not compiled a declaration after the call that reads it.
  'view-transition-position-try-later': [
    'export function f() {\n  const make = () => {\n    const alias = fallback;\n    const transition = stylex.viewTransitionClass({group: {positionTryFallbacks: alias}});\n    return transition;\n  };\n  const fallback = stylex.positionTry({top: 10});\n  return make();\n}\n',
  ],
  'keyframes-cast-comment': [
    '// @flow\nexport function f() {\n  const k = (stylex.keyframes({from: {opacity: 0}}) /* c */: string);\n  return k;\n}\n',
  ],
  // A statement that starts with `as` is not a cast.
  'view-transition-position-try-no-semicolon': [
    'export function f(as) {\n  const fallback = stylex.positionTry({top: 10})\n  as(fallback);\n  const transition = stylex.viewTransitionClass({group: {positionTryFallbacks: fallback}});\n  return transition;\n}\n',
  ],
  // Inline, keyframes() takes the helpers of the API it sits in.
  'theme-inline-keyframes': [
    "export const tokens = stylex.defineVars({fade: 'none'});\nexport const theme = stylex.createTheme(tokens, {fade: stylex.keyframes({from: {opacity: stylex.firstThatWorks('var(--x)', '0')}})});\n",
    THEME,
  ],
  'create-position-try-binding-error': [
    "export function f() {\n  const fallback = stylex.positionTry({top: 'anchor(bottom)', positionTryFallbacks: stylex.positionTry({bottom: 'anchor(top)'})});\n  return stylex.create({a: {positionTryFallbacks: fallback}});\n}\n",
  ],
  'view-transition-position-try-binding': [transitionWith('stylex.positionTry({top: 10})')],
  'keyframes-when': ["export const k = stylex.keyframes({from: {color: stylex.when.ancestor(':hover')}});\n"],
  'position-try-conditional': [`export const p = stylex.positionTry({top: ${conditional}});\n`],
  'view-transition-conditional': [`export const v = stylex.viewTransitionClass({group: {animationName: ${conditional}}});\n`],
  'position-try-marker-helper': [
    "const anchor = () => `--${Object.keys(stylex.defaultMarker())[0]}`;\nexport const p = stylex.positionTry({positionAnchor: anchor(), top: 0});\n",
  ],
  'define-consts-nested-conditional': [
    `export const c = stylex.unstable_defineConstsNested({g: {a: ${conditional}}});\n`,
    { filename: '/app/src/c.stylex.js' },
  ],
};

const cases = {};
for (const [name, [code, options]] of Object.entries(programs)) cases[name] = (compile, extras) => outcome(compile, code, options, extras);
// A binding Babel compiled is not evaluated again: an env function runs once.
cases['view-transition-keyframes-binding-env'] = (compile, extras) => {
  let calls = 0;
  const code =
    'export function f() {\n  const opacity = stylex.env.next();\n  const anim = stylex.keyframes({from: {opacity}});\n  const transition = stylex.viewTransitionClass({group: {animationName: anim}});\n  return transition;\n}\n';
  const r = compile(H + code, { env: { next: () => calls++ / 2 } });
  return { css: extras.processStylexRules(r.metadata.stylex), calls };
};
module.exports = cases;
