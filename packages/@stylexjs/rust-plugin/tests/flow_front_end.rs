//! Flow through the oxc front end (docs/oxc-front-end.md, Flow): Flow's
//! parser reads the file, its Flow-only syntax is blanked, and oxc parses
//! the rest. The output must equal the SWC front end's, keep the types, and
//! need no SWC Flow fallback.
//!
//! One test function per build checks the fallback count, which is
//! process-wide, so nothing else in this binary may parse Flow at the same
//! time.

#![cfg(feature = "frontend-oxc")]

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

fn options(parser: &str) -> StyleXTransformOptions {
    serde_json::from_value(serde_json::json!({
        "parser": parser,
        "sourceMaps": true,
        "runtimeInjection": true,
        "__verifyOutput": true,
    }))
    .unwrap()
}

const STYLES: &str = "import * as stylex from '@stylexjs/stylex';\n";

/// Flow sources, each with StyleX code next to a Flow construct.
fn cases() -> Vec<String> {
    let body = [
        // Annotations, optional parameters, returns, `this`, `%checks`.
        "const s: Styles = stylex.create({root: {color: 'red'}});\nexport function f(this: T, x?: number, ...r: Array<R>): string %checks { return stylex.props(s.root).className ?? ''; }",
        // Dynamic styles: the emitter reprints the arrow with its annotations.
        "export const s = stylex.create({root: (color: string, size?: number): StyleObj => ({color, width: size})});",
        // Type-only imports next to the StyleX import, type declarations, exports.
        "import type {StyleXStyles} from '@stylexjs/stylex';\nimport typeof React from 'react';\nimport {type A, typeof B} from './x';\ntype P = {+style?: StyleXStyles};\nopaque type O = string;\nexport type {P};\ninterface I { m(): void }\ndeclare var d: number;\nexport const s = stylex.create({root: {color: 'red'}});",
        // Casts.
        "const s = stylex.create({root: {color: 'red'}});\nexport const a = (stylex.props(s.root): any);\nexport const b = stylex.props(s.root) as {...};\nexport const c = (stylex.props((s.root: any)));",
        // Generics: call type arguments, generic arrows, classes.
        "export const s = stylex.create<{...}>({root: {color: 'red'}});\nexport const g = <T>(x: T): T => x;\nexport class C<+T> extends B<T> implements I { +p: T; declare r: string; m<U>(u: U): U { return u; } }\nexport const n = new C<string>();",
        // Enums, components and hooks with StyleX inside.
        "enum E {A, B}\nenum F of string {X = 'x'}\nconst s = stylex.create({root: {color: 'red'}});\nexport component Box(label: string, 'data-x' as x?: string = 'y', ...rest: Props) renders Node { return <div {...stylex.props(s.root)} data-x={x}>{label}</div>; }\nexport hook useBox(x: number): string { return stylex.props(s.root).className ?? ''; }",
        // JSX type arguments and line breaks in arrow signatures.
        "const s = stylex.create({root: {color: 'red'}});\nexport const j = <List<Item> {...stylex.props(s.root)} />;\nexport const h = (x): {\n  a: string,\n} => ({a: stylex.props(s.root).className ?? ''});",
        // Non-ASCII names with annotations and casts in a dynamic style, and
        // call type arguments after a comment.
        "export const s = stylex.create({root: (\u{e9}: string) => ({color: \u{e9} as string}), a: (x: T) => ({width: f /*c*/ <T>(x)})});",
        // A dynamic style whose return type has a comment with a line break.
        "export const s = stylex.create({root: (color: string): /*hi\n*/ {color: string} => ({color})});",
        // A statement that could continue before a blanked one.
        "const s = stylex.create({root: {color: 'red'}})\ntype T = number\n;[s].forEach(x => x);\nexport const v = stylex.props(s.root);",
    ];
    body.iter().map(|b| format!("{STYLES}{b}\n")).collect()
}

/// Flow sources without StyleX whose reading depends on what the blanking
/// leaves: (source, `__sourceType`).
const READINGS: &[(&str, &str)] = &[
    // A string statement after a blanked one is not a directive.
    ("type T = number;\n\"use strict\";\nwith (a) {}", "script"),
    (
        "function f() { type T = number; \"use strict\"; with (a) {} }",
        "script",
    ),
    // `export type` makes the file a module, so `with` is an error.
    ("export type T = number;\nwith (a) {}", "unambiguous"),
];

fn reading_options(parser: &str, source_type: &str) -> StyleXTransformOptions {
    serde_json::from_value(serde_json::json!({
        "parser": parser,
        "__sourceType": source_type,
        "__verifyOutput": true,
    }))
    .unwrap()
}

#[cfg(feature = "frontend-swc")]
#[test]
fn flow_compiles_like_swc_without_falling_back() {
    let before = stylex_swc_plugin::flow_fallbacks();
    for source in cases() {
        let swc = transform_source(&source, "/app/a.js", &options("swc")).unwrap();
        let oxc = transform_source(&source, "/app/a.js", &options("oxc"))
            .unwrap_or_else(|error| panic!("{source}\n{error:#}"));
        assert_eq!(oxc.code, swc.code, "{source}");
        assert_eq!(oxc.source_map, swc.source_map, "{source}");
        assert_eq!(oxc.metadata_stylex, swc.metadata_stylex, "{source}");
        assert!(!oxc.metadata_stylex.is_empty(), "{source}");
    }
    for (source, source_type) in READINGS {
        let swc = transform_source(source, "/app/a.js", &reading_options("swc", source_type))
            .map(|output| output.code)
            .map_err(|error| format!("{error:#}"));
        let oxc = transform_source(source, "/app/a.js", &reading_options("oxc", source_type))
            .map(|output| output.code)
            .map_err(|error| format!("{error:#}"));
        assert_eq!(oxc, swc, "{source}");
    }
    assert_eq!(
        stylex_swc_plugin::flow_fallbacks(),
        before,
        "the oxc front end fell back to SWC"
    );

    // An annotated loop head: SWC's error, through SWC.
    let source = "for (const x: T of y) {}";
    let swc = transform_source(source, "/app/a.js", &options("swc")).unwrap_err();
    let oxc = transform_source(source, "/app/a.js", &options("oxc")).unwrap_err();
    assert_eq!(format!("{oxc:#}"), format!("{swc:#}"));
}

#[cfg(not(feature = "frontend-swc"))]
#[test]
fn flow_compiles_without_the_swc_flow_parser() {
    for source in cases() {
        let output = transform_source(&source, "/app/a.js", &options("oxc"))
            .unwrap_or_else(|error| panic!("{source}\n{error:#}"));
        assert!(!output.metadata_stylex.is_empty(), "{source}");
    }
    for (source, source_type) in READINGS {
        let result = transform_source(source, "/app/a.js", &reading_options("oxc", source_type));
        // SWC compiles the first two and rejects the third.
        assert_eq!(result.is_ok(), *source_type != "unambiguous", "{source}");
    }
    // Types survive, also in a dynamic style's reprinted arrow.
    let source = &cases()[1];
    let output = transform_source(source, "/app/a.js", &options("oxc")).unwrap();
    assert!(
        output
            .code
            .contains("(color: string, size?: number): StyleObj =>"),
        "{}",
        output.code
    );

    let message = format!(
        "{:#}",
        transform_source("for (const x: T of y) {}", "/app/a.js", &options("oxc")).unwrap_err()
    );
    assert!(
        message
            .contains("The left-hand side of a 'for...of' statement cannot use a type annotation"),
        "{message}"
    );

    // A guard's refusal stands when Flow's parser rejects the file (here
    // for `using`): `f<T>(x)` must not be read as comparisons.
    let guarded = "using r = get();\nexport const v = f<T>(x);\n";
    assert!(transform_source(guarded, "/app/a.js", &options("oxc")).is_err());
}

/// Flow `match`, which neither the SWC Flow parser nor Babel's flow plugin
/// reads, compiles: the StyleX calls in its cases are found and the `match`
/// stays in the output.
#[test]
fn flow_match_compiles() {
    let source = format!(
        "{STYLES}const s = stylex.create({{a: {{color: 'red'}}, b: {{color: 'blue'}}}});\nexport const v = (k: string) => match (k) {{\n  'a' => stylex.props(s.a),\n  const other if (other.length > 1) => stylex.props(s.b),\n  _ => null,\n}};\n"
    );
    let output = transform_source(&source, "/app/a.js", &options("oxc")).unwrap();
    assert!(output.code.contains("match (k) {"), "{}", output.code);
    assert!(
        output.code.contains("const other if (other.length > 1) =>"),
        "{}",
        output.code
    );
    assert!(
        !output.code.contains("stylex.props(s.a)"),
        "{}",
        output.code
    );
    assert_eq!(output.metadata_stylex.len(), 2);
}

/// `match` keeps its meaning for the core: an expression is not evaluated as
/// the array it is rewritten to, and a `var` in a statement case belongs to
/// the enclosing function (here it shadows the StyleX import).
#[test]
fn flow_match_keeps_its_meaning() {
    let folded = format!(
        "{STYLES}export const s = stylex.create({{root: {{opacity: (match (0) {{ _ => false }}) ? 1 : 0}}}});\n"
    );
    assert!(transform_source(&folded, "/app/a.js", &options("oxc")).is_err());
    let shadowed = format!(
        "{STYLES}const s = stylex.create({{root: {{color: 'red'}}}});\nexport function f(x) {{ match (x) {{ _ => {{ var stylex; }} }} return stylex.props(s.root); }}\n"
    );
    let output = transform_source(&shadowed, "/app/a.js", &options("oxc")).unwrap();
    assert!(
        output.code.contains("return stylex.props(s.root);"),
        "{}",
        output.code
    );
}

/// A copied `match` statement is refused rather than printed as its
/// rewrite; a case's pattern may end a line before `=>`; and a string after
/// a blanked statement stays a statement in a copied function.
#[test]
fn flow_rewrites_survive_copies() {
    let copied_match = format!(
        "{STYLES}export const s = stylex.create({{root: (x) => ({{color: (() => {{ match (x) {{ _ => {{}} }} return x; }})()}})}});\n"
    );
    assert!(transform_source(&copied_match, "/app/a.js", &options("oxc")).is_err());
    let line_break = "const v = match (x) { const y\n=> y };\n";
    transform_source(line_break, "/app/a.js", &options("oxc")).unwrap();
    let copied_prologue = "const stylex = require('@stylexjs/stylex');\nconst s = stylex.create({root: (x) => ({color: (function () { type T = number; 'use strict'; with ({}) {} return x; })()})});\nglobalThis.s = s;\n";
    let options: StyleXTransformOptions = serde_json::from_value(serde_json::json!({
        "parser": "oxc",
        "__sourceType": "script",
        "__verifyOutput": true,
    }))
    .unwrap();
    transform_source(copied_prologue, "/app/a.js", &options).unwrap();

    // Without the output check too.
    let unchecked: StyleXTransformOptions = serde_json::from_value(serde_json::json!({
        "parser": "oxc",
        "__verifyOutput": false,
    }))
    .unwrap();
    assert!(transform_source(&copied_match, "/app/a.js", &unchecked).is_err());
    let copied_expression = format!(
        "{STYLES}export const s = stylex.create({{a: (x: T) => ({{width: match (x) {{ _ => 1 }}}})}});\n"
    );
    assert!(transform_source(&copied_expression, "/app/a.js", &unchecked).is_err());

    // Copies are refused even when the transform also removes other matches.
    let copied_and_removed = format!(
        "{STYLES}const dead = stylex.create({{a0: (x) => ({{width: match (x) {{ _ => 1 }}}}), a1: (x) => ({{width: match (x) {{ _ => 1 }}}})}});\nexport const s = stylex.create({{a: (x: T) => ({{width: (() => {{ match (x) {{ _ => {{}} }} return x; }})()}})}});\n"
    );
    assert!(transform_source(&copied_and_removed, "/app/a.js", &unchecked).is_err());

    // `declare` as a property name is not a Flow keyword, even when Flow's
    // parser rejects the file (`using`).
    let property = "using r = get();\nobj.declare\nclass C {}\n";
    transform_source(property, "/app/a.js", &unchecked).unwrap();
}
