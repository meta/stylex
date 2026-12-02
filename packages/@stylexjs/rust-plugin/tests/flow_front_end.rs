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
        // Parse every file: these test the front end.
        "__preParseGate": false,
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

fn verified(source: &str, filename: &str) -> String {
    let options: StyleXTransformOptions = serde_json::from_value(serde_json::json!({
        "__verifyOutput": true,
        "__preParseGate": false,
    }))
    .unwrap();
    transform_source(source, filename, &options)
        .unwrap_or_else(|error| panic!("{source}\n{error:#}"))
        .code
}

/// The core drops empty statements in function bodies; the emitter removes
/// them from the authored text and leaves the rest of the function, Flow
/// syntax included, as written.
#[test]
fn removing_a_nested_empty_statement_keeps_flow_syntax() {
    for (body, kept) in [
        (
            "export function f() {\n  type T = number;\n  const x: T = 1;\n  ;\n  return x;\n}\n",
            &["type T = number;", "const x: T = 1;"][..],
        ),
        (
            "export function f() {\n  enum E of symbol { A, B }\n  ;\n  return E.A;\n}\n",
            &["enum E of symbol { A, B }"][..],
        ),
        (
            "export component C(a: number) { ; return a; }\nexport const end = 1;\n",
            &["export component C(a: number) {", "return a; }"][..],
        ),
        (
            "export function g(this: Window, x: number) { ; return x; }\n",
            &["export function g(this: Window, x: number) {"][..],
        ),
        (
            "export class K<T> extends B<T> implements I { m() { ; return 1; } }\n",
            &["export class K<T> extends B<T> implements I { m() {"][..],
        ),
    ] {
        let source =
            format!("{STYLES}export const s = stylex.create({{a: {{color: 'red'}}}});\n{body}");
        let code = verified(&source, "/app/a.js");
        let tail = &code[code.find("});").unwrap()..];
        assert!(
            !tail.contains(" ;") && !tail.contains("{;"),
            "{source}\n---\n{code}"
        );
        for fragment in kept {
            assert!(code.contains(fragment), "{fragment}\n{source}\n---\n{code}");
        }
    }
}

/// Flow constructor type arguments without parentheses are read by Flow's
/// parser: the type name is not a value reference.
#[test]
fn constructor_type_arguments_are_types() {
    let source = format!(
        "{STYLES}const number = stylex.create({{a: {{color: 'red'}}}});\nexport function f(C, x) {{ return new C<number> + x; }}\n"
    );
    let code = verified(&source, "/app/a.js");
    assert!(!code.contains("const number"), "{code}");
}

/// A hook declaration (rewritten with a different length) last in the file:
/// statements inserted or reprinted at the end land at the original end.
#[test]
fn a_hook_last_in_the_file_emits() {
    let source = format!(
        "{STYLES}export const s = stylex.create({{a: {{color: 'red'}}}});\nexport hook useV() {{ ; return 1; }}\n"
    );
    let code = verified(&source, "/app/a.js");
    assert!(code.contains("hook useV()"), "{code}");
}

/// A `/*#__PURE__*/` annotation next to Flow syntax, and next to tolerated
/// TypeScript diagnostics.
#[test]
fn optimizer_annotations_next_to_flow_and_tolerated_typescript() {
    let source = format!(
        "{STYLES}export const s: T =\n  /*#__PURE__*/stylex.create({{a: {{color: 'red'}}}});\n"
    );
    let code = verified(&source, "/app/a.js");
    assert!(code.contains("export const s: T ="), "{code}");
    let source = format!(
        "declare const x: number = 1;\n{STYLES}export const s = /*#__PURE__*/stylex.create({{a: {{color: 'red'}}}});\n"
    );
    let code = verified(&source, "/app/a.ts");
    assert!(code.contains("declare const x: number = 1;"), "{code}");
}

/// An empty statement removed from a TypeScript module block is emitted.
#[test]
fn removing_an_empty_statement_in_a_namespace_emits() {
    let source = format!(
        "{STYLES}export const s = stylex.create({{a: {{color: 'red'}}}});\nnamespace N {{ ; export const x = 1; }}\n"
    );
    let code = verified(&source, "/app/a.ts");
    assert!(
        code.contains("namespace N {  export const x = 1; }")
            || code.contains("namespace N { export const x = 1; }"),
        "{code}"
    );
}

fn options_with(extra: serde_json::Value) -> StyleXTransformOptions {
    let mut value = serde_json::json!({"__verifyOutput": true, "__preParseGate": false});
    for (key, item) in extra.as_object().unwrap() {
        value[key] = item.clone();
    }
    serde_json::from_value(value).unwrap()
}

/// Flow sources without StyleX whose reading depends on what the blanking
/// leaves (as SWC read them): a string after a blanked statement is not a
/// directive, and `export type` makes the file a module.
#[test]
fn blanked_statements_keep_the_reading() {
    for (source, source_type, ok) in [
        (
            "type T = number;\n\"use strict\";\nwith (a) {}",
            "script",
            true,
        ),
        (
            "function f() { type T = number; \"use strict\"; with (a) {} }",
            "script",
            true,
        ),
        ("export type T = number;\nwith (a) {}", "unambiguous", false),
    ] {
        let result = transform_source(
            source,
            "/app/a.js",
            &options_with(serde_json::json!({"__sourceType": source_type})),
        );
        assert_eq!(result.is_ok(), ok, "{source}: {:?}", result.map(|o| o.code));
    }
}

/// A guard's refusal stands when Flow's parser rejects the file (here for
/// `using`): `f<T>(x)` is not read as comparisons. `declare` as a property
/// name is not a Flow keyword.
#[test]
fn guard_refusals_stand() {
    let guarded = "using r = get();\nexport const v = f<T>(x);\n";
    assert!(transform_source(guarded, "/app/a.js", &options()).is_err());
    let property = "using r = get();\nobj.declare\nclass C {}\n";
    transform_source(
        property,
        "/app/a.js",
        &options_with(serde_json::json!({"__verifyOutput": false})),
    )
    .unwrap();
}

/// `match` keeps its meaning for the core: an expression is not evaluated as
/// the array it is rewritten to, and a `var` in a statement case belongs to
/// the enclosing function (here it shadows the StyleX import).
#[test]
fn flow_match_keeps_its_meaning() {
    let folded = format!(
        "{STYLES}export const s = stylex.create({{root: {{opacity: (match (0) {{ _ => false }}) ? 1 : 0}}}});\n"
    );
    assert!(transform_source(&folded, "/app/a.js", &options()).is_err());
    let shadowed = format!(
        "{STYLES}const s = stylex.create({{root: {{color: 'red'}}}});\nexport function f(x) {{ match (x) {{ _ => {{ var stylex; }} }} return stylex.props(s.root); }}\n"
    );
    let output = transform_source(&shadowed, "/app/a.js", &options()).unwrap();
    assert!(
        output.code.contains("return stylex.props(s.root);"),
        "{}",
        output.code
    );
}

/// A copied `match` is refused rather than printed as its rewrite, with or
/// without the output check; a case's pattern may end a line before `=>`;
/// a string after a blanked statement stays a statement in a copied function.
#[test]
fn flow_rewrites_survive_copies() {
    let unchecked = options_with(serde_json::json!({"__verifyOutput": false}));
    let copied_match = format!(
        "{STYLES}export const s = stylex.create({{root: (x) => ({{color: (() => {{ match (x) {{ _ => {{}} }} return x; }})()}})}});\n"
    );
    assert!(transform_source(&copied_match, "/app/a.js", &options()).is_err());
    assert!(transform_source(&copied_match, "/app/a.js", &unchecked).is_err());
    let line_break = "const v = match (x) { const y\n=> y };\n";
    transform_source(line_break, "/app/a.js", &options()).unwrap();
    let copied_prologue = "const stylex = require('@stylexjs/stylex');\nconst s = stylex.create({root: (x) => ({color: (function () { type T = number; 'use strict'; with ({}) {} return x; })()})});\nglobalThis.s = s;\n";
    let result = transform_source(
        copied_prologue,
        "/app/a.js",
        &options_with(serde_json::json!({"__sourceType": "script"})),
    );
    if let Ok(output) = result {
        assert!(output.code.contains("type T = number;"), "{}", output.code);
    }
    let copied_expression = format!(
        "{STYLES}export const s = stylex.create({{a: (x: T) => ({{width: match (x) {{ _ => 1 }}}})}});\n"
    );
    assert!(transform_source(&copied_expression, "/app/a.js", &unchecked).is_err());
    let copied_and_removed = format!(
        "{STYLES}const dead = stylex.create({{a0: (x) => ({{width: match (x) {{ _ => 1 }}}}), a1: (x) => ({{width: match (x) {{ _ => 1 }}}})}});\nexport const s = stylex.create({{a: (x: T) => ({{width: (() => {{ match (x) {{ _ => {{}} }} return x; }})()}})}});\n"
    );
    assert!(transform_source(&copied_and_removed, "/app/a.js", &unchecked).is_err());
}

/// No compile silently drops Flow syntax the AST does not carry: either the
/// output keeps it or the transform fails.
#[test]
fn flow_syntax_is_never_dropped_silently() {
    let atoms = "import css from '@stylexjs/atoms';\n";
    for (source, kept) in [
        (
            format!("{atoms}export const f = () => {{\n  type T = number;\n  const x: T = 1;\n  return [x, css.color('red')];\n}};\n"),
            "type T = number;",
        ),
        (
            format!("{atoms}export class C extends B<number> {{\n  m() {{ return css.color('red'); }}\n}}\n"),
            "extends B<number>",
        ),
        (
            format!("{atoms}if (cond) {{\n  const f = (function () {{\n    type T = number;\n    const x: T = 1;\n    return [x, css.color('red')];\n  }}) as any;\n  use(f);\n}}\n"),
            "type T = number;",
        ),
    ] {
        if let Ok(output) = transform_source(&source, "/app/a.js", &options()) {
            assert!(output.code.contains(kept), "{source}\n---\n{}", output.code);
        }
    }
}

/// Constructor type arguments after a parenthesized or computed callee are
/// types too.
#[test]
fn constructor_type_arguments_after_any_callee_are_types() {
    for call in ["new (C)<number> + x", "new C[key]<number> + x"] {
        let source = format!(
            "{STYLES}const number = stylex.create({{a: {{color: 'red'}}}});\nexport function f(C, x, key) {{ return {call}; }}\n"
        );
        let code = verified(&source, "/app/a.js");
        assert!(!code.contains("const number"), "{code}");
    }
}

/// A hook (a length-changing rewrite) before a removed final declaration:
/// statements inserted at the end land at the original end.
#[test]
fn insertions_at_the_end_after_a_hook() {
    let source = format!(
        "{STYLES}export hook useV() {{ return 1; }}\nconst unused = stylex.create({{\n  a: (color) => ({{color, backgroundColor: 'red'}})\n}});\n"
    );
    for runtime in [false, true] {
        let output = transform_source(
            &source,
            "/app/a.js",
            &options_with(serde_json::json!({"runtimeInjection": runtime})),
        )
        .unwrap_or_else(|error| panic!("{error:#}"));
        assert!(
            output.code.contains("export hook useV()"),
            "{}",
            output.code
        );
    }
}

/// `%match` in a generated string is not a copied `match`.
#[test]
fn generated_strings_may_spell_percent_match() {
    let source = format!(
        "{STYLES}export const s = stylex.create({{\n  a: {{content: '\"\\x25match\"'}}\n}});\n"
    );
    for verify in [true, false] {
        transform_source(
            &source,
            "/app/a.js",
            &options_with(serde_json::json!({"runtimeInjection": true, "__verifyOutput": verify})),
        )
        .unwrap_or_else(|error| panic!("{error:#}"));
    }
}

/// An optimizer annotation elsewhere in a file whose arrow signature hides a
/// comment.
#[test]
fn optimizer_annotations_next_to_hidden_signature_comments() {
    let source = format!(
        "{STYLES}export const s =\n  /*#__PURE__*/stylex.create({{a: {{color: 'red'}}}});\nexport const f = (x): /*hi\n*/ T => x;\n"
    );
    for verify in [true, false] {
        let output = transform_source(
            &source,
            "/app/a.js",
            &options_with(serde_json::json!({"__verifyOutput": verify})),
        )
        .unwrap_or_else(|error| panic!("{error:#}"));
        assert!(output.code.contains("/*hi\n*/"), "{}", output.code);
    }
}

/// An enum with unknown members (`...`) keeps them or is not reprinted.
#[test]
fn enum_unknown_members_are_never_dropped() {
    let source = "import css from '@stylexjs/atoms';\nexport class C {\n  m() {\n    enum E { A, ... }\n    return css.color('red');\n  }\n}\n";
    if let Ok(output) = transform_source(source, "/app/a.js", &options()) {
        assert!(output.code.contains("enum E { A, ... }"), "{}", output.code);
    }
}

/// `...` inside an enum value is not unknown-member syntax.
#[test]
fn enum_values_may_hold_dots() {
    let source = "import css from '@stylexjs/atoms';\nexport class C {\n  m() {\n    enum E { A = '...' }\n    return css.color('red');\n  }\n}\n";
    let output = transform_source(source, "/app/a.js", &options())
        .unwrap_or_else(|error| panic!("{error:#}"));
    assert!(output.code.contains("A = '...'"), "{}", output.code);
}
