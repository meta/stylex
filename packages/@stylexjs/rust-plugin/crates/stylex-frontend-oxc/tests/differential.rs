//! Differential tests: the oxc front end must give the IR the SWC parser
//! gives, with the same spans, raw text, node shapes and comments.

mod common;

use common::{same, same_expr, same_js, same_ts, same_tsx};
use stylex_frontend_oxc::Dialect;

#[test]
fn literals() {
  for src in [
    "a = 1; b = 1.5; c = .5; d = 1e3; e = 0x1F; f = 0o17; g = 0b101; h = 1_000;",
    "a = 10n; b = 0x1Fn; c = 1_000n; d = 0b11n; e = 0o7n;",
    "a = 'x'; b = \"y\"; c = 'it\\'s'; d = '\\n\\t\\u{1F600}\\x41';",
    "a = '\\uD800'; b = '\\uDC00\\uD800'; c = '\\uD83D\\uDE00';",
    "a = 'line\\\ncontinued';",
    "a = /ab+c/gi; b = /[/]/; c = /\\//u; d = /x/dgimsuy;",
    "a = true; b = false; c = null; d = this;",
    "a = 0.1e-5; b = 5E+2; c = 0.0; d = 1.;",
  ] {
    same_js(src);
  }
}

#[test]
fn templates() {
  for src in [
    "a = ``; b = `x`; c = `a${b}c${d}e`;",
    "a = `line\nbreak`; b = `\\n\\u0041`;",
    "a = tag`hello ${world}`; b = a.b`x`; c = tag`\\unicode and \\u{55}`;",
    "a = tag`\\xZZ ${x} \\u{FFFFFF}`;",
    "a = `${`nested ${x}`}`;",
    "a = `\\``; b = `$`; c = `$${a}`; d = `\\${a}`;",
  ] {
    same_js(src);
  }
  same_ts("const a = tag<string>`x`;");
}

#[test]
fn directives() {
  for src in [
    "'use strict';\nfunction f() { 'use strict'; 'other'; return 1; }",
    "\"use client\"\nexport default 1;",
    "function f() { 'a'\n'b'\nx }",
    "() => { 'use strict'; };",
  ] {
    same_js(src);
  }
}

#[test]
fn shebang_and_comment_only_files() {
  for src in [
    "#!/usr/bin/env node\nconsole.log(1);",
    "#!/usr/bin/env node\n// comment\nfoo();",
    "// only a comment",
    "/* only a block */",
    "// a\n/* b */\n// c\n",
    "",
    "   \n\n",
  ] {
    same_js(src);
  }
}

#[test]
fn comments() {
  for src in [
    "// leading\nconst a = 1; // trailing\n",
    "const a = /* inner */ 1;",
    "const a = 1 /* after */;",
    "foo(/* first */ a, /* second */ b /* third */);",
    "foo(a, // after comma\n b);",
    "const x = a + // after plus\n b;",
    "const x = a /* mid */ + b;",
    "/** doc */\nexport function f() {}\n/** end */",
    "const a = /*#__PURE__*/ f();\nconst b = /* @__PURE__ */ new C();",
    "if (a) { // after brace\n  b();\n} // after block\n",
    "const o = {\n  // in object\n  a: 1, // after a\n  b: 2,\n  /* before end */\n};",
    "return1();\n/* eof block */",
    "f();\n// eof line",
    "let a = 1 // after one\nlet b = 2",
    "x = [ /* empty */ ];",
    "x = `a${/* in tpl */ b}`;",
    "x = typeof /* t */ y; x = void /* v */ 0;",
    "class A { /* body */ m() {} // after m\n}",
    "x = 'str' /* after str */; y = /re/ /* after re */; z = 1n /* big */;",
    "x = a ? /* cons */ b : /* alt */ c;",
    "x = () => /* body */ 1;",
    "label: /* l */ for (;;) {}",
    "x = a /*1*/ /*2*/ ;\ny = b /*3*/\n/*4*/ c;",
    "x = a /* multi\nline */ + b;",
    "x = this /* this */; y = null /* null */; z = await /* aw */ p;",
    "x = { get /* g */ a() {}, async /* as */ b() {} };",
    "x = (/* in paren */ a);",
    "x = a.b /* member */ .c;",
    "x = a\n/* own line */\n.b;",
    "import /* i */ a /* a */ from /* f */ 'x' /* s */;",
  ] {
    same_js(src);
  }
}

#[test]
fn jsx_comments() {
  for src in [
    "x = <div>{/* child comment */}</div>;",
    "x = <div /* attr comment */ a=\"1\" /* after str */ b={c} /* after expr */ />;",
    "x = <div>\n  {/* first */}\n  text\n  {a /* after a */}\n</div>;",
    "x = <A.B /* after member */ c />;",
  ] {
    same_js(src);
  }
}

#[test]
fn parenthesized_and_sequences() {
  for src in [
    "x = (a);",
    "x = ((a, b));",
    "x = (a, b, c);",
    "(function () {})();",
    "(() => {})();",
    "x = (a + b) * c;",
    "x = (a)?.b;",
    "(a) = 1; [(a)] = b; ({ a: (b) } = c);",
    "(a)++; --(b);",
    "for ((a) of b);",
    "x = (/* c */ a /* d */);",
    "x = (a, (b, c));",
  ] {
    same_js(src);
  }
}

#[test]
fn optional_chains() {
  for src in [
    "a?.b; a?.[b]; a?.(); a?.b.c; a.b?.c; a?.b?.c;",
    "a?.b(); a?.b?.(); a.b?.().c; a?.[0]?.x(1).y;",
    "(a?.b).c; (a?.b)(); a?.b.c.d();",
    "new a.b(); a?.b.c?.[d];",
    "a?.#p; ",
    "x = a?.b!.c; y = a!?.b; z = a?.b!;",
  ] {
    if src.contains('!') {
      same_ts(src);
    } else if src.contains('#') {
      same_js(&format!("class C {{ #p; m() {{ {src} }} }}"));
    } else {
      same_js(src);
    }
  }
}

#[test]
fn expressions() {
  for src in [
    "x = a + b - c * d / e % f ** g;",
    "x = a << b >> c >>> d; y = a & b | c ^ d; z = (a && b) || c; w = c ?? d;",
    "x = a == b != c === d !== e < f > g <= h >= i;",
    "x = a in b; y = a instanceof B;",
    "x += 1; x -= 1; x *= 2; x /= 2; x %= 2; x **= 2; x <<= 1; x >>= 1; x >>>= 1;",
    "x &= 1; x |= 1; x ^= 1; x &&= 1; x ||= 1; x ??= 1;",
    "x = !a; y = -a; z = +a; w = ~a; v = typeof a; u = void a; delete a.b;",
    "x++; x--; ++x; --x; a.b++; a[b]--;",
    "x = a ? b : c ? d : e;",
    "x = new A; y = new A(); z = new A.B(1, ...c); w = new (a())();",
    "function F() { x = new.target; }",
    "x = [1, , 2, ...a, ,]; y = [,]; z = [];",
    "x = { a, b: 1, [c]: 2, 'd': 3, 4: 5, 6n: 7, ...e, f() {}, get g() { return 1; }, set g(v) {}, async h() {}, *i() {}, async *j() {} };",
    "x = { 'a-b': 1, 0x10: 2, 1.5: 3, [`t`]: 4 };",
    "x = function () {}; y = function named() {}; z = async function () {}; w = function* () {};",
    "x = a => a; y = (a, b) => a; z = async a => a; w = async (a) => { return a; }; v = () => ({});",
    "x = class {}; y = class Named extends Base {};",
    "x = a.b.c; y = a[b][c]; z = a['b']; w = a.b[c].d();",
    "x = f(...a, b); y = f()(); z = f(a)(b)(c);",
    "x = super_ => 1;",
    "async function f() { await a; for await (const x of y) {} }",
    "function* g() { yield; yield a; yield* b; }",
    "x = import('a'); y = import('b', { with: { type: 'json' } });",
    "x = import.meta.url;",
  ] {
    same_js(src);
  }
}

#[test]
fn destructuring() {
  for src in [
    "const { a, b: c, d = 1, e: f = 2, [g]: h, ...rest } = obj;",
    "const [a, , b = 1, [c], { d }, ...e] = arr;",
    "let { a: { b: [c = 1] } } = x;",
    "({ a, b: c, d = 1, ...e } = obj);",
    "[a, , b = 1, ...c] = arr;",
    "[a.b, c[d], ...e.f] = arr;",
    "({ a: b.c, d: e[f] = 1 } = obj);",
    "function f({ a, b = 1 }, [c, d] = [], ...{ length }) {}",
    "for (const { a } of b); for (let [c] in d); for ({ e } of f); for ([g] of h);",
    "try {} catch ({ message }) {} try {} catch { }",
  ] {
    same_js(src);
  }
}

#[test]
fn statements() {
  for src in [
    "if (a) b; else if (c) d; else { e; }",
    "for (;;) {} for (let i = 0; i < 1; i++) {} for (var j in k) {} for (const l of m) {}",
    "for (a in b); for (a.b of c); for (x = 0; x; ) ;",
    "while (a) b; do c; while (d); do { e } while (f)",
    "switch (a) { case 1: b; break; case 2: { c } default: d; }",
    "try { a } catch (e) { b } finally { c }",
    "outer: for (;;) { inner: while (1) { break outer; continue inner; } }",
    "label: { break label; }",
    "throw new Error('x');",
    "debugger; ;;",
    "function f() { return; } function g() { return a, b; }",
    "var a, b = 1; let c; const d = 2;",
    "{ let a; { const b = 1; } }",
  ] {
    same_js(src);
  }
  same_js("x;\nif (a) { b }\n\n;");
}

#[test]
fn functions() {
  for src in [
    "function f(a, b = 1, ...c) {}",
    "async function f() {} function* g() {} async function* h() {}",
    "export default function () {} ",
    "export default async function named() {}",
    "const o = { get a() { return 1; }, set a(v) {}, get [b]() {}, set 'c'(v) {} };",
    "x = function (a = () => {}) {};",
    "x = (a = 1, { b }, [c], ...d) => {};",
  ] {
    same_js(src);
  }
}

#[test]
fn classes() {
  for src in [
    "class A {}",
    "class A extends B { constructor() { super(); super.x(); super['y']; } }",
    "class A { static x = 1; y; 'z' = 2; [w] = 3; 4 = 5; #p = 6; static #q; }",
    "class A { m() {} static s() {} get g() {} set g(v) {} async a() {} *gen() {} async *ag() {} }",
    "class A { #m() {} get #g() {} set #g(v) {} static #s() {} }",
    "class A { static { this.x = 1; } static {} }",
    "class A { ; m() {} ; ; n() {} ; }",
    "class A { a = 1; b = 2\n c }",
    "class A { #x; has(o) { return #x in o; } }",
    "@dec class A {}",
    "@dec() @a.b class A { @dec m() {} @dec static x = 1; }",
    "export @dec class A {}",
    "@dec export class B {}",
    "export default @dec class {}",
    "x = class { [Symbol.iterator]() {} };",
    "class A { 'constructor'() {} static async *[x]() {} }",
  ] {
    same_js(src);
  }
}

#[test]
fn modules() {
  for src in [
    "import a from 'a'; import * as b from 'b'; import { c, d as e, 'f' as g } from 'c'; import h, { i } from 'd'; import j, * as k from 'e'; import 'f'; import {} from 'g';",
    "import a from 'a' with { type: 'json' }; import b from 'b' with { 'type': 'css', x: 'y' };",
    "export const a = 1; export function b() {} export class C {} export let d, e;",
    "export { a, b as c, d as 'e', f as default }; export {};",
    "export { a } from 'a'; export { default } from 'b'; export { default as c, d as e } from 'c';",
    "export * from 'a'; export * as ns from 'b'; export * as 'str' from 'c';",
    "export * from 'a' with { type: 'json' }; export { b } from 'b' with { type: 'json' };",
    "export default a + b; export default (function () {});",
    "export default class {}",
    "export default class Named extends Base {}",
    "export default function* () {}",
    "const a = 1; export { a as b };",
  ] {
    // One default export per module.
    if src.matches("export default").count() > 1 {
      for (i, chunk) in src.split("export default").enumerate() {
        if i > 0 {
          same_js(&format!("export default{chunk}"));
        }
      }
    } else {
      same_js(src);
    }
  }
}

#[test]
fn jsx() {
  for src in [
    "x = <div />;",
    "x = <div></div>;",
    "x = <div className=\"a\" id='b' data-x=\"y\" hidden />;",
    "x = <div>text &amp; more &nbsp; &#123; &#x7B; &unknown; & alone</div>;",
    "x = <div title=\"&quot;q&quot; &amp;\" />;",
    "x = <a:b c:d=\"e\" />;",
    "x = <A.B.C />; y = <this.x />; z = <Foo bar={1} />;",
    "x = <><a /><b /></>;",
    "x = <div>{a}{...b}</div>;",
    "x = <div {...props} a={b} />;",
    "x = <div>\n  line one\n  <span>{x}</span>\n</div>;",
    "x = <div a=<b /> c=<></> />;",
    "x = <div>{}</div>;",
    "x = <div>{/* c */}</div>;",
    "x = <div attr=\"line\nbreak\" />;",
    "x = <div>\\backslash and \"quotes\"</div>;",
    "x = <div aria-label=\"a\" data-test-id={1}></div>;",
    "x = <div>&#xD83D;&#xDE00; &#55357;</div>;",
  ] {
    same_js(src);
  }
  same_tsx("const x = <Foo<string> a={1} />;");
  same_tsx("const x = <div onClick={(e: Event) => f(e as any)} />;");
}

#[test]
fn ts_types() {
  for src in [
    "let a: any; let b: unknown; let c: number; let d: string; let e: boolean; let f: bigint; let g: symbol; let h: void; let i: undefined; let j: null; let k: never; let l: object;",
    "type A = string[]; type B = Array<string>; type C = [string, number?, ...boolean[]]; type D = [a: string, b?: number, ...c: boolean[]];",
    "type A = 'x' | \"y\" | 1 | -1 | 1n | -1n | true | false | `t`;",
    "type A = | 'a' | 'b'; type B = & C & D; type E = (A | B)[];",
    "type A = { a: string; b?: number; readonly c: boolean; [key: string]: any; (): void; new (): A; m(): void; n?(): void; get g(): number; set s(v: number); };",
    "type A = (a: string, b?: number, ...c: boolean[]) => void; type B = new (a: string) => A; type C = abstract new () => object;",
    "type A = <T>(a: T) => T; type B = <T extends string = 'x'>(this: Window, a: T) => void;",
    "type A = keyof T; type B = typeof x; type C = typeof x.y; type D = unique symbol; type E = readonly string[];",
    "type A = T[K]; type B = T['k']; type C = T[number]['x'];",
    "type A<T> = T extends string ? 'yes' : T extends infer U extends number ? U : never;",
    "type A = { [K in keyof T]: T[K] }; type B = { readonly [K in keyof T]?: T[K] }; type C = { -readonly [K in keyof T]-?: T[K] }; type D = { +readonly [K in keyof T]+?: T[K] }; type E = { [K in keyof T as `get${K}`]: T[K] };",
    "type A = `prefix-${string}`; type B = `${A}-${B}`;",
    "type A = import('./mod'); type B = import('./mod').T<string>; type C = typeof import('./mod');",
    "type A = A.B.C; type B = A.B<C>;",
    "function f(x: unknown): x is string { return true; } function g(x: unknown): asserts x is string {} function h(x: unknown): asserts x {}",
    "class A { isB(): this is B { return true; } }",
    "type A = (string);",
    "let a: { a: 1 }['a'];",
    "type A<in T, out U, in out V> = T; function f<const T>(a: T) {}",
    "type A = { [key: `data-${string}`]: string };",
    "type A = typeof x<string>;",
  ] {
    same_ts(src);
  }
}

#[test]
fn ts_declarations() {
  for src in [
    "interface A extends B, C.D<E> { a: string; m<T>(a: T): void; }",
    "interface A<T = string> {}",
    "enum E { A, B = 2, 'C' = 3, D = A | B }",
    "const enum E { A } declare enum F { B } declare const enum G { C }",
    "namespace N { export const a = 1; } namespace M.N.O { }",
    "module Mod { } declare module 'mod' { export const x: number; } declare module 'mod2';",
    "declare global { interface Window { a: string; } }",
    "declare const a: number; declare let b: string; declare var c; declare function f(): void; declare class C { m(): void; }",
    "declare namespace D { function f(): void; }",
    "abstract class A { abstract m(): void; abstract x: number; protected abstract y: string; }",
    "class A extends B { private a: number; protected b?: string; public c!: boolean; readonly d = 1; static readonly e = 2; declare f: number; override g = 1; }",
    "class A extends B { constructor(private a: string, public readonly b = 1, override d: X, protected c?: number) { } }",
    "class A { accessor a = 1; static accessor b; accessor #c; @dec accessor d; }",
    "class A { constructor(@inject a, @inject() b) {} m(@p x) {} }",
    "class A extends B<C> implements D, E.F<G> { }",
    "class A<T extends object = {}> { m<U>(): U { return null!; } }",
    "function f(a: string): void; function f(a: number): void; function f(a: any) {}",
    "class A { m(): void; m(a?: string): void {} }",
    "class A { [key: string]: any; static [k: number]: string; }",
    "class A { get a(): number { return 1; } set a(v: number) {} }",
    "export declare function f(): void; export declare const x: number;",
    "export type { A } from 'a'; export type { B }; import type { C } from 'c'; import { type D, E } from 'd'; import type F from 'f'; import type * as G from 'g';",
    "export type A = string; export interface B {} export enum C {} export namespace D {} export abstract class E {}",
    "export = a;",
    "export as namespace Lib;",
    "import a = require('a'); import b = A.B.C; export import c = D; import type e = require('e');",
    "export default interface I {}",
    "type A<T> = T; let x: A<string>;",
    "function f(this: Window, a: string) {}",
    "let x = <T,>(a: T): T => a;",
    "class A { #p?: string; private static readonly q: number; }",
    "declare module 'm' { import x from 'y'; export default x; }",
    "namespace A { export import B = C.D; }",
  ] {
    same_ts(src);
  }
}

#[test]
fn ts_expressions() {
  for src in [
    "x = a as string; y = a as const; z = a as unknown as T;",
    "x = a satisfies T; y = { a: 1 } satisfies R as const;",
    "x = a!; y = a!.b; z = a![0]; w = f()!; a!.b = 1;",
    "x = <string>a; y = <const>['a'];",
    "x = f<string>(a); y = new C<T>(); z = f<T>; w = a?.b<T>();",
    "x = (a as any).b; (a as any) = 1; (a!) = 2; (<any>a) = 3;",
    "const x = y as const satisfies readonly string[];",
    "for (const x of y as any[]) {}",
    "let a = b as A.B<C>;",
    "x = async <T,>(a: T): Promise<T> => a;",
    "x = function <T>(a: T): T { return a; };",
    "let v = a satisfies T;",
    "const { a, b }: { a: string; b: number } = c;",
    "let x!: number;",
    "x = (a: string, b?: number): void => {};",
    "x = ({ a }: T, [b]: U, ...c: V[]) => {};",
    "x = (...args) => args;",
    "function f(...args) {} function g([a]?: T, { b }: U = {}) {}",
  ] {
    same_ts(src);
  }
}

#[test]
fn ts_decorators() {
  for src in [
    "@Component({ selector: 'x' }) class A { @Input() a: string; @Output() b = new E(); constructor(@Inject(T) private t: T) {} @HostListener('click', ['$event']) onClick(e) {} }",
    "export @dec class A {}",
    "@dec export default class {}",
    "class A { @dec accessor x = 1; @dec static m() {} @dec #p = 1; @dec get g() { return 1; } }",
  ] {
    same_ts(src);
  }
}

#[test]
fn ts_comments() {
  for src in [
    "type A = {\n  // in type\n  a: string; // after a\n  /** doc */\n  b: number;\n};",
    "function f(a: string /* after type */, b: number): void /* ret */ {}",
    "interface I { /* first */ a: T; }",
    "type U = // after eq\n  | 'a'\n  | 'b'; // end",
    "const x = y as /* as */ T;",
    "enum E { A, // after A\n B /* after B */ }",
    "let a: Array<string> // after gt\n= [];",
  ] {
    same_ts(src);
  }
}

#[test]
fn generators_async_and_for_await() {
  for src in [
    "async function* f() { for await (const x of y) { yield await x; } }",
    "const o = { async *[Symbol.asyncIterator]() {} };",
    "async () => { await using r = getR(); using s = getS(); };",
    "for (using x of y) {} ",
  ] {
    same_js(src);
  }
}

#[test]
fn getters_setters_and_object_methods() {
  for src in [
    "x = { get a() { return 1; }, set a(v) { this._a = v; } };",
    "x = { get() {}, set() {}, async() {}, static() {}, get: 1, set: 2 };",
    "x = { 'get'() {}, get 'quoted'() {}, set 1(v) {}, get [k]() {} };",
    "class A { get() {} set() {} static get s() {} static set s(v) {} }",
  ] {
    same_js(src);
  }
}

#[test]
fn labels_and_control_flow() {
  same_js("a: b: c: for (;;) { if (x) break a; else continue c; }");
  same_js("l: { if (x) break l; }");
}

#[test]
fn crlf_and_unicode() {
  for src in [
    "const a = 1;\r\nconst b = `x\r\ny`;\r\n// c\r\n",
    "const café = 'ü'; const 𝒳 = \"😀\"; // 注释\n",
    "x = <div>\r\n  ü\r\n</div>;",
    "const a = 1;\u{2028}const b = 2;",
    "x = '\\u{10FFFF}'; y = \"\u{2028}\";",
    "const \\u0061b = 1;",
  ] {
    same_js(src);
  }
}

#[test]
fn expressions_from_snippets() {
  for src in [
    "a + b",
    "{ a: 1, b: [2, 3] }",
    "(a, b)",
    "f(x) // trailing",
    "/* leading */ a.b?.c",
    "`t${x}`",
    "() => ({})",
    "<div a=\"b\">{c}</div>",
  ] {
    same_expr(Dialect::JavaScript, src);
  }
  for src in ["a as T", "<T,>(a: T) => a", "x!", "f<string>(1)"] {
    same_expr(Dialect::TypeScript, src);
  }
}

#[test]
fn dialects() {
  same(Dialect::Tsx, "const x = <div>{(a as any).b}</div>;");
  same(Dialect::TypeScript, "const x = <any>a;");
  same(Dialect::Flow, "const a = <div />; export default a;");
}

#[test]
fn more_ts_shapes() {
  for src in [
    "enum E { ['a'] = 1 }",
    "export default abstract class A {}",
    "declare module Foo.Bar { }",
    "export type * from 'x'; export type * as ns from 'y';",
    "interface I { get(): T; set(v: T): void; get x(): T; }",
    "function f(this: T): asserts this is U {} class C { m(): asserts this {} }",
    "type A = readonly [a: string, b?: number]; type B = keyof typeof x; type C = (() => void) | null;",
    "type A = `a${`b${C}`}`; type B = Uppercase<`x`>;",
    "abstract class A extends B { protected abstract m(): void; abstract get x(): number; public static override async *g() {} }",
    "class A { m?(): void; p?: number; }",
    "let x: Array<Array<number>>; let y: Map<string, Set<number>> = z >>> 2;",
    "const a = <T,>(x: T) => x;",
    "const f = function <T>(this: void, x: T) {};",
    "let fn: typeof f<string>;",
    "a = b<c>>d; e = f < g > h;",
    "class A<const T> {} interface I<in out T> {}",
    "declare function f<T>(x: T): T; export declare abstract class B {}",
    "let x = { a: 1 } as const satisfies Record<string, number>;",
    "type F = { (x: number): string; new (x: string): F; readonly [i: number]: string };",
    "let u: undefined | void | never | unknown | object | symbol | bigint;",
    "namespace A.B { export namespace C { export const d = 1; } }",
    "declare namespace NodeJS { interface Global {} }",
    "export declare namespace N { const x: number; }",
    "type A = { a?: string, b: number, }",
    "function f(a?: string, b: number = 1) {}",
    "type A = import('./mod', { with: { 'resolution-mode': 'import' } }).T;",
  ] {
    same_ts(src);
  }
  same_tsx(
    "const a = <T,>(x: T) => x; const b = <T extends unknown>(x: T) => <div>{x as any}</div>;",
  );
}

#[test]
fn more_js_shapes() {
  for src in [
    "async(a); async => 1; x = async; var async = 1;",
    "x = { __proto__: null, 'a b': 1, async: 1, get: 2, set: 3, of: 4 };",
    "x = @dec class {};",
    "@(foo.bar) @foo.bar() @foo.bar.baz class A {}",
    "x = a ? (b, c) : d; y = (a, b) ? c : d;",
    "x = a => b => c; y = (a) => (b) => ({ c });",
    "x = () => {}; y = async () => {}; z = async x => {};",
    "x = (function f() {}).call(this); y = (class {}).name;",
    "x = a?.b?.c?.d?.(); y = a?.[b]?.[c];",
    "let a = 1, b = a++ + ++a - -a + +a;",
    "x = { 1e3: 1, 0.5: 2, 1_0: 3 };",
    "x = `${a}${b}`; y = `${a}`;",
    "x = a\n.b;",
    "x = new Foo\n(1);",
    "x = a.if.class.function.new;",
    "x = { if: 1, class: 2, new: 3 }; class A { if() {} static new() {} }",
    "export { a as if, b as default };",
    "x = -(-a); y = +(+a); z = - -a; w = !(!a);",
    "x = (a, b) => { return a; }, y = 1;",
    "for (var i = 0, j = 1; i < j; i++, j--) {}",
    "for (const [k, v] of Object.entries(o)) {}",
    "x = class extends (a, b) {};",
    "x = /=/g; y = a /= 2; z = a / b / c;",
    "x = a in b ? c : d; for (const k in o) {}",
    "label: for (;;) break label;",
  ] {
    same_js(&src.replace("\\n", "\n"));
  }
}

#[test]
fn more_comments() {
  for src in [
    "const f = (a /* a */, b) /* params */ => /* body */ a;",
    "const g = async /* async */ (a) => a;",
    "f(/* only */);",
    "x = [1, /* hole */ , 2];",
    "x = { /* empty */ };",
    "function f(/* no params */) {}",
    "function g() {\n  // only comment\n}",
    "class A {\n  // only comment\n}",
    "switch (a) {\n  // before case\n  case 1: // after case\n    b();\n  // before default\n  default:\n}",
    "x = cond // why\n  ? a // a\n  : b; // b",
    "import { a, // a\n  b, /* b */\n} from 'x';",
    "export {\n  a, // a\n  b,\n};",
    "x = <div>\n  {/* a */}\n  {/* b */ c}\n  {d /* e */}\n</div>;",
    "x = /* 1 */ ( /* 2 */ a /* 3 */ ) /* 4 */;",
    "/** @type {X} */ (x);",
    "x = a /* t1 */ /* t2 */\n/* l1 */ /* l2 */ + b;",
    "try { } /* after try */ catch { } /* after catch */ finally { }",
    "if (a) { } /* before else */ else { }",
    "do { } /* x */ while (a) /* y */;",
    "x = function /* name */ f /* params */ () /* body */ {};",
    "x = a /* before dot */ ?. /* after dot */ b;",
    "x = new /* new */ A /* args */ ();",
    "return1 /* c */ ;",
    "x = 'a' + /* c */ 'b';",
    "x = a++ /* inc */; y = -- /* dec */ b;",
  ] {
    same_js(&src.replace("\\n", "\n"));
  }
  for src in [
    "const f = <T,>(a: T /* t */): T /* ret */ => a;",
    "const x = f<T>(/* arg */ a) /* after */;",
    "let a: /* type */ string = /* init */ 'x';",
    "type T = { a: string /* a */; b /* b */: number };",
    "function f<T /* T */>(a: T): void {}",
    "const y = <T>(/* cast */ x);",
    "class C implements /* i */ I { constructor(private /* p */ a: string) {} }",
    "enum E { /* first */ A = 1 /* one */, B }",
    "const z = (a as /* t */ any) /* after */;",
    "interface I {\n  // c\n  a(): void; // after\n}",
    "type U =\n  // first\n  | 'a'\n  // second\n  | 'b';",
    "let v = a satisfies /* s */ T;",
    "const o = { m<T>(/* x */ x: T) {} };",
  ] {
    same_ts(&src.replace("\\n", "\n"));
  }
}

#[test]
fn script_and_unambiguous_modes() {
  use stylex_frontend_oxc::SourceType;
  for (src, source_type) in [
    ("var a = 1; with (a) { b; }", SourceType::Script),
    (
      "function f() { return arguments; } f();",
      SourceType::Script,
    ),
    ("var x = 010;", SourceType::Script),
    ("const a = 1;", SourceType::Unambiguous),
    ("import a from 'a'; a();", SourceType::Unambiguous),
    ("export const b = 2;", SourceType::Unambiguous),
    ("x = import.meta;", SourceType::Unambiguous),
  ] {
    let swc = common::swc_program(src, Dialect::JavaScript, source_type).expect("SWC parses");
    let oxc = common::oxc_program(src, Dialect::JavaScript, source_type).expect("oxc parses");
    assert_eq!(swc.1, oxc.1, "resolved source type for {src:?}");
    pretty_assertions::assert_eq!(swc.0, oxc.0, "IR for {src:?}");
  }
}

#[test]
fn constructors_and_class_signatures() {
  for src in [
    "class A { constructor(a: string); constructor(a: any) {} }",
    "declare class A { private constructor(); m(): void; static s: number; }",
    "abstract class A { protected constructor() { } }",
    "class A { a?; static b: number; }",
  ] {
    same_ts(src);
  }
}

#[test]
fn unsupported_input_is_an_error() {
  // oxc parses JSDoc types in TypeScript; the IR has no node for them.
  for src in ["let x: ?string;", "let y: string?;"] {
    assert!(
      common::oxc_module(src, Dialect::TypeScript).is_err(),
      "{src:?}"
    );
  }
  for src in ["let x = ;", "a b", "class { }", "<div>", "`${"] {
    assert!(common::oxc_module(src, Dialect::Tsx).is_err(), "{src:?}");
  }
  assert!(common::oxc_expr("a; b", Dialect::JavaScript).is_err());
  assert!(common::oxc_expr("", Dialect::JavaScript).is_err());
}

/// Runs `f` on a thread with a large stack, as the caller of the front end
/// does with `stacker`.
fn with_big_stack(f: impl FnOnce() + Send + 'static) {
  std::thread::Builder::new()
    .stack_size(512 * 1024 * 1024)
    .spawn(f)
    .unwrap()
    .join()
    .unwrap();
}

#[test]
fn deep_nesting() {
  with_big_stack(|| {
    let depth = 200;
    let cases = [
      (
        Dialect::JavaScript,
        format!("x = {}1{};", "(".repeat(depth), ")".repeat(depth)),
      ),
      (
        Dialect::TypeScript,
        format!("x = {}1{};", "[".repeat(depth), "]".repeat(depth)),
      ),
      (
        Dialect::TypeScript,
        format!("x = a{};", ".b".repeat(depth * 4)),
      ),
      (
        Dialect::TypeScript,
        format!("x = {}0;", "a => ".repeat(depth)),
      ),
      (
        Dialect::TypeScript,
        format!("x = {}{{}}{};", "{a: ".repeat(depth), "}".repeat(depth)),
      ),
      (
        Dialect::TypeScript,
        format!("x = 1{};", " + 1".repeat(depth * 4)),
      ),
      (
        Dialect::TypeScript,
        format!("let x: {}T{};", "Array<".repeat(depth), ">".repeat(depth)),
      ),
      (
        Dialect::TypeScript,
        format!("{}{}", "if (a) { ".repeat(depth), "}".repeat(depth)),
      ),
      (
        Dialect::TypeScript,
        format!("const {}a{} = b;", "[".repeat(depth), "]".repeat(depth)),
      ),
      (
        Dialect::Tsx,
        format!("x = {}{};", "<a>".repeat(depth), "</a>".repeat(depth)),
      ),
    ];
    for (dialect, src) in &cases {
      let (swc, oxc) = common::modules(src, *dialect);
      assert!(swc == oxc, "IR differs for a nested input: {}", &src[..40]);
    }
  });
}

#[test]
fn very_deep_nesting_lowers_or_stops_at_the_limit() {
  with_big_stack(|| {
    // Far past SWC's budgets, still within the front end's depth limits.
    for (depth, ok) in [(3000, true), (20_000, false)] {
      for src in [
        format!("x = {}1{};", "(".repeat(depth), ")".repeat(depth)),
        format!("x = a{};", "?.b".repeat(depth)),
        format!("let x: {}T{};", "Array<".repeat(depth), ">".repeat(depth)),
      ] {
        match common::oxc_module_check(&src, Dialect::TypeScript) {
          Ok(()) => assert!(ok, "{depth}: {}", &src[..20]),
          Err(error) => {
            assert!(!ok, "{depth}: {}: {error}", &src[..20]);
            assert!(error.is_resource_limit(), "{error}");
          },
        }
      }
    }
  });
}

#[test]
fn odds_and_ends() {
  for src in [
    "export { x as 'string name' }; var x;",
    "x = /(?<name>a)\\k<name>/v; y = /[\\]/]+/;",
    "x = [0.0000001, 1e21, .1e-10, 0B1, 0O7, 0XAB, 123456789012345678901234567890n];",
    "x = '\\0\\v\\b\\f'; y = \"\\u2028\\u2029\";",
    "export default async () => {};",
    "x = ({ m() { return super.x; } });",
    "do x(); while (y) z();",
    "x = <div>{'{'}<a b=\"&#x27;\" /><svg:rect /></div>;",
    "x = <A b={<C />} c={() => <D />} />;",
    "async function f() { await (a, b); }",
    "x = a ? b : c => d;",
    "x = (a, b) => (c, d);",
    "function f(a, b = a, [c] = [b], { d } = { d: c }) {}",
  ] {
    same_js(src);
  }
  for src in [
    "enum E { A = -1, B = ~2, C = 'x'.length }",
    "export declare type T = string; declare module 'a' { module 'b' {} }",
    "type A = [...B, ...C]; type D = [first: string, ...rest: number[]];",
    "let x: typeof a.b.c;",
    "x = f < T > (y); z = a < b > c;",
    "x = a ? (b) : c => d;",
    "x = a ? (b): c => d : e;",
    "class A { m(this: A, @dec x: number) {} }",
    "x = a?.b!(); y = (a?.b)!.c;",
    "let f = <T, U extends T = T>(a: T, b: U): [T, U] => [a, b];",
    "function f<T>(this: T, ...args: T[]): asserts this is NonNullable<T> {}",
    "type A = { [K in 'a' | 'b']: K }[keyof B];",
    "type A = abstract new (...args: any[]) => object;",
    "export const x = <const T,>(a: T) => a;",
  ] {
    same_ts(src);
  }
}

#[test]
fn comments_after_words() {
  // SWC's lexer makes the reserved words keyword tokens, which take no
  // trailing block comment, also as property names, as private names and
  // when spelled with escapes after the first letter. Every other word,
  // `module` and the contextual keywords included, is an identifier token.
  let words = [
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "let",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "module",
    "async",
    "of",
    "get",
    "set",
    "static",
    "type",
    "as",
    "from",
    "declare",
    "abstract",
    "namespace",
    "intrinsic",
    "target",
    "meta",
    "constructor",
    "accessor",
    "satisfies",
    "global",
    "require",
    "abc",
    "aw\\u0061it",
    "\\u0061wait",
    "modul\\u0065",
  ];
  let templates = [
    ("obj.W /* c */ + 1;", Dialect::JavaScript),
    ("obj.W // c\n+ 1;", Dialect::JavaScript),
    ("obj.W /* c */;", Dialect::JavaScript),
    ("x = a?.W /* c */ + 1;", Dialect::JavaScript),
    ("x = { W /* c */ : 1 };", Dialect::JavaScript),
    ("class A { W /* c */ () {} }", Dialect::JavaScript),
    (
      "class A { #W /* c */ = 1; m() { return #W /* d */ in this; } }",
      Dialect::JavaScript,
    ),
    ("x = <div W /* c */ ='1' />;", Dialect::JavaScript),
    ("x = <a.W /* c */ />;", Dialect::JavaScript),
    ("import { W /* c */ as b } from 'x';", Dialect::JavaScript),
    ("export { a as W /* c */ };", Dialect::JavaScript),
    ("W /* c */ + 1;", Dialect::JavaScript),
    ("x = W /* c */;", Dialect::JavaScript),
    ("type T = { W /* c */ : 1 };", Dialect::TypeScript),
    ("let a: W /* c */ = 1;", Dialect::TypeScript),
  ];
  for (template, dialect) in templates {
    for word in words {
      // Escaped words only as property and private names: JSX names take
      // no escapes, and oxc rejects an escaped keyword as an identifier.
      let name_position =
        template.contains('.') || template.contains('{') || template.contains('#');
      if word.contains('\\') && (template.contains('<') || !name_position) {
        continue;
      }
      let src = template.replace('W', word);
      if common::swc_module(&src, dialect).is_ok() {
        same(dialect, &src);
      }
    }
  }
}

#[test]
fn jsx_attribute_line_breaks() {
  // SWC's `read_jsx_str` keeps a CRLF in an attribute string and then reads
  // its `\n` a second time.
  for src in [
    "x = <a b=\"1\r\n2\" />;",
    "x = <a b='x\r\ny\r\n' c=\"\r\n\" />;",
    "x = <a b=\"1\n2\r3\u{2028}4\" />;",
    "x = <a b=\"&amp;\r\n&lt;\" />;",
    "x = <a>\r\n  text\r\n</a>;",
  ] {
    same_js(src);
  }
}

#[test]
fn intrinsic_keyword_type() {
  // SWC reads `intrinsic` as the keyword type wherever a type starts, unless
  // a `.` follows.
  for src in [
    "let a: intrinsic = 1;",
    "type T = intrinsic;",
    "type U<S extends string> = intrinsic;",
    "let b: intrinsic.X;",
    "let c: Array<intrinsic>;",
  ] {
    same_ts(src);
  }
}

/// The namespace files the binder tests use (`tests/namespaces`): the
/// binder's namespace pass runs on this IR, as SWC's runs on its own.
#[test]
fn namespace_corpus() {
  let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/namespaces");
  let mut count = 0;
  for entry in std::fs::read_dir(dir).expect("tests/namespaces") {
    let path = entry.expect("entry").path();
    let src = std::fs::read_to_string(&path).expect("read");
    if path.extension().is_some_and(|e| e == "tsx") {
      same_tsx(&src);
    } else {
      same_ts(&src);
    }
    count += 1;
  }
  assert!(count >= 25, "{count} files");
}
