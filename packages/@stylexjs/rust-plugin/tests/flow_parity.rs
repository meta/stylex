//! Flow input that Babel (with Flow's hermes parser) compiles, as www writes
//! it: `@flow` files with component syntax, `match`, casts and type
//! declarations next to StyleX. Each case was found in a sample of www files
//! and is reduced here to synthetic code.

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

fn options(extra: serde_json::Value) -> StyleXTransformOptions {
    let mut base = serde_json::json!({
        "__verifyOutput": true,
        "unstable_moduleResolution": {"type": "haste"},
    });
    for (key, value) in extra.as_object().unwrap() {
        base[key] = value.clone();
    }
    serde_json::from_value(base).unwrap()
}

fn compile(source: &str, filename: &str, extra: serde_json::Value) -> String {
    transform_source(source, filename, &options(extra))
        .unwrap_or_else(|error| panic!("{source}\n{error:#}"))
        .code
}

const DOCBLOCK: &str = "/**\n * @flow strict-local\n */\n";
const STYLES: &str =
    "import * as stylex from 'stylex';\nconst styles = stylex.create({root: {color: 'red'}});\n";

/// oxc reports any parse error in a file whose first comment says `@flow` as
/// "Flow is not supported". That hid the raw `>` and `}` in JSX text the
/// compiler repairs (Babel 7 reads them as text), and every real message.
#[test]
fn raw_jsx_text_in_flow_files_compiles() {
    for body in [
        "export default component Foo() {\n  return <div {...stylex.props(styles.root)}>a ==> b } c</div>;\n}\n",
        "export default function Foo(): React.Node {\n  return <div {...stylex.props(styles.root)}>a ==> b } c</div>;\n}\n",
        "export const a = <div {...stylex.props(styles.root)}>a ==> b } c</div>;\n",
    ] {
        let source = format!("{DOCBLOCK}{STYLES}{body}");
        let code = compile(&source, "/app/Foo.js", serde_json::json!({}));
        assert!(code.contains(">a ==> b } c</div>"), "{code}");
        assert!(code.contains("className=\"x1e2nbdu\""), "{code}");
    }
}

#[test]
fn parse_errors_in_flow_files_name_the_error() {
    for body in ["const = 1;\n", "export component Foo( {\n"] {
        let source = format!("{DOCBLOCK}{body}");
        let message = format!(
            "{:#}",
            transform_source(
                &source,
                "/app/Foo.js",
                // The pre-parse gate skips files with no StyleX import unparsed.
                &options(serde_json::json!({ "__preParseGate": false }))
            )
            .unwrap_err()
        );
        assert!(!message.contains("Flow is not supported"), "{message}");
    }
}

/// Generated statements that replace a removed one go where it was, as Babel
/// inserts them, not after the Flow declarations that follow it (blanked, so
/// not statements in oxc's AST).
#[test]
fn insertions_stay_ahead_of_blanked_declarations() {
    let injected = serde_json::json!({"dev": true, "runtimeInjection": true});
    let cases = [
        // The styles statement is removed and its rules injected in its place.
        format!("{DOCBLOCK}import * as stylex from 'stylex';\nconst A = 1;\nconst styles = stylex.create({{root: {{color: 'red'}}}});\ntype Props = {{a: number}};\nexport type Q = string;\nexport default component Foo() {{\n  return <div {{...stylex.props(styles.root)}} />;\n}}\n"),
        // Declarations before the styles statement stay before the rules.
        format!("{DOCBLOCK}import * as stylex from 'stylex';\ntype Before = number;\nconst styles = stylex.create({{root: {{color: 'red'}}}});\ntype Props = {{a: number}};\nexport function Foo(): React.Node {{\n  return <div {{...stylex.props(styles.root)}} />;\n}}\n"),
        // At the end of the file.
        format!("{DOCBLOCK}import * as stylex from 'stylex';\nexport const a: string = 'a';\nconst styles = stylex.create({{root: {{color: 'blue'}}}});\ntype Props = {{a: number}};\n"),
    ];
    for source in &cases {
        let code = compile(source, "/app/Foo.js", injected.clone());
        let inject = code.find("_inject2({").unwrap_or_else(|| panic!("{code}"));
        let props = code.find("type Props").unwrap_or_else(|| panic!("{code}"));
        assert!(inject < props, "{code}");
        if let Some(before) = code.find("type Before") {
            assert!(before < inject, "{code}");
        }
    }
}

/// The debug data (`data-style-src`, `$$css`) names each style's line. The
/// code frame's reparse read the file as plain JavaScript, which Flow input
/// is not, and gave no line or a line of the printed module.
#[test]
fn flow_input_keeps_style_lines() {
    let debug = serde_json::json!({"dev": true, "debug": true, "enableDebugDataProp": true});
    let styles = "import * as stylex from 'stylex';\nconst styles = stylex.create({\n  root: {color: 'red'},\n  other: {color: 'blue'},\n});\n";
    let plain = compile(
        &format!("{DOCBLOCK}{styles}export default function Foo(): React.Node {{\n  return <div {{...stylex.props(styles.root, styles.other)}} />;\n}}\nexport const o = styles.other;\n"),
        "/app/Foo.js",
        debug.clone(),
    );
    let lines = |code: &str| -> Vec<String> {
        code.match_indices("Foo.js:")
            .map(|(at, _)| {
                code[at..]
                    .chars()
                    .take_while(|c| *c != '"' && *c != ';')
                    .collect()
            })
            .collect()
    };
    let expected = lines(&plain);
    assert!(expected.contains(&"Foo.js:6".to_owned()), "{plain}");
    assert!(expected.contains(&"Foo.js:7".to_owned()), "{plain}");
    for head in [
        "",
        "hook useX(): number { return 1; }\n",
        "const m = (x: number) => match (x) { 1 => 'a', _ => 'b' };\n",
    ] {
        let flow = compile(
            &format!("{DOCBLOCK}{styles}{head}export default component Foo() {{\n  return <div {{...stylex.props(styles.root, styles.other)}} />;\n}}\nexport const o = styles.other;\n"),
            "/app/Foo.js",
            debug.clone(),
        );
        assert_eq!(lines(&flow), expected, "{flow}");
    }
}

/// Imports the compiler adds go ahead of type declarations that open the
/// file, as Babel puts them at the start of the program.
#[test]
fn added_imports_stay_ahead_of_leading_declarations() {
    let source = format!(
        "{DOCBLOCK}// Rows.\ntype Row = {{a: number}};\nimport * as stylex from 'stylex';\nconst styles = stylex.create({{root: {{color: 'red'}}}});\nexport default component Foo() {{\n  return <div {{...stylex.props(styles.root)}} />;\n}}\n"
    );
    let code = compile(
        &source,
        "/app/Foo.js",
        serde_json::json!({"dev": true, "runtimeInjection": true}),
    );
    let import = code
        .find("import _inject")
        .unwrap_or_else(|| panic!("{code}"));
    let row = code.find("type Row").unwrap_or_else(|| panic!("{code}"));
    assert!(import < row, "{code}");
    assert!(code.find("// Rows.").unwrap() < import, "{code}");
}

/// `match` cases with alternatives that bind nothing but are not all
/// constants (wildcards, arrays, objects, a leading `|`), and `as` over a
/// parenthesized pattern, compile, and the `match` stays as written.
#[test]
fn match_alternatives_without_bindings_compile() {
    for (cases, written) in [
        ("E.A => 1,\n    E.B | _ => 2,", "E.B | _ => 2"),
        (
            "[true, _] | [false, null] => 1,\n    [false, const d] if (d < 0) => 2,\n    _ => 3,",
            "[true, _] | [false, null] => 1",
        ),
        (
            "E.A =>\n      1,\n    | E.B\n    | E.C => 2,\n    _ => 3,",
            "| E.B\n    | E.C => 2",
        ),
        (
            "'pen' => 1,\n    ('box' | 'circle') as shape => shape,\n    _ => 3,",
            "('box' | 'circle') as shape => shape",
        ),
        (
            "{kind: 'a', ...} | {kind: 'b', x: _} => 1,\n    _ => 2,",
            "{kind: 'a', ...} | {kind: 'b', x: _} => 1",
        ),
        (
            "-1 | 0n | 'x' | true | null | undefined => 1,\n    _ => 2,",
            "-1 | 0n | 'x' | true | null | undefined => 1",
        ),
        (
            "[1 | 2, _] | {a: 'x' | 'y'} => 1,\n    [const a, _] => a,\n    _ => 2,",
            "[1 | 2, _] | {a: 'x' | 'y'} => 1",
        ),
    ] {
        let source = format!(
            "{DOCBLOCK}{STYLES}export component C(k: mixed) {{\n  const v = match (k) {{\n    {cases}\n  }};\n  return <div {{...stylex.props(styles.root)}} data-v={{v}} />;\n}}\n"
        );
        let code = compile(&source, "/app/C.js", serde_json::json!({}));
        assert!(code.contains(written), "{code}");
        assert!(code.contains("className=\"x1e2nbdu\""), "{code}");
    }
    let statement = format!(
        "{DOCBLOCK}{STYLES}export function f(k: mixed): string {{\n  match (k) {{\n    [1, _] | [2, _] => {{\n      return stylex.props(styles.root).className ?? '';\n    }}\n    _ => {{}}\n  }}\n  return '';\n}}\n"
    );
    let code = compile(&statement, "/app/f.js", serde_json::json!({}));
    assert!(code.contains("[1, _] | [2, _] => {"), "{code}");
    assert!(!code.contains("stylex.props"), "{code}");
}

/// Flow's parser (and Babel through it) reads an annotation on a loop head's
/// binding; the SWC Flow parser did not.
#[test]
fn annotated_loop_heads_compile() {
    let source = format!(
        "{DOCBLOCK}{STYLES}export function f(y: Array<number>, o: {{[string]: number}}): number {{\n  let s = 0;\n  for (const x: number of y) {{ s += x; }}\n  for (const k: string in o) {{ s += o[k]; }}\n  for (const [a, b]: [number, number] of []) {{ s += a + b; }}\n  return s;\n}}\nexport const p = stylex.props(styles.root);\n"
    );
    let code = compile(&source, "/app/f.js", serde_json::json!({}));
    for kept in [
        "for (const x: number of y)",
        "for (const k: string in o)",
        "for (const [a, b]: [number, number] of [])",
    ] {
        assert!(code.contains(kept), "{code}");
    }
    assert!(code.contains("className: \"x1e2nbdu\""), "{code}");
}

/// A JSX element whose StyleX attribute is rewritten keeps its other
/// attributes as written, so Flow syntax in them (a `match`, a cast) does not
/// stop the compile.
#[test]
fn rewritten_jsx_elements_keep_flow_attributes() {
    let source = format!(
        "{DOCBLOCK}{STYLES}export component C(k: string) {{\n  return (\n    <div\n      {{...stylex.props(styles.root)}}\n      onKeyDown={{event => {{\n        const t = match (event.key) {{\n          'A' | 'B' => 1,\n          _ => null,\n        }};\n        use(t as ?number);\n      }}}}\n    />\n  );\n}}\n"
    );
    let code = compile(&source, "/app/C.js", serde_json::json!({}));
    assert!(code.contains("'A' | 'B' => 1,"), "{code}");
    assert!(code.contains("use(t as ?number);"), "{code}");
    assert!(code.contains("className=\"x1e2nbdu\""), "{code}");
}

/// `create()` under a cast (`stylex.create({...}) as T`, `(stylex.create({...}): T)`)
/// compiles, as in Babel; the emitter splices the call and keeps the cast.
#[test]
fn cast_create_calls_compile() {
    let flow = format!(
        "{DOCBLOCK}import * as stylex from 'stylex';\nexport const s = stylex.create({{root: {{color: 'red'}}}}) as Readonly<{{root: X}}>;\nexport default (stylex.create({{a: {{color: 'blue'}}}}): Foo);\nexport const r = (stylex.create({{b: {{color: 'green'}}}}) as S).b;\n"
    );
    let code = compile(&flow, "/app/a.js", serde_json::json!({}));
    assert!(code.contains("}) as Readonly<{root: X}>;"), "{code}");
    assert!(code.contains("}): Foo);"), "{code}");
    assert!(code.contains("}) as S).b;"), "{code}");
    assert!(!code.contains("stylex.create"), "{code}");
    let typescript = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({root: {color: 'red'}}) satisfies S;\nexport const r = (stylex.create({b: {color: 'green'}}) as S).b;\n";
    let code = compile(typescript, "/app/a.ts", serde_json::json!({}));
    assert!(code.contains("}) satisfies S;"), "{code}");
    assert!(!code.contains("stylex.create"), "{code}");
}

/// A dynamic style's compiled arrow drops its return type, as Babel's new
/// arrow does: it typed the authored object, not the compiled array.
#[test]
fn dynamic_style_arrows_drop_their_return_types() {
    let flow = format!(
        "{DOCBLOCK}import * as stylex from 'stylex';\nexport const s = stylex.create({{\n  root: (gap: number): {{[key: string]: string | number}} => ({{rowGap: gap}}),\n  size: <T: number>(\n    height: T,\n  ): {{height: T}} => ({{height}}),\n}});\n"
    );
    let code = compile(&flow, "/app/a.js", serde_json::json!({}));
    assert!(code.contains("root: (gap: number)=>"), "{code}");
    assert!(code.contains("size: <T: number>(height: T)=>"), "{code}");
    assert!(!code.contains("{[key: string]: string | number}"), "{code}");
    let typescript = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({root: (gap: number): Record<string, number> => ({rowGap: gap})});\n";
    let code = compile(typescript, "/app/a.ts", serde_json::json!({}));
    assert!(code.contains("root: (gap: number)=>"), "{code}");
}

/// More `match` patterns www writes: `as` bindings inside objects and
/// arrays over patterns that bind nothing, `_ as x`, and parenthesized
/// patterns inside arrays.
#[test]
fn nested_match_bindings_compile() {
    for (cases, written) in [
        (
            "{status: ('a' | 'b') as const status, const v} => status,\n    _ => 1,",
            "{status: ('a' | 'b') as const status, const v} => status",
        ),
        (
            "{kind: 'text', step: {role: 'x', ...} as const step} => step,\n    _ => 1,",
            "step: {role: 'x', ...} as const step} => step",
        ),
        (
            "[1, _] as const pair => pair,\n    _ as value => value,",
            "_ as value => value",
        ),
        (
            "['SMB', ('A' | 'B')] => 1,\n    ['SMB', _] => 2,\n    _ => null,",
            "['SMB', ('A' | 'B')] => 1",
        ),
        (
            "{a: (1 | 2), b: [(_)]} => 1,\n    _ => 2,",
            "{a: (1 | 2), b: [(_)]} => 1",
        ),
    ] {
        let source = format!(
            "{DOCBLOCK}{STYLES}export component C(k: mixed) {{\n  const v = match (k) {{\n    {cases}\n  }};\n  return <div {{...stylex.props(styles.root)}} data-v={{v}} />;\n}}\n"
        );
        let code = compile(&source, "/app/C.js", serde_json::json!({}));
        assert!(code.contains(written), "{code}");
        assert!(code.contains("className=\"x1e2nbdu\""), "{code}");
    }
}

/// Match patterns Babel (through Flow's hermes parser) rejects are rejected
/// with its messages, though Flow's parser reads them.
#[test]
fn invalid_match_patterns_are_rejected_like_babel() {
    for (cases, message) in [
        (
            "(const y) as z => y,",
            "Match 'as' patterns are not allowed directly on binding patterns.",
        ),
        (
            "{a: 1, a: 2} | _ => 0,",
            "Duplicate property name 'a' in match object pattern.",
        ),
        (
            "{a: 1, 'a': 2} => 0,",
            "Duplicate property name 'a' in match object pattern.",
        ),
        (
            "{1: _, 1.0: _} => 0,",
            "Duplicate property name '1' in match object pattern.",
        ),
        (
            "[const a, const a] => a,",
            "Duplicate variable name 'a' in match case pattern.",
        ),
        (
            "{x: const a, ...const a} => a,",
            "Duplicate variable name 'a' in match case pattern.",
        ),
        (
            "([1, _] as const a) | 2 => 0,",
            "Bindings in match 'or' patterns are not yet supported.",
        ),
        (
            "[const a] | 2 => 0,",
            "Bindings in match 'or' patterns are not yet supported.",
        ),
        (
            "-0 => 0,",
            "'+0' and '-0' are not yet supported in match unary patterns.",
        ),
        (
            "[var a] => a,",
            "'var' bindings are not allowed. Use 'const' or 'let'.",
        ),
    ] {
        let source = format!("{DOCBLOCK}{STYLES}export const v = (x: mixed) => match (x) {{\n  {cases}\n  _ => 1,\n}};\nexport const p = stylex.props(styles.root);\n");
        let error = transform_source(&source, "/app/a.js", &options(serde_json::json!({})))
            .map(|output| output.code)
            .unwrap_err();
        let error = format!("{error:#}");
        assert!(error.contains(message), "{cases}\n{error}");
    }
}

/// Parenthesized `|` alternatives and parenthesized types in casts compile.
#[test]
fn parenthesized_alternatives_and_cast_types_compile() {
    let source = format!(
        "{DOCBLOCK}{STYLES}export const v = (x: mixed) => match (x) {{\n  (1) | (2 | 3) => stylex.props(styles.root),\n  _ => null,\n}};\n"
    );
    let code = compile(&source, "/app/a.js", serde_json::json!({}));
    assert!(code.contains("(1) | (2 | 3) =>"), "{code}");
    let typescript = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red'}}) as (S & T);\nexport const t = (stylex.create({b: {color: 'blue'}}) satisfies (S | T)[]).b;\n";
    let code = compile(typescript, "/app/a.ts", serde_json::json!({}));
    assert!(code.contains("}) as (S & T);"), "{code}");
    assert!(!code.contains("stylex.create"), "{code}");
}

/// A string after a blanked declaration at the start of the file keeps the
/// `;` that stops it reading as a directive; statements inserted ahead of it
/// make that `;` unneeded in the output, which still compiles and checks.
#[test]
fn prologue_guards_survive_insertions() {
    let source = "/* @flow */\ntype T = number;\n'use client';\nimport * as stylex from 'stylex';\nconst s = stylex.create({a: {color: 'red'}});\nexport const p = stylex.props(s.a);\n";
    let code = compile(
        source,
        "/app/a.js",
        serde_json::json!({"runtimeInjection": true}),
    );
    assert!(code.contains("type T = number;\n'use client';"), "{code}");
    assert!(
        code.find("_inject2({").unwrap() > code.find("'use client'").unwrap(),
        "{code}"
    );
}

/// Numeric keys compare as JavaScript spells them (`String(1e-7)` is
/// `"1e-7"`), and cases after an unguarded catch-all are not checked, as
/// Babel stops reading there.
#[test]
fn match_key_names_and_reachability_follow_babel() {
    let wrap = |cases: &str| {
        format!("{DOCBLOCK}{STYLES}export const v = (x: mixed) => match (x) {{\n  {cases}\n  _ => 1,\n}};\nexport const p = stylex.props(styles.root);\n")
    };
    for cases in [
        "{1e-7: _, \"0.0000001\": _} => 0,",
        "{0: _, \"-0\": _} => 0,",
        "{0.5: _, \".5\": _} => 0,",
        "_ => 0,\n  {a: 1, a: 2} => 2,",
        "const y => y,\n  {a: 1, a: 2} => 2,",
        "(1 | _) => 0,\n  {a: 1, a: 2} => 2,",
    ] {
        compile(&wrap(cases), "/app/a.js", serde_json::json!({}));
    }
    for (cases, name) in [
        ("{1e-7: _, \"1e-7\": _} => 0,", "1e-7"),
        ("{1e21: _, \"1e+21\": _} => 0,", "1e+21"),
        (
            "{123456789012345680000: _, \"123456789012345680000\": _} => 0,",
            "123456789012345680000",
        ),
        ("{1e400: _, \"Infinity\": _} => 0,", "Infinity"),
        ("_ if (true) => 0,\n  {a: 1, a: 2} => 2,", "a"),
    ] {
        let error = transform_source(&wrap(cases), "/app/a.js", &options(serde_json::json!({})))
            .map(|output| output.code)
            .unwrap_err();
        let expected = format!("Duplicate property name '{name}' in match object pattern.");
        assert!(
            format!("{error:#}").contains(&expected),
            "{cases}\n{error:#}"
        );
    }
}
