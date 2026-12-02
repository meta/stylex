//! Flow through the oxc front end (docs/oxc-front-end.md, Flow): Flow's
//! parser reads the file, its Flow-only syntax is blanked, and oxc parses
//! the rest. The output must keep the types and equal what the SWC front end
//! gave (support/flow_swc_goldens.json, recorded before SWC was removed).

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

fn options() -> StyleXTransformOptions {
    serde_json::from_value(serde_json::json!({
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
        // A statement that could continue before a blanked one.
        "const s = stylex.create({root: {color: 'red'}})\ntype T = number\n;[s].forEach(x => x);\nexport const v = stylex.props(s.root);",
    ];
    body.iter().map(|b| format!("{STYLES}{b}\n")).collect()
}

#[test]
fn flow_compiles_like_swc() {
    let goldens: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("support/flow_swc_goldens.json")).unwrap();
    let cases = cases();
    assert_eq!(goldens.len(), cases.len());
    for (source, golden) in cases.iter().zip(&goldens) {
        assert_eq!(golden["source"].as_str(), Some(source.as_str()));
        let output = transform_source(source, "/app/a.js", &options())
            .unwrap_or_else(|error| panic!("{source}\n{error:#}"));
        assert_eq!(output.code, golden["code"].as_str().unwrap(), "{source}");
        assert_eq!(
            serde_json::to_value(&output.metadata_stylex).unwrap(),
            golden["metadata"],
            "{source}"
        );
        assert_eq!(
            output
                .source_map
                .as_ref()
                .map(|map| serde_json::to_value(map).unwrap()),
            Some(golden["map"].clone()),
            "{source}"
        );
    }
    let message = format!(
        "{:#}",
        transform_source("for (const x: T of y) {}", "/app/a.js", &options()).unwrap_err()
    );
    assert!(
        message
            .contains("The left-hand side of a 'for...of' statement cannot use a type annotation"),
        "{message}"
    );
}

/// Flow `match`, which neither the SWC Flow parser nor Babel's flow plugin
/// reads, compiles: the StyleX calls in its cases are found and the `match`
/// stays in the output.
#[test]
fn flow_match_compiles() {
    let source = format!(
        "{STYLES}const s = stylex.create({{a: {{color: 'red'}}, b: {{color: 'blue'}}}});\nexport const v = (k: string) => match (k) {{\n  'a' => stylex.props(s.a),\n  const other if (other.length > 1) => stylex.props(s.b),\n  _ => null,\n}};\n"
    );
    let output = transform_source(&source, "/app/a.js", &options()).unwrap();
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
