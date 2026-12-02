//! Differential tests of the binder against SWC's resolver on tricky scoping.
//! Each case must give the same context partition as SWC (see
//! `support/binder_diff.rs`).

#[path = "support/binder_diff.rs"]
mod binder_diff;

use binder_diff::{Options, Outcome, compare, es_syntax, swc_syntax};

fn check_with(path: &str, src: &str, syntax: swc_ecma_parser::Syntax) -> binder_diff::Compared {
  match compare(path, src, syntax, Options::default()) {
    Outcome::Compared(c) => {
      assert!(
        c.mismatches.is_empty() && c.unmatched.is_empty(),
        "{path}: binder differs from SWC\n{src}\nmismatches: {:#?}\nunmatched: {:#?}",
        c.mismatches,
        c.unmatched
      );
      assert!(c.items > 0, "{path}: nothing compared");
      c
    },
    other => panic!("{path}: not compared: {other:?}\n{src}"),
  }
}

/// Plain JavaScript (SWC `Es` syntax).
fn js(src: &str) -> binder_diff::Compared {
  check_with("case.js", src, es_syntax())
}

/// JavaScript through SWC's Flow parser, as the root parses `.js`.
fn flow(src: &str) -> binder_diff::Compared {
  check_with("case.js", src, swc_syntax("case.js"))
}

fn ts(src: &str) -> binder_diff::Compared {
  check_with("case.ts", src, swc_syntax("case.ts"))
}

fn tsx(src: &str) -> binder_diff::Compared {
  check_with("case.tsx", src, swc_syntax("case.tsx"))
}

#[test]
fn var_hoisting_and_blocks() {
  js(
    r#"
    use(a, b, c, f, g);
    var a = 1;
    { var b = 2; let a = 3; { var c = a + b; } }
    if (x) { function g() { return g; } g(); }
    function f(p) { var q = p; { var r = q; let q2 = r; } return r + q2; }
    let z = 1; { z; let z = 2; z; }
    for (var i = 0; i < 1; i++) { var j = i; }
    use(i, j);
    label: for (;;) { break label; }
    while (a) var w = 1;
    do var dw = 2; while (dw);
  "#,
  );
}

#[test]
fn params_and_function_bodies() {
  js(
    r#"
    function f(a, b = a, { c, d: [e] } = {}, ...rest) { var a; let x = rest; return [a, b, c, e, x]; }
    function g(a = r, ...r) { return a; }
    function h(x) { function x() {} return x; }
    const k = function k(k) { var k; return k; };
    const m = function named() { var named = 1; return named; };
    const arrow = (a, b = a, ...c) => { const a2 = a; return c; };
    const short = (x) => x + y;
    async function af() { await af; }
    function* gen() { yield gen; }
    function args() { return arguments; }
    function self() { return this; }
  "#,
  );
}

#[test]
fn classes() {
  js(
    r#"
    class A extends Base { constructor(a, b = a) { super(); this.a = a; } m(x) { return A + x; }
      static s = A; #p = 1; get g() { return this.#p; } set g(v) {} static { var sv = A; let sl = sv; }
      [key] = value; #pm() { return A; } }
    const B = class C extends C2 { m() { return C; } };
    const D = class extends B { };
    class E { static { const E = 1; } }
    export default class { static { var hoisted = 1; } }
    use(hoisted);
  "#,
  );
}

#[test]
fn decorators() {
  ts(
    r#"
    @dec(A) class A { @dec(x) method(@pd(x) x) {} @prop(A) field = 1; constructor(@cd(a) a) {} }
    const X = @dec(X) class X {};
  "#,
  );
}

#[test]
fn catch_clauses() {
  js(
    r#"
    try { } catch (e) { var e = 1; e; }
    var e2; try { } catch (e2) { var e2 = 1; e2; }
    try { } catch ({ m, n: [o] }) { m; o; var m; }
    try { } catch { var nothing; }
    try { } catch (f) { function f() {} f; }
    function inner() { var v; try {} catch (v) { var v; v; } return v; }
    b(); try { } catch (b) { var b; }
  "#,
  );
}

#[test]
fn switch_cases() {
  js(
    r#"
    switch (s) {
      case a: use(late); let early = 1; break;
      case late: let late = 2; use(early); var sv = 1;
      default: function sf() {} sf(); { let inner = 1; }
    }
    use(sv);
  "#,
  );
}

#[test]
fn loops() {
  js(
    r#"
    for (let i = 0; i < 3; i++) { let i = 1; i; }
    for (const x of x) { x; }
    for (const k in obj) { const k2 = k; }
    for (var v in obj) v;
    for (x2 of y) { }
    for (let [a, b] of pairs) a + b;
    for await (const t of items) t;
  "#,
  );
}

#[test]
fn objects_and_patterns() {
  js(
    r#"
    const o = { a, b: c, [d]: e, m() { return a; }, get g() { return o; }, set s(v) { v; }, ...rest, async *gm() {} };
    ({ a, b: [c2 = d2], ...r2 } = src);
    [x1, , ...x2] = arr;
    const { p, q: { r }, s = p, ...t } = o;
    ({ x: o.y } = z);
  "#,
  );
}

#[test]
fn modules() {
  js(
    r#"
    import def, { a, b as c, "str" as d } from 'm';
    import * as ns from 'n';
    export { a, c as e, def as other };
    export const x = a, y = ns;
    export function f() { return f; }
    export default function g() { return g; }
    export * from 'o';
    export * as ns2 from 'p';
    export { q as r } from 'q';
    use(g, x, unknown);
  "#,
  );
  js(
    r#"
    export default function () { return 1; }
  "#,
  );
  js(
    r#"
    export default class Named { m() { return Named; } }
  "#,
  );
}

#[test]
fn using_declarations() {
  js(
    r#"
    using u = res();
    { await using v = res(); v; }
    for (using w of list) { w; }
    async function f() { await using z = res(); return z; }
  "#,
  );
}

#[test]
fn jsx_names() {
  js(
    r#"
    import Foo from 'foo';
    const div = 1, _x = 2, a = {};
    const el = <Foo.Bar attr={div}><div /><_x /><a.b.c /><custom-el /><this.x /><ns:tag ns:attr="1" />{Foo}<Foo>{el}</Foo></Foo.Bar>;
    const frag = <><Missing /></>;
    function C() { return <this />; }
  "#,
  );
}

#[test]
fn flow_dialect_js() {
  flow(
    r#"
    import * as stylex from '@stylexjs/stylex';
    const styles = stylex.create({ root: { color: 'red' } });
    export function Comp({ a }) { return <div {...stylex.props(styles.root)}>{a}</div>; }
  "#,
  );
}

#[test]
fn typescript_types() {
  ts(
    r#"
    type A = { a: A; b: B };
    const A = 1;
    interface B<T extends A = A> { x: T; y: typeof A; z: B<T>; [key: string]: T; (a: T): T; new (a: T): B<T>; m<U>(u: U, t: T): U; get g(): T; set g(v: T); }
    let v: A = A as A;
    let w = <A>v;
    function f<T>(x: T, ...rest: T[]): x is T { return true; }
    function g(this: Window, a: number): asserts a {}
    type M<T> = { [K in keyof T as `get${K & string}`]: T[K] };
    type C<T> = T extends Array<infer U> ? U : never;
    type Fn = (this: void, a: string, b?: A) => void;
    type Ctor = new (a: A) => B<A>;
    type Tup = [first: A, second?: B<A>, ...rest: string[]];
    let i: import('mod').T<A>;
    let q: typeof import('mod');
    let cst = { a: 1 } as const;
    let sat = { a: 1 } satisfies Record<string, number>;
    let nn = v!;
    let inst = f<A>;
    declare const d: unique symbol;
    declare function over(a: string): void;
    declare function over(a: number): void;
    class K<T> implements B<T>, NS.I { constructor(private p: T, public readonly q = p, r?: T) {} abstract?: T; }
    abstract class Abs { abstract m(): void; }
    let opt = obj?.a!.b;
  "#,
  );
}

#[test]
fn typescript_declarations() {
  ts(
    r#"
    enum E { A, B = A, "C" = B, D = E.A }
    const enum F { X = 1 }
    declare module 'mod' { export const m: number; interface I {} }
    declare global { interface Window { w: number } }
    namespace N { export const n = 1; const m = n; }
    import type { T1 } from 'types';
    import { type T2, V } from 'types';
    export type { T1 };
    export { V, T2 };
    let t: T1 | T2 = V;
  "#,
  );
}

#[test]
fn typescript_module_leaks() {
  // An import leaves SWC's `ident_type` at `Binding`: a later unresolved
  // `export default` name is declared as a top-level type.
  ts(
    r#"
    import x from 'x';
    export default Foo;
  "#,
  );
  ts(
    r#"
    type Foo = number;
    export default Foo;
  "#,
  );
  ts(
    r#"
    interface I {}
    export { I, J };
  "#,
  );
  ts(
    r#"
    import a from 'a';
    export = a;
  "#,
  );
}

#[test]
fn typescript_import_equals_and_namespaces() {
  ts(
    r#"
    use(alias);
    import alias = Outer.Inner;
    import req = require('req');
    namespace Outer { export namespace Inner { export const v = 1; } }
  "#,
  );
}

#[test]
fn typescript_merged_namespaces() {
  // SWC's namespace pass resolves `a` to the other body's export. So does the
  // binder's.
  let c = ts("namespace N { export const a = 1; }\nnamespace N { export const b = a; }");
  assert!(c.namespace_lookup);
  // A single namespace body needs no namespace pass.
  let c = ts("namespace N { export const a = 1; const b = a; }");
  assert!(!c.namespace_lookup);
}

#[test]
fn auto_accessors() {
  ts("class A { accessor acc = A; static accessor #p = 1; }");
}

#[test]
fn tsx_components() {
  tsx(
    r#"
    import * as React from 'react';
    type Props = { label: string };
    export function Button<T,>({ label }: Props): React.ReactElement { const [s, setS] = React.useState<T | null>(null); return <button onClick={() => setS(null)}>{label}{s as any}</button>; }
    const Generic = <T,>(p: T) => p;
  "#,
  );
}

#[test]
fn mapped_type_keys_bind_in_enclosing_scope() {
  ts(
    r#"
    function f<T>(x: { [K in keyof T]: K }, y: K) { let z: { [K in keyof T]: T[K] }; return x; }
    const o = { a: f<{ [P in 'a']: P }>(null!, null!) };
  "#,
  );
}

#[test]
fn comparison_detects_a_wrong_binder() {
  let src = "type T = number; let x: T = 1; function f<U>(u: U): U { return u; }";
  let opts = Options {
    binder_typescript: Some(false),
    ..Options::default()
  };
  match compare("case.ts", src, swc_syntax("case.ts"), opts) {
    Outcome::Compared(c) => assert!(!c.mismatches.is_empty(), "no mismatch reported"),
    other => panic!("not compared: {other:?}"),
  }
}

#[test]
fn roles_are_covered() {
  let c = js("import a from 'a'; function f(b) { return a + b + g; }");
  // empty, unresolved, top level, other scope
  assert!(
    c.roles[1] > 0 && c.roles[2] > 0 && c.roles[3] > 0,
    "{:?}",
    c.roles
  );
}

#[test]
fn typescript_hoisting_quirks() {
  // Type aliases hoist out of nested blocks; interfaces, enums and classes
  // in nested blocks bind when reached.
  ts(
    r#"
    let a: Inner = 1;
    { type Inner = number; interface Local {} let l: Local; enum BE { X } class BC {} let c: BC = new BC(); BE.X; }
    function f() { { type Deep = string; } let d: Deep; }
    let u: U;
    type C<U> = U extends infer U ? U : never;
    declare let dv: number;
    declare function df(): void;
    declare class DC { m(): DC; }
    let definite!: number;
    function opt(a?: number, b: typeof a = 1) {}
    export default interface DI { x: DI }
  "#,
  );
  ts(
    r#"
    import x from 'x';
    import y = Q;
    export as namespace Lib;
  "#,
  );
  ts(
    r#"
    import y = Q;
    export as namespace Lib;
  "#,
  );
  ts(
    r#"
    export import A = B.C;
    declare module Foo { export const v: number; }
    let k: keyof typeof k2;
    const k2 = { a: 1 };
    type Abs = abstract new () => object;
    enum Str { ["a"] = 1, b = a }
    class G<T> { static s: number; m<U extends T>(u: U): T { return null!; } p: this; }
  "#,
  );
}

#[test]
fn signatures_with_scopes() {
  ts(
    r#"
    interface I { get g(): { [K in 'a']: K }; set s(v: number); m(this: I, [a, b]: [number, number], ...r: number[]): typeof a; [computed]: number; readonly [k: number]: string }
    type L = { (x: number): typeof x; new <T>(t: T): T; method?(): void };
    const computed = 'c';
  "#,
  );
}

#[test]
fn labels_and_meta() {
  js(
    r#"
    a: { const a = 1; break a; }
    outer: for (const x of xs) { inner: for (;;) { continue outer; } }
    function F() { return new.target ?? import.meta; }
  "#,
  );
}

/// Cases where `oxc_semantic`'s symbols do not give SWC's bindings, even
/// before scope identity: why the binder replays SWC's rules.
#[test]
fn oxc_semantic_differs_from_swc() {
  let opts = Options {
    semantic_baseline: true,
    ..Options::default()
  };
  let cases = [
    ("case.ts", "enum E { A, B = A } use(A);"),
    ("case.ts", "use(alias); import alias = N.x;"),
    (
      "case.ts",
      "import x from 'x'; export default Foo; let f: Foo;",
    ),
    (
      "case.js",
      "switch (s) { case 1: use(y); break; case 2: let y = 1; }",
    ),
    ("case.ts", "type C<U> = U extends infer U ? U : never;"),
  ];
  for (path, src) in cases {
    let syntax = if path.ends_with(".ts") {
      swc_syntax(path)
    } else {
      es_syntax()
    };
    match compare(path, src, syntax, opts) {
      Outcome::Compared(c) => {
        assert!(c.mismatches.is_empty(), "{src}: {:?}", c.mismatches);
        assert!(
          c.semantic_mismatches.unwrap() > 0,
          "{src}: oxc_semantic agrees"
        );
      },
      other => panic!("{src}: {other:?}"),
    }
  }
}

#[test]
fn plain_contexts_need_no_swc_marks() {
  use oxc_ast_visit::Visit;
  use stylex_frontend_oxc::bind::{Bindings, Ctxt};
  let source = "const a = 1; function f(b) { return a + b + c; }";
  let alloc = oxc_allocator::Allocator::default();
  let ret = oxc_parser::Parser::new(&alloc, source, oxc_span::SourceType::mjs()).parse();
  let bindings = Bindings::new(&ret.program, false);
  struct Refs<'b>(&'b Bindings, Vec<(String, Ctxt)>);
  impl<'a> Visit<'a> for Refs<'_> {
    fn visit_identifier_reference(&mut self, it: &oxc_ast::ast::IdentifierReference<'a>) {
      self.1.push((it.name.to_string(), self.0.reference(it)));
    }
    fn visit_binding_identifier(&mut self, it: &oxc_ast::ast::BindingIdentifier<'a>) {
      self.1.push((it.name.to_string(), self.0.binding(it)));
    }
  }
  let mut refs = Refs(&bindings, Vec::new());
  refs.visit_program(&ret.program);
  let get = |name: &str, nth: usize| refs.1.iter().filter(|(n, _)| n == name).nth(nth).unwrap().1;
  assert_eq!(get("a", 0), Ctxt::TOP_LEVEL);
  assert_eq!(get("a", 1), Ctxt::TOP_LEVEL);
  assert_eq!(get("f", 0), Ctxt::TOP_LEVEL);
  assert_eq!(get("c", 0), Ctxt::UNRESOLVED);
  let b = get("b", 0);
  assert_eq!(get("b", 1), b);
  assert!(b.as_u32() >= Ctxt::FIRST_FRESH);
  assert!(bindings.fresh_counter().fresh().as_u32() > b.as_u32());
  assert!(!bindings.namespace_pass());
}
