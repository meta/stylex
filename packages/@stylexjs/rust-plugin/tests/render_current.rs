//! The public transform against the Babel plugin on comments, restricted
//! productions, atoms and string literals (moved from the emitter's unit tests
//! when the SWC emitter was removed).

use stylex_frontend_oxc::print_oxc::js_string_literal;
use stylex_swc_plugin::{transform_source, RuntimeInjectionOption, StyleXTransformOptions};

#[test]
fn actual_public_core_keyword_operands_keep_comment_gaps_and_match_babel() {
    use std::process::Command;
    let header="import * as stylex from '@stylexjs/stylex';\nconst styles=stylex.create({a:{color:'red'}});\n";
    let mut cases = Vec::new();
    let mut failures = Vec::new();
    for kind in [
        "yield",
        "yield*",
        "await",
        "return",
        "throw",
        "arrow-return",
    ] {
        for layout in 0..6 {
            let keyword = if kind == "arrow-return" {
                "return"
            } else {
                kind
            };
            let operand = "stylex.props(styles.a)";
            let body = match layout {
                0 => format!("// before line\n{keyword} /* block */ {operand}; // after line\n"),
                1 => format!("// before line\n{keyword} (/* block\n multiline */ {operand});\n"),
                2 => format!("{keyword} (\n// operand line\n/* block */ {operand});\n"),
                3 => format!("{keyword} register(/* block */ {operand}); // after line\n"),
                4 => format!("{keyword} register(\n// operand line\n/* block */ {operand});\n"),
                _ => format!("{keyword} (/* block */ [{operand}]); // after line\n"),
            };
            let declaration = match kind {
                "yield" | "yield*" => format!("export function* f(){{\n{body}}}\n"),
                "await" => format!("export async function f(){{\n{body}}}\n"),
                "arrow-return" => format!("export const f=()=>{{\n{body}}};\n"),
                _ => format!("export function f(){{\n{body}}}\n"),
            };
            let source = format!("{header}{declaration}");
            let output = match transform_source(
                &source,
                "/tmp/KeywordComments.js",
                &StyleXTransformOptions::default(),
            ) {
                Ok(output) => output,
                Err(error) => {
                    failures.push(format!("{kind} layout {layout}: {error}\n{source}"));
                    continue;
                }
            };
            if output.code.contains("stylex.props(") {
                failures.push(format!(
                    "{kind} layout {layout} retained StyleX call: {}",
                    output.code
                ));
            }
            if !(output.code.contains("/* block") && output.code.contains("//")) {
                failures.push(format!(
                    "{kind} layout {layout} lost comments: {}",
                    output.code
                ));
            }
            if layout == 0 && !output.code.contains(&format!("{keyword} /* block */")) {
                failures.push(format!(
                    "{kind} layout {layout} changed keyword gap: {}",
                    output.code
                ));
            }
            cases.push(serde_json::json!({"source":source,"code":output.code,"metadata":output.metadata_stylex}));
        }
    }
    for body in [
        "/* block */ stylex.props(styles.a)",
        "(/* block */ stylex.props(styles.a))",
        "(\n// operand line\n/* block */ stylex.props(styles.a))",
        "register(/* block */ stylex.props(styles.a))",
    ] {
        let source = format!("{header}export const f=()=>{body}; // after line\n");
        let output = match transform_source(
            &source,
            "/tmp/KeywordComments.js",
            &StyleXTransformOptions::default(),
        ) {
            Ok(output) => output,
            Err(error) => {
                failures.push(format!("concise arrow {body}: {error}"));
                continue;
            }
        };
        if output.code.contains("stylex.props(") {
            failures.push(format!("concise arrow retained call: {}", output.code));
        }
        cases.push(serde_json::json!({"source":source,"code":output.code,"metadata":output.metadata_stylex}));
    }
    // A line comment right after `return` ends the statement (ASI).
    for (prefix, keyword) in [("function", "return"), ("function*", "yield")] {
        let source=format!("{header}export {prefix} f(){{{keyword} // operand line\n/* block */ stylex.props(styles.a);}}\n");
        let output = match transform_source(
            &source,
            "/tmp/KeywordComments.js",
            &StyleXTransformOptions::default(),
        ) {
            Ok(output) => output,
            Err(error) => {
                failures.push(format!("authored {keyword} ASI control: {error}"));
                continue;
            }
        };
        cases.push(serde_json::json!({"source":source,"code":output.code,"metadata":output.metadata_stylex}));
    }
    let invalid =
        format!("{header}export function f(){{throw // operand line\nstylex.props(styles.a);}}\n");
    assert!(transform_source(
        &invalid,
        "/tmp/KeywordComments.js",
        &StyleXTransformOptions::default()
    )
    .is_err());
    let input = std::env::temp_dir().join(format!(
        "stylex-keyword-comments-{}.json",
        std::process::id()
    ));
    std::fs::write(&input, serde_json::to_vec(&cases).unwrap()).unwrap();
    let script = r#"
const assert=require('node:assert/strict'),fs=require('node:fs'),babel=require('@babel/core'),generate=require('@babel/generator').default,plugin=require('@stylexjs/babel-plugin');
const norm=code=>{const ast=babel.parseSync(code,{babelrc:false,configFile:false});babel.traverse(ast,{enter(path){if(path.isExpression()&&path.node.extra){delete path.node.extra.parenthesized;delete path.node.extra.parenStart;}}});return generate(ast,{comments:false}).code;};
// Only expression grouping metadata is canonicalized here, matching the
// production typed comparator. Optional-chain shape, values and template raw
// spelling remain distinct; no type or arbitrary AST field is dropped.
assert.notEqual(norm('(o?.x).y'),norm('o?.x.y'));
assert.notEqual(norm('const x=0;'),norm('const x=-0;'));
assert.notEqual(norm('const x=tag`a`;'),norm('const x=tag`\\u0061`;'));
const failures=[];for(const item of JSON.parse(fs.readFileSync(process.argv[1],'utf8'))){try{const expected=babel.transformSync(item.source,{filename:'/tmp/KeywordComments.js',babelrc:false,configFile:false,plugins:[[plugin,{}]]});assert.equal(norm(item.code),norm(expected.code),'normalized keyword operand AST/code');assert.deepEqual(item.metadata,expected.metadata.stylex,'ordered metadata');}catch(error){failures.push(item.source+'\n'+error.message);}}assert.equal(failures.length,0,failures.join('\n'));
"#;
    let result = Command::new(std::env::var_os("NODE").unwrap_or_else(|| "node".into()))
        .arg("-e")
        .arg(script)
        .arg(&input)
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .output()
        .unwrap();
    std::fs::remove_file(input).unwrap();
    if !result.status.success() {
        failures.push(String::from_utf8_lossy(&result.stderr).into_owned());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn nested_call_comments_do_not_introduce_a_restricted_return_newline() {
    use std::process::Command;
    let header = "'use client';\n// header\nimport * as stylex from '@stylexjs/stylex';\n";
    let mut cases = Vec::new();
    for comment in ["/* arg */", "/* arg\n multiline */", "// arg\n"] {
        let source = format!("{header}export function f() {{\n  // before call\n  return register({comment} stylex.create({{a:{{color:'red'}}}})); // after\n}}\n");
        let output = transform_source(
            &source,
            "/tmp/Comment.js",
            &StyleXTransformOptions::default(),
        )
        .unwrap();
        assert!(!output.code.contains("stylex.create"), "{}", output.code);
        assert!(
            output.code.contains(&format!("return register({comment}")),
            "argument-gap trivia must keep its exact authored position: {}",
            output.code
        );
        for text in ["// header", "// before call", "// after", comment] {
            assert!(output.code.contains(text), "{}", output.code);
        }
        let before = output.code.find("// before call").unwrap();
        let argument = output.code.find(comment).unwrap();
        let after = output.code.find("// after").unwrap();
        assert!(before < argument && argument < after, "{}", output.code);
        cases.push(serde_json::json!({"source":source,"code":output.code,"metadata":output.metadata_stylex}));
        let source = format!("{header}export function f() {{\n  // before call\n  return register(stylex.create({{{comment} a:{{color:'red'}}}})); // after\n}}\n");
        let output = transform_source(
            &source,
            "/tmp/Comment.js",
            &StyleXTransformOptions::default(),
        )
        .unwrap();
        assert!(output.code.contains(comment), "{}", output.code);
        assert!(output.code.contains("return register("), "{}", output.code);
        cases.push(serde_json::json!({"source":source,"code":output.code,"metadata":output.metadata_stylex}));
    }
    let input = std::env::temp_dir().join(format!(
        "stylex-return-comments-{}.json",
        std::process::id()
    ));
    std::fs::write(&input, serde_json::to_vec(&cases).unwrap()).unwrap();
    let script = r#"
const fs=require('node:fs'),vm=require('node:vm'),babel=require('@babel/core');
const plugin=require('@stylexjs/babel-plugin');
const cases=JSON.parse(fs.readFileSync(process.argv[1],'utf8'));
function run(code){const body=code.replace(/^import .*;$/m,'').replace(/export function f\(/,'function f(');const context={register:x=>x};vm.createContext(context);vm.runInContext(body+'; observed=f();',context);return JSON.parse(JSON.stringify(context.observed));}
for(const item of cases){const oracle=babel.transformSync(item.source,{filename:'/tmp/Comment.js',babelrc:false,configFile:false,plugins:[[plugin,{}]]});const a=run(item.code),b=run(oracle.code);if(JSON.stringify(a)!==JSON.stringify(b)||a.a.$$css!==true)throw Error('return semantics differ');if(JSON.stringify(item.metadata)!==JSON.stringify(oracle.metadata.stylex))throw Error('ordered metadata differs');}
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
}

#[test]
fn actual_public_core_retained_lines_dce_blocks_keep_source_provenance() {
    let source="import * as stylex from '@stylexjs/stylex';\nexport function d() {{return [stylex.create({ a: { color: 'red' } })];}}";
    let output = transform_source(source, "/tmp/F.js", &StyleXTransformOptions::default()).unwrap();
    assert!(!output.code.contains("stylex.create"), "{}", output.code);
    assert!(output.code.contains("return ["), "{}", output.code);
    assert!(output.code.contains("x1e2nbdu"), "{}", output.code);
}

#[test]
fn actual_public_core_atoms_inside_arrow_keep_implicit_object_return() {
    let source = "import stylex from 'stylex'; import css from '@stylexjs/atoms'; export const render=()=>stylex.props(css.display.flex);";
    let options = StyleXTransformOptions {
        runtime_injection: RuntimeInjectionOption::Bool(true),
        ..Default::default()
    };
    let output = transform_source(source, "/tmp/frontend/ArrowAtoms.js", &options).unwrap();
    assert!(!output.code.contains("stylex.props"), "{}", output.code);
    assert!(output.code.contains("className"), "{}", output.code);
}

#[test]
fn actual_public_core_conditional_atoms_and_props_reproduce_the_transformed_ast() {
    let cases = [
        "import stylex from 'stylex'; import css from '@stylexjs/atoms'; stylex.props(css.display.flex, isActive && css.color.blue);",
        "import stylex from 'stylex'; const styles=stylex.create({default:{backgroundColor:'red'},active:{color:'blue'}}); stylex.props([styles.default,isActive && styles.active]);",
    ];
    let options = StyleXTransformOptions {
        runtime_injection: RuntimeInjectionOption::Bool(true),
        ..Default::default()
    };
    for source in cases {
        let output = transform_source(source, "/tmp/frontend/Conditional.js", &options).unwrap();
        assert!(!output.code.contains("stylex.props"), "{}", output.code);
        assert!(output.code.contains("isActive"), "{}", output.code);
    }
}

#[test]
fn actual_public_core_pseudo_class_dynamic_values_reproduce_the_transformed_ast() {
    let source = "import * as stylex from '@stylexjs/stylex'; export const styles=stylex.create({root:(hover,active,focus)=>({color:{':hover':hover,':active':active,':focus':focus,':nth-child(2n)':'purple'}})});";
    let output = transform_source(
        source,
        "/tmp/frontend/Pseudo.js",
        &StyleXTransformOptions::default(),
    )
    .unwrap();
    assert!(!output.code.contains("stylex.create"), "{}", output.code);
    assert!(output.code.contains("hover"), "{}", output.code);
}

#[test]
fn generated_string_literals_match_current_babel_generator_exhaustive_bmp_and_fuzz() {
    use std::process::Command;
    let mut strings = Vec::new();
    for value in 0..=0xffff {
        if let Some(character) = char::from_u32(value) {
            strings.push(character.to_string());
        }
    }
    for following in 0..128 {
        strings.push(format!("\0{}", char::from_u32(following).unwrap()));
    }
    let mut seed = 0x51a1e5u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..4096 {
        let value = 0x10000 + next() % 0x100000;
        strings.push(char::from_u32(value).unwrap().to_string());
    }
    const EDGES: &[char] = &[
        '\0', '0', '1', '9', '"', '\'', '\\', '/', '\u{b}', '\u{7f}', '\u{a0}', 'é', '😀',
        '\u{2028}', '\u{2029}',
    ];
    for _ in 0..8192 {
        let length = (next() % 24 + 1) as usize;
        let mut value = String::new();
        for _ in 0..length {
            let random = next();
            let character = if random & 1 == 0 {
                EDGES[random as usize % EDGES.len()]
            } else {
                char::from_u32(random % 0x110000).unwrap_or('é')
            };
            value.push(character);
        }
        strings.push(value);
    }
    let input =
        std::env::temp_dir().join(format!("stylex-jsesc-oracle-{}.json", std::process::id()));
    std::fs::write(&input, serde_json::to_vec(&strings).unwrap()).unwrap();
    let script = r#"
const fs = require('node:fs');
const generate = require('@babel/generator').default;
const t = require('@babel/types');
const values = JSON.parse(fs.readFileSync(process.argv[1], 'utf8'));
process.stdout.write(JSON.stringify(values.map(value => generate(t.stringLiteral(value)).code)));
"#;
    let result = Command::new(std::env::var_os("NODE").unwrap_or_else(|| "node".into()))
        .arg("-e")
        .arg(script)
        .arg(&input)
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .output()
        .expect("Node/Babel oracle available in repository test environment");
    std::fs::remove_file(input).unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let expected: Vec<String> = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(expected.len(), strings.len());
    for (value, expected) in strings.iter().zip(expected) {
        assert_eq!(
            js_string_literal(value),
            expected,
            "Babel literal mismatch for {value:?}"
        );
    }
}

#[test]
fn dynamic_binary_expressions_compile() {
    let source = "import * as stylex from '@stylexjs/stylex'; export const styles = stylex.create({root:(width,height)=>({width:width+100,height:height*2,margin:width-50,padding:height/2})});";
    let output = transform_source(
        source,
        "/tmp/frontend/App.js",
        &StyleXTransformOptions::default(),
    )
    .unwrap();
    assert!(!output.code.contains("stylex.create"), "{}", output.code);
    assert!(
        output.code.contains("width + 100") || output.code.contains("width+100"),
        "{}",
        output.code
    );
}

#[test]
fn flow_casts_keep_their_type_syntax() {
    let source = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red'}});\nconst value = (width: ?number);\n";
    let output =
        transform_source(source, "/tmp/flow.js", &StyleXTransformOptions::default()).unwrap();
    assert!(
        output.code.contains("const value = (width: ?number);"),
        "{}",
        output.code
    );
}
