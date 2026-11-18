//! Source-preserving emission of module shapes from real apps, against live Babel.
use serde_json::json;
use stylex_swc_plugin::{transform_source, StyleXTransformOptions};
// Only `transform` is used here.
#[allow(dead_code)]
#[path = "support/current_babel.rs"]
mod current_babel;

const HEADER: &str = "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({ a: { color: 'red' }, b: { color: 'blue' } });\n";

fn options() -> StyleXTransformOptions {
    serde_json::from_value(json!({"styleResolution":"application-order","sxPropName":"sx"}))
        .unwrap()
}

fn compile(body: &str) -> stylex_swc_plugin::TransformOutput {
    let source = format!("{HEADER}{body}");
    current_babel::transform(&source, "/tmp/emitter-current/app.tsx", &options())
}

/// Every comment of `body` survives, in source order.
fn keeps_comments(body: &str, output: &str) {
    let mut cursor = 0;
    for comment in ["/* kept */", "// moved"]
        .into_iter()
        .filter(|comment| body.contains(comment))
    {
        let at = output[cursor..]
            .find(comment)
            .unwrap_or_else(|| panic!("{comment} lost or reordered:\n{output}"));
        cursor += at + comment.len();
    }
}

// Each module below edits a JSX `sx` prop inside a construct the emitter used to re-emit whole.
// A re-emitted region keeps only the comments of the source it reuses and moves the others in
// front of it; when a reused comment came first, the emitter refused the module ("cannot
// preserve the relative order of comments"). Babel compiles all of them.
#[test]
fn export_default_function_edits_statement_by_statement() {
    let body = "export default function A({ n }: { /* kept */ n: number }) {\n  const x = n;\n  // moved\n  return <div sx={s.a}>{x}</div>;\n}\n";
    keeps_comments(body, &compile(body).code);
}

#[test]
fn conditional_and_logical_operands_are_edited_in_place() {
    for body in [
        "export const A = ({ on }: { on: boolean }) => (\n  <div>\n    {on ? <em>{/* kept */}</em> : (\n      // moved\n      <span sx={s.a} />\n    )}\n  </div>\n);\n",
        "declare function ready(n: number): boolean;\nexport const A = () => (\n  <div>\n    {ready(/* kept */ 1) && (\n      // moved\n      <span sx={s.a} />\n    )}\n  </div>\n);\n",
    ] {
        keeps_comments(body, &compile(body).code);
    }
}

#[test]
fn if_switch_and_loop_bodies_are_edited_statement_by_statement() {
    for body in [
        "declare function log(n: number): void;\nexport function B({ n }: { n: number }) {\n  if (n > 0) {\n    log(/* kept */ n);\n    // moved\n    return <span sx={s.a} />;\n  }\n  return null;\n}\n",
        "declare function log(n: number): void;\nexport function B({ n }: { n: number }) {\n  switch (n) {\n    case 1:\n      log(/* kept */ n);\n      // moved\n      return <span sx={s.a} />;\n    default:\n      return null;\n  }\n}\n",
        "declare function log(n: number): void;\nexport function B({ ns }: { ns: number[] }) {\n  const out = [];\n  for (const n of ns) {\n    log(/* kept */ n);\n    // moved\n    out.push(<span key={n} sx={s.a} />);\n  }\n  return out;\n}\n",
    ] {
        keeps_comments(body, &compile(body).code);
    }
}

#[test]
fn object_methods_and_assignments_are_edited_in_place() {
    for body in [
        "declare function log(n: number): void;\nexport const renderers = {\n  row(n: number) {\n    log(/* kept */ n);\n    // moved\n    return <span sx={s.a} />;\n  },\n};\n",
        "declare function ready(n: number): boolean;\nlet content: unknown;\ncontent = ready(/* kept */ 1) ? null : (\n  // moved\n  <span sx={s.a} />\n);\nexport { content };\n",
    ] {
        keeps_comments(body, &compile(body).code);
    }
}

// A reused optional chain in callee position used to be parenthesized, which ends the chain
// early (`(p?.items.map)(f)` throws where `p?.items.map(f)` short-circuits); the postflight
// check then refused the module as a lossy emission.
#[test]
fn a_reused_optional_chain_callee_keeps_its_chain() {
    let output = compile(
        "export const L = ({ p }: { p?: { items: number[] } }) => (\n  <ul>{p?.items.map((i) => <li key={i} sx={s.a} />)}</ul>\n);\n",
    );
    assert!(output.code.contains("p?.items.map("), "{}", output.code);
}

// Building the source map costs a walk over every character of the module, so it is built only
// when it is returned; the code is the same either way.
#[test]
fn the_code_does_not_depend_on_source_maps() {
    let source = format!("{HEADER}export const A = () => <div sx={{s.a}} />;\n");
    let mut with_maps = options();
    with_maps
        .additional_options
        .insert("sourceMaps".into(), json!(true));
    let mapped = transform_source(&source, "/tmp/emitter-current/app.tsx", &with_maps).unwrap();
    let plain = transform_source(&source, "/tmp/emitter-current/app.tsx", &options()).unwrap();
    assert_eq!(mapped.code, plain.code);
    assert!(mapped.source_map.is_some());
    assert!(plain.source_map.is_none());
}

// A rewritten arrow or function needs no parentheses in an initializer, argument, property
// value or JSX container. Babel prints none, and minifiers keep parentheses around functions
// as a hint to compile them eagerly.
#[test]
fn rewritten_functions_are_not_parenthesized() {
    for body in [
        "export const A = () => <div sx={s.a} />;\n",
        "export const B = function () { return <div sx={s.a} />; };\n",
        "declare function memo<T>(f: T): T;\nexport const C = memo(() => <div sx={s.a} />);\n",
        "export const D = { render: () => <div sx={s.a} /> };\n",
    ] {
        let output = compile(body);
        // The emitter prints `()=>`; a grouped function shows as `(()` or `(function` right
        // after its slot's opening token.
        for parenthesized in ["= (()", "= (function", "memo((()", ": (()"] {
            assert!(
                !output.code.contains(parenthesized),
                "{parenthesized} in:\n{}",
                output.code
            );
        }
    }
}

// `null` resets of an expanded shorthand are kept only where an earlier style of a runtime
// `stylex.props` call may set the key. An optional read such as `p?.view` is not a style; Babel's
// member visitor does not match it, so it does not keep every reset after it.
#[test]
fn an_optional_read_does_not_keep_null_resets() {
    let source = "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({ host: { display: 'flex' }, fill: { inset: 0 }, at: (v: number) => ({ left: v }) });\nexport const A = (p: any) => <div sx={[s.host, p?.view == null ? s.fill : s.at(p.view)]} />;\n";
    let output = current_babel::transform(source, "/tmp/emitter-current/app.tsx", &options());
    assert!(!output.code.contains(": null"), "{}", output.code);
}

// With `stylex.defaultMarker()` among the styles, the producer pass rewrites the marker call
// inside the JSX spread before the consumer pass compiles it; the spread must still become a
// static `className` attribute, as Babel writes it.
#[test]
fn a_static_sx_with_the_default_marker_becomes_attributes() {
    let output = compile("export const A = () => <div sx={[s.a, stylex.defaultMarker()]} />;\n");
    assert!(!output.code.contains("{...{"), "{}", output.code);
}
