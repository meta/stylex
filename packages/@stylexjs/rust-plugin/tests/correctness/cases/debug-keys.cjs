const H = "import * as stylex from '@stylexjs/stylex';\nconst red = 'red';\nconst other = 'red';\n";

function debugData(compile, namespaces) {
  const r = compile(`${H}export const s = stylex.create({\n${namespaces}\n});\n`, {
    filename: '/app/src/a.js',
    debug: true,
    enableDebugDataProp: true,
    enableDevClassNames: false,
  });
  return r.code.match(/\$\$css: (?:"[^"]*"|true)/g);
}

const namespaces = {
  'computed-identifier': "[red]: {color: 'red'},\nblue: {color: 'blue'}",
  'computed-identifier-other-name': "[other]: {color: 'red'},\nblue: {color: 'blue'}",
  'computed-string': "['red']: {color: 'red'}",
  'computed-template': "[`red`]: {color: 'red'}",
  'computed-in-parentheses': "[(red)]: {color: 'red'},\n[('blue')]: {color: 'blue'}",
  numbers: "1: {color: 'red'},\n[2]: {color: 'blue'},\n1e21: {color: 'green'}",
  'first-of-two-keys': "a: {color: 'red'},\n['a']: {color: 'blue'}",
};

const cases = {};
for (const [name, text] of Object.entries(namespaces)) cases[name] = (compile) => debugData(compile, text);
module.exports = cases;
