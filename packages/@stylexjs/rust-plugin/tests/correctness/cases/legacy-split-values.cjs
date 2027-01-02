// legacy-expand-shorthands splits a four-sided shorthand with splitValue, which throws on a value
// that is not text, a number or null. Babel then drops the property, or throws under
// propertyValidationMode 'throw'. keyframes(), positionTry() and viewTransitionClass() hand such
// values straight to the expansion.

const H = "import * as stylex from '@stylexjs/stylex';\n";

function outcome(compile, code, options) {
  const warnings = [];
  const warn = console.warn;
  console.warn = (...args) => warnings.push(args.join(' '));
  try {
    const r = compile(H + code, { styleResolution: 'legacy-expand-shorthands', ...options });
    const rules = r.metadata.stylex.map((x) => x[1].ltr);
    warnings.push(...(r.warnings || []));
    return options.propertyValidationMode === 'warn' ? { rules, warnings } : rules;
  } catch (e) {
    return { threw: String(e && e.message).split('\n')[0].replace(/^(?:[A-Za-z]:)?[^:]*\.js: /, '') };
  } finally {
    console.warn = warn;
  }
}

const programs = {
  'keyframes-object': "export const k = stylex.keyframes({from: {margin: {default: '1px'}, color: 'red'}});\n",
  'keyframes-boolean': 'export const k = stylex.keyframes({from: {inset: true}});\n',
  'position-try-object': "export const p = stylex.positionTry({insetBlock: {default: '1px'}, bottom: '2px'});\n",
  // Babel checks every frame before it expands any.
  'keyframes-invalid-frame': 'export const k = stylex.keyframes({from: {margin: true}, to: false});\n',
  'keyframes-null-frame': "export const k = stylex.keyframes({from: {color: 'red'}, to: null});\n",
  // Inline, a frame is read with Object.entries() and not checked.
  'inline-keyframes-false-frame': 'export const s = stylex.create({a: {animationName: stylex.keyframes({from: {opacity: 0}, to: false})}});\n',
  'inline-keyframes-null-frame': 'export const s = stylex.create({a: {animationName: stylex.keyframes({from: {opacity: 0}, to: null})}});\n',
  'keyframes-trim-key': 'export const k = stylex.keyframes({from: {margin: {trim: null}, color: \'red\'}});\n',
  'view-transition-object': "export const v = stylex.viewTransitionClass({group: {borderRadius: {default: '1px'}}});\n",
};

const cases = {};
for (const [name, code] of Object.entries(programs)) {
  cases[name] = (compile) => outcome(compile, code, {});
  cases[`${name}-throw`] = (compile) => outcome(compile, code, { propertyValidationMode: 'throw' });
}
// Host values from `env`: a Date has no trim(), and a symbol frame is not an object.
const hostObject = "export const k = stylex.keyframes({from: {margin: stylex.env.value(), color: 'red'}});\n";
const env = { value: () => new Date(0), symbol: () => Symbol('s') };
cases['keyframes-host-object'] = (compile) => outcome(compile, hostObject, { env });
cases['keyframes-host-object-throw'] = (compile) => outcome(compile, hostObject, { env, propertyValidationMode: 'throw' });
cases['keyframes-symbol-frame'] = (compile) =>
  outcome(compile, 'export const k = stylex.keyframes({from: null, to: stylex.env.symbol()});\n', { env });
// An imported variable group passed where one of its variables belongs.
const group = "import {tokens} from 'tokens.stylex';\nexport const k = stylex.keyframes({from: {margin: tokens, color: 'red'}});\n";
const haste = { unstable_moduleResolution: { type: 'haste' } };
cases['keyframes-var-group'] = (compile) => outcome(compile, group, haste);
cases['keyframes-var-group-throw'] = (compile) => outcome(compile, group, { ...haste, propertyValidationMode: 'throw' });
cases['keyframes-boolean-warn'] = (compile) =>
  outcome(compile, "export const k = stylex.keyframes({from: {margin: true, color: 'red'}});\n", { propertyValidationMode: 'warn' });
module.exports = cases;
