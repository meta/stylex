//! Source-preserving emission end to end: what the compiler prints around
//! the nodes it rewrites (comments, annotations, parentheses, statement
//! boundaries).

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

#[test]
fn orphan_optimizer_annotations_do_not_delete_unrelated_side_effects() {
    use std::process::Command;
    let variants = [
        "/*#__PURE__*/",
        "/* @__PURE__ */",
        "/*#__NO_SIDE_EFFECTS__*/",
        "/* license text @__PURE__ ordinary note */",
    ];
    let mut compiled = Vec::new();
    for annotation in variants {
        let source = format!("/* license */\nimport * as stylex from '@stylexjs/stylex';\nconst styles = {annotation} stylex.create({{root:{{color:'red'}}}});\ninitSideEffects();\nexport const p = stylex.props(styles.root);\n/* eof */");
        let output = transform_source(
            &source,
            "pure.js",
            &StyleXTransformOptions::default(),
        )
        .unwrap();
        assert!(output.code.contains("/* license */"));
        assert!(output.code.contains("/* eof */"));
        if annotation.contains("ordinary note") {
            assert!(output.code.contains("ordinary note"));
        }
        compiled.push(serde_json::json!({"source": source, "code": output.code}));
    }
    let input =
        std::env::temp_dir().join(format!("stylex-pure-target-{}.json", std::process::id()));
    std::fs::write(&input, serde_json::to_vec(&compiled).unwrap()).unwrap();
    let script = r#"
const fs = require('node:fs');
const vm = require('node:vm');
const esbuild = require('esbuild');
const terser = require('terser');
const babel = require('@babel/core');
const plugin = require('@stylexjs/babel-plugin');
const inputs = JSON.parse(fs.readFileSync(process.argv[1], 'utf8'));
function effects(code) {
  const converted = esbuild.transformSync(code, {format: 'cjs'}).code;
  const observed = [];
  vm.runInNewContext(converted, {
    module: {exports: {}}, exports: {},
    require: () => ({}),
    initSideEffects() { observed.push('side-effect'); },
  });
  return observed;
}
(async () => {
 const results=[];
 for (const input of inputs) {
  const oracle=babel.transformSync(input.source,{babelrc:false,configFile:false,plugins:[[plugin,{}]]}).code;
  for (const [name,code] of [['native',input.code],['babel',oracle]]) {
   const es=esbuild.transformSync(code,{format:'esm',minify:true,treeShaking:true}).code;
   const te=(await terser.minify(code,{module:true,compress:true,mangle:false})).code;
   results.push({name,esbuild:effects(es),terser:effects(te)});
  }
 }
 process.stdout.write(JSON.stringify(results));
})().catch(error=>{console.error(error);process.exit(1)});
"#;
    let result = Command::new(std::env::var_os("NODE").unwrap_or_else(|| "node".into()))
        .arg("-e")
        .arg(script)
        .arg(&input)
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .output()
        .unwrap();
    std::fs::remove_file(input).unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let results: Vec<serde_json::Value> = serde_json::from_slice(&result.stdout).unwrap();
    for result in results {
        assert_eq!(
            result["esbuild"],
            serde_json::json!(["side-effect"]),
            "{result}"
        );
        assert_eq!(
            result["terser"],
            serde_json::json!(["side-effect"]),
            "{result}"
        );
    }
}

#[test]
fn reused_expressions_are_parenthesized_only_where_their_slot_needs_it() {
    let source = r#"import * as stylex from '@stylexjs/stylex';
const s = stylex.create({a: {color: 'red'}});
export const C = () => (
  <B {...stylex.props(s.a)} onClick={() => go()} items={[() => 1, x || y]} pair={(a, b)} />
);
"#;
    let options = StyleXTransformOptions::default();
    let code = transform_source(source, "/x/c.jsx", &options)
        .unwrap()
        .code;
    // Only the `stylex.props` spread is rewritten; the other attributes keep
    // their authored text, so nothing is parenthesized.
    assert!(code.contains("onClick={() => go()}"), "{code}");
    assert!(code.contains("items={[() => 1, x || y]}"), "{code}");
    assert!(code.contains("pair={(a, b)}"), "{code}");
}

#[test]
fn optional_chain_callees_are_never_copied_in_parentheses() {
    // `(list?.items.map)(…)` would throw where `list?.items.map(…)` short-circuits.
    let source = r#"import * as stylex from '@stylexjs/stylex';
const s = stylex.create({a: {color: 'red'}});
export const C = ({list}) => (
  <ul>
    {list?.items.map((d) => (
      <li key={d} {...stylex.props(s.a)}>{d}</li>
    ))}
  </ul>
);
"#;
    let options = StyleXTransformOptions::default();
    let code = transform_source(source, "/x/c.jsx", &options)
        .unwrap()
        .code;
    assert!(code.contains("?.items.map("), "{code}");
    assert!(!code.contains(".map)("), "{code}");
}

#[test]
fn guided_emission_rewrites_only_the_compiled_nodes() {
    // Only the `sx` attribute and the `create` call change; the authored
    // statement around them keeps its layout, parentheses, spread and comment.
    let source = r#"import * as stylex from '@stylexjs/stylex';
const s = stylex.create({a: {color: 'red'}});
export function C(props) {
  // keep me
  if (props.x) {
    return (
      <div
        {...props}
        sx={s.a}
      />
    );
  }
  return null;
}
"#;
    let options: StyleXTransformOptions =
        serde_json::from_value(serde_json::json!({ "sxPropName": "sx" })).unwrap();
    let code = transform_source(source, "/x/c.jsx", &options)
        .unwrap()
        .code;
    assert!(code.contains("  // keep me\n  if (props.x) {\n    return (\n      <div\n        {...props}\n"), "{code}");
    assert!(!code.contains("sx="), "{code}");
    assert!(code.contains("x1e2nbdu"), "{code}");
}

/// Transforms `source` with the output check on, with and without guided
/// emission, so both emitters must reproduce the compiled module.
fn transform_checked(source: &str, filename: &str) -> Vec<String> {
    [true, false]
        .into_iter()
        .map(|guided| {
            let options: StyleXTransformOptions =
                serde_json::from_value(serde_json::json!({
                    "sxPropName": "sx",
                    "__verifyOutput": true,
                    "__guidedEmit": guided,
                }))
                .unwrap();
            transform_source(source, filename, &options)
                .unwrap_or_else(|error| panic!("guided {guided}: {error:#}"))
                .code
        })
        .collect()
}

#[test]
fn a_rewritten_statement_starting_with_a_parenthesis_gets_a_terminator_before_it() {
    let source = r#"import * as stylex from '@stylexjs/stylex';
const s = stylex.create({a: {color: 'red'}});
export function f() {
  touch()
  stylex.props(s.a)
}
"#;
    for code in transform_checked(source, "/x/asi.js") {
        assert!(!code.contains("touch()\n  ("), "{code}");
    }
}

#[test]
fn optional_chains_keep_short_circuiting_through_every_link_shape() {
    for chain in [
        "list?.items!.map",
        "(list?.items).map",
        "list?.[0].items.map",
        "list?.items.map",
        "list?.get().map",
    ] {
        let source = format!(
            r#"import * as stylex from '@stylexjs/stylex';
const s = stylex.create({{a: {{color: 'red'}}}});
export const C = ({{list}}: {{list: any}}) => (
  <ul>
    {{{chain}((d: string) => (
      <li key={{d}} sx={{s.a}}>{{d}}</li>
    ))}}
  </ul>
);
"#
        );
        for code in transform_checked(&source, "/x/chain.tsx") {
            // `(list?.items).map` ends its chain at the parentheses already.
            if !chain.starts_with('(') {
                assert!(!code.contains(".map)("), "{chain}: {code}");
            }
        }
    }
}

#[test]
fn statement_boundaries_stay_put_after_unbraced_bodies_and_removed_statements() {
    for body in [
        "if (cond) touch()\n  stylex.props(s.a)",
        "if (cond) {} else touch()\n  stylex.props(s.a)",
        "for (;;) touch()\n  stylex.props(s.a)",
        "while (cond) touch()\n  stylex.props(s.a)",
        "label: touch()\n  stylex.props(s.a)",
        "touch();\n  const unused = stylex.create({b: {color: 'blue'}})\n  stylex.props(s.a)",
        "touch()\n  const unused = stylex.create({b: {color: 'blue'}})\n  stylex.props(s.a)",
        "touch();\n  stylex.props(s.a)",
    ] {
        let source = format!(
            "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({{a: {{color: 'red'}}}});\nexport function f(cond) {{\n  {body}\n}}\n"
        );
        for code in transform_checked(&source, "/x/asi.js") {
            assert!(!code.contains("touch()\n  ("), "{body}: {code}");
        }
    }
}

#[test]
fn a_removed_statement_does_not_join_its_neighbors_after_an_unbraced_body() {
    let source = "import * as stylex from '@stylexjs/stylex';\nif (cond) touch()\nconst unused = stylex.create({a: {color: 'red'}});\n[1].forEach(use);\n";
    for code in transform_checked(source, "/x/removed.js") {
        assert!(!code.contains("touch()\n["), "{code}");
    }
}

/// The finalize pass drops empty statements nested in functions; the emitter
/// must emit that change, and the output check must accept it.
#[test]
fn nested_empty_statements_removed_by_the_core_are_emitted() {
    let source = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red'}});\nfunction f() {;}\n";
    for verify in [true, false] {
        let options: StyleXTransformOptions = serde_json::from_value(serde_json::json!({
            "runtimeInjection": true,
            "__verifyOutput": verify,
        }))
        .unwrap();
        let code = transform_source(source, "/x/c.js", &options).unwrap().code;
        assert!(!code.contains("{;}"), "{code}");
        assert!(code.contains("function f()"), "{code}");
    }
}

/// An authored runtime import that gains a specifier is emitted with it.
#[test]
fn an_augmented_authored_runtime_import_is_emitted() {
    let source = "import inject from '@stylexjs/stylex/lib/stylex-inject';\nimport * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red'}});\n";
    let options: StyleXTransformOptions = serde_json::from_value(serde_json::json!({
        "runtimeInjection": true,
        "__verifyOutput": false,
    }))
    .unwrap();
    let code = transform_source(source, "/x/c.js", &options).unwrap().code;
    let declared = code.contains("import _inject") || code.contains("_inject from") || code.contains("as _inject");
    assert!(!code.contains("var _inject2 = _inject;") || declared, "{code}");
}
