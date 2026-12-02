//! The oxc front end's IR for Flow input against the SWC Flow parser's, with
//! the type syntax SWC keeps stripped on both sides (`debug_parse_flow`):
//! spans, raw text and structure must be identical, and the comments the
//! emitter reads (their ranges) the same. Binding is compared over the nodes
//! both IRs have.

#![cfg(all(feature = "frontend-swc", feature = "frontend-oxc"))]

use std::collections::{BTreeMap, HashSet};

const CASES: &[&str] = &[
    // Annotations on bindings, parameters, returns.
    "const x: number = 1;\nlet y: ?string;\nfunction f(a: A, b?: B, {c}: C, [d]: D, ...e: E): F { return a; }",
    "const g = (a: A, b?: B, c: C = 1, {d}: D, [e]: E, ...f: F): G => a;",
    "const h = async <T>(x: T): Promise<T> => x;\nconst i = <T,\n>(x: T): {\n  a: T,\n} => ({a: x});",
    "function j(this: T, x: mixed): boolean %checks { return !!x; }\nfunction k(x: mixed): x is string { return true; }",
    // Casts, with and without parentheses around the operand.
    "const a = (x: any);\nconst b = ((x): any);\nconst c = x as T;\nconst d = (x) as T;\nconst e = x as const;\nconst f = {a: 1} as const satisfies T;\ng(x as T, (y: U));",
    // Type arguments.
    "f<T>(x);\nnew C<T>();\nnew D<T>;\na?.<T>(b);\ntag<T>`x`;\nconst j = <C<T> a={1} />;",
    // Classes.
    "class A<+T, -U> extends B<T> implements I, J<T> {\n  +p: T;\n  -q: U = 1;\n  static +r: number;\n  #s: string = '';\n  declare t: T;\n  m<V>(v: V): V { return v; }\n}",
    // Type-only imports and exports, declarations.
    "import type A from 'a';\nimport typeof B from 'b';\nimport {type C, typeof D, E} from 'c';\nimport type {F} from 'f';\nexport type {A};\nexport type H = number;\nexport interface I {}\nexport opaque type J = string;\ntype K<T> = Array<T>;\ninterface L { m(): void }\nopaque type M: string = string;\ndeclare var n: number;\ndeclare function o(): void;\ndeclare class P {}\ndeclare module 'q' { declare module.exports: {}; }\ndeclare export function r(): void;\nconst s = 1;",
    // A statement that could continue before a blanked one, and one that
    // could not.
    "a\ntype T = number\n(b)\nfunction c() {}\ntype U = number\n(d)",
    // Enums.
    "enum E {A, B}\nenum F of string {A = 'a', B = 'b'}\nenum G of number {A = 1, B = 2,}\nenum H of boolean {A = true, B = false}\nenum I {A, B, ...}\nexport enum J {}\nconst k = E.A;",
    // Components and hooks.
    "component Foo(a: string, b?: number = 2, 'data-c' as c = 1, d as {e}, ...rest: R) renders Bar { return a; }\nexport default component Baz() { return null; }\nhook useX(a: number): number { return a; }\nexport hook useY<T>(a: T) { return a; }",
    // Unicode whitespace before a statement that could continue the one
    // before a blanked statement.
    "a\ntype T = number\n\u{a0}(b);\nc\ntype U = number\u{2028}(d);",
    // A cast ends its statement before `(` or a template on the next line.
    "const x = foo as {a:\n number}\n(bar);\nconst y = foo as T\n`t`;",
    // A blanked class member after a field with an initializer.
    "class C { x=foo\ndeclare y:T;\n[z]=1; }",
    // A non-ASCII name before a blanked statement and `(`.
    "const \u{e9}=1;\nconst x=\u{e9}\ntype T=number\n(0);",
    // `declare` and a line break before the declaration.
    "declare\nclass C{}\nconst d = 1;",
    // `component` and a line break before its name.
    "component\nC()\n{}",
    // Comments with line breaks in an arrow's return type.
    "const f = (x: T): /* a\n */ {a: T} => x;\nconst g = (x): {\n  // b\n  a: T,\n} => x;",
    // Comments inside blanked syntax and multibyte text.
    "const x: /* c */ {\n  // d\n  a: 'é',\n} = {a: 'é'};\nfunction f(a /* e */: T /* f */) {}",
];

type Items = Vec<(String, &'static str, usize)>;

/// The binding partitions over the nodes both sides have.
fn partitions(a: &Items, b: &Items) -> (Items, Items) {
    let keys_a: HashSet<&String> = a.iter().map(|(k, _, _)| k).collect();
    let keys_b: HashSet<&String> = b.iter().map(|(k, _, _)| k).collect();
    let shared = |items: &Items, other: &HashSet<&String>| {
        let mut renumber: BTreeMap<usize, usize> = BTreeMap::new();
        items
            .iter()
            .filter(|(key, _, _)| other.contains(key))
            .map(|(key, role, class)| {
                let next = renumber.len();
                let class = *renumber.entry(*class).or_insert(next);
                (key.clone(), *role, class)
            })
            .collect::<Items>()
    };
    (shared(a, &keys_b), shared(b, &keys_a))
}

fn comment_ranges(dump: &str) -> Vec<&str> {
    let mut ranges: Vec<&str> = dump
        .lines()
        .filter_map(|line| {
            line.split_once(' ')
                .and_then(|(_, rest)| rest.split_once(' '))
        })
        .map(|(_, rest)| rest)
        .collect();
    ranges.sort_unstable();
    ranges
}

#[test]
fn flow_ir_matches_the_swc_flow_parser() {
    for source in CASES {
        let (swc_ir, swc_comments) =
            stylex_swc_plugin::debug_parse_flow(source, "/app/a.js", "swc").unwrap();
        let (oxc_ir, oxc_comments) =
            stylex_swc_plugin::debug_parse_flow(source, "/app/a.js", "oxc")
                .unwrap_or_else(|error| panic!("{source}\n{error:#}"));
        pretty_assertions::assert_eq!(oxc_ir, swc_ir, "{source}");
        assert_eq!(
            comment_ranges(&oxc_comments),
            comment_ranges(&swc_comments),
            "{source}"
        );
        let (swc_bind, _) = stylex_swc_plugin::debug_bind(source, "/app/a.js", "swc").unwrap();
        let (oxc_bind, how) = stylex_swc_plugin::debug_bind(source, "/app/a.js", "oxc").unwrap();
        assert_eq!(how, "oxc", "{source}");
        let (swc_bind, oxc_bind) = partitions(&swc_bind, &oxc_bind);
        assert_eq!(oxc_bind, swc_bind, "{source}");
    }
}
