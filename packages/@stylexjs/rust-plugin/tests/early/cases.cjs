// Early-error snippets for tests/early/run.cjs. Each is a whole module after a StyleX import.
module.exports = [
  ['continue-switch', 'switch (x) { case 1: continue; }'],
  ['break-label-missing', 'while (1) { break foo; }'],
  ['class-redecl', 'class K {} class K {}'],
  ['param-let', 'function f(a) { let a; }'],
  ['const-no-init', 'const z;'],
  ['with', 'with (o) {}'],
  ['delete-ident', 'delete x;'],
  ['octal-escape', "x = '\\07';"],
  ['dup-param', 'function f(a, a) {}'],
  ['new-target-top', 'new.target;'],
  ['let-let', 'let let = 1;'],
  ['export-dup-default', 'export default 1; export default 2;'],
  ['private-undeclared', 'class P { m() { this.#x; } }'],
  ['delete-private', 'class P { #x; m() { delete this.#x; } }'],
  ['static-prototype', 'class S { static prototype() {} }'],
  ['class-field-ctor', 'class F { constructor = 1; }'],
  ['getter-param', '({ get a(x) {} });'],
  ['label-fn', 'foo: function f() {}'],
  ['regex-flags', 'x = /a/gg;'],
  ['strict-implements-param', 'function f(implements) {}'],
  ['ok-fn-redecl', 'function h() {} function h() {}'],
];
module.exports.push(
  ['class-static-setter-param', 'class S { static set a() {} }'],
  ['use-strict-method', 'class M { m({a}) { "use strict"; } }'],
  ['dup-ctor-3', 'class A { constructor() {} m() {} constructor() {} }'],
  ['export-undef-and-dup', 'export { u }; let w; let w;'],
  ['octal-escape-8', "x = '\\8';"],
);
module.exports.push(
  ['forof-var', 'for (let i of a) { var i; }'],
  ['private-get-static-set', 'class P { get #a() { return 1; } static set #a(v) {} }'],
  ['ok-private-nested', 'class O { #o = 1; m() { return class { n(x) { return x.#o; } }; } }'],
  ['proto-string-key', 'x = { __proto__: 1, "__proto__": 2 };'],
  ['ok-proto-pattern', '({ __proto__: a, __proto__: b } = x);'],
  ['ok-static-block-var', 'var sv; class S { static { var sv; } }'],
  ['eval-destructure-assign', '({ eval } = o);'],
);
// Parse errors oxc words differently: Babel's text and position.
module.exports.push(
  ['let-single-statement-else', 'if (x) {} else let y = 1;'],
  ['unterminated-string', "const q = 'abc"],
  ['bigint-fraction', 'x = 1.5n;'],
  ['bigint-exponent', 'x = 1e5n;'],
  ['number-then-digit', 'x = 1n2;'],
  ['identifier-after-hex', 'x = 0x1fz;'],
  ['radix-8-digit', 'x = 0o9;'],
  ['separator-before-suffix', 'x = 1_n;'],
  ['exponent-sign-empty', 'x = 1e+;'],
);
