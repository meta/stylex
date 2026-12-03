//! Regressions from the final review of the oxc core: rewrites the transform
//! makes must reach the output, Flow input must keep its statement
//! boundaries and reusable code, and an explicit source type must hold.

use serde_json::{json, Value};
use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

fn options(extra: Value) -> StyleXTransformOptions {
    let mut base = json!({"runtimeInjection": false});
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(base).unwrap()
}

/// The transform's code in the shipped (auto) verification mode and with the
/// output check forced: both must agree.
fn compile(source: &str, filename: &str, extra: Value) -> Result<String, String> {
    let auto = transform_source(source, filename, &options(extra.clone()))
        .map(|output| output.code)
        .map_err(|error| format!("{error:#}"));
    let mut forced_extra = extra;
    forced_extra
        .as_object_mut()
        .unwrap()
        .insert("__verifyOutput".into(), json!(true));
    let forced = transform_source(source, filename, &options(forced_extra))
        .map(|output| output.code)
        .map_err(|error| format!("{error:#}"));
    assert_eq!(auto, forced, "auto and forced verification disagree");
    auto
}

fn padded(source: &str) -> String {
    format!("/*{}*/\n{source}", "p".repeat(1100))
}

/// A decorator before `export` belongs to the exported class: the rewrite of
/// a StyleX call in it must be emitted, as Babel emits it.
#[test]
fn decorators_before_an_export_keep_their_rewrites() {
    let header =
        "import * as z from '@stylexjs/stylex';\nconst s = z.create({a: {color: 'red'}});\n";
    for export in ["export class C {}", "export default class C {}"] {
        for source in [
            format!("{header}@dec(z.props(s.a)) {export}\n"),
            padded(&format!("{header}@dec(z.props(s.a)) {export}\n")),
            format!("{header}@dec(z.props(s.a))\n@other {export}\nfoo();\n"),
        ] {
            let code = compile(&source, "/app/review.js", json!({})).unwrap();
            assert!(!code.contains("z.props"), "{code}");
            assert!(!code.contains("z.create"), "{code}");
            assert!(code.contains("className: \"x1e2nbdu\""), "{code}");
            assert!(code.contains(export), "{code}");
        }
    }
    // Statements the transform inserts go before the decorators, not between
    // them and `export`.
    for export in ["export class C {}", "export default class C {}"] {
        let source = format!("{header}@dec(z.props(s.a)) {export}\n");
        let code = compile(&source, "/app/review.js", json!({"runtimeInjection": true})).unwrap();
        let decorator = code.find("@dec(").expect(&code);
        let between = &code[decorator..code.find(export).expect(&code)];
        assert!(!between.contains("inject"), "{code}");
        assert!(code.contains("className: \"x1e2nbdu\""), "{code}");
        assert!(code.find("inject").expect(&code) < decorator, "{code}");
    }
}

/// A compact Flow enum followed by a statement on the same line, or by a
/// line that would continue an expression, keeps its statement boundary.
#[test]
fn compact_flow_enums_keep_statement_boundaries() {
    let header = "import * as stylex from '@stylexjs/stylex';\n";
    for body in [
        "enum E of number {A=1} touch();\n",
        "enum E of number {A=1}\n[1].forEach(touch);\n",
        "enum E of number {A=1}\n(touch)();\n",
        "enum E {A} touch();\n",
        "enum E {} touch();\n",
        "enum E{} touch();\n",
        "enum E{}\n[1].forEach(touch);\n",
        "enum E of number {A=1}touch();\n",
        "export enum E of number {A=1} touch();\n",
        // Erased declarations between the enum and a continuing statement.
        "enum E of number {A=1}\ntype T=number;\n/x/.test(x);\n",
        "enum E of number {A=1}\nexport type T=number;\n/x/.test(x);\n",
        "enum E of number {A=1}\ndeclare var v: number;\n[1].forEach(touch);\n",
        "enum E of number {A=1}\ntype T=number;\ntype U=string;\n(touch)();\n",
        "enum E{}\ntype T=number;\n`t`;\n",
    ] {
        let source = format!("{header}{body}");
        let code = compile(&source, "/app/review.js", json!({}))
            .unwrap_or_else(|error| panic!("{body:?}: {error}"));
        assert_eq!(code, source, "{body:?}");
        let with_create =
            format!("{header}{body}export const s = stylex.create({{a: {{color: 'red'}}}});\n");
        let code = compile(&with_create, "/app/review.js", json!({}))
            .unwrap_or_else(|error| panic!("{body:?}: {error}"));
        assert!(code.contains(body.trim_end()), "{body:?}: {code}");
        assert!(code.contains("x1e2nbdu"), "{body:?}: {code}");
    }
}

/// An unchanged callback with Flow-only syntax next to the rewritten `sx`
/// property is copied as written rather than refused.
#[test]
fn flow_syntax_in_reused_siblings_does_not_refuse_the_rewrite() {
    let source = "/* @flow */
import * as stylex from '@stylexjs/stylex';
import {jsx as _jsx} from 'react/jsx-runtime';
const s=stylex.create({a:{color:'red'}});
export const C=()=>_jsx('div',{sx:s.a,onClick:()=>{
  type T=number;
  const n:T=1;
  use(n);
}});
";
    for extra in [
        json!({"sxPropName": "sx"}),
        json!({"sxPropName": "sx", "dev": true}),
        json!({"sxPropName": "sx", "runtimeInjection": true}),
    ] {
        let code = compile(source, "/app/review.js", extra.clone())
            .unwrap_or_else(|error| panic!("{extra}: {error}"));
        assert!(
            code.contains("()=>{\n  type T=number;\n  const n:T=1;\n  use(n);\n}"),
            "{extra}: {code}"
        );
        assert!(!code.contains("sx:s.a"), "{extra}: {code}");
    }
    // A rewrite that does reprint the Flow syntax is still refused.
    let lost = "/* @flow */
import * as stylex from '@stylexjs/stylex';
const s=stylex.create({a:{color:'red'}});
export const p=stylex.props(s.a, (()=>{type T=number; return null;})());
";
    match compile(lost, "/app/review.js", json!({})) {
        Ok(code) => assert!(code.contains("type T=number;"), "{code}"),
        Err(error) => assert!(error.contains("Flow syntax it cannot reproduce"), "{error}"),
    }
    // A rewritten object whose printed part holds a type cast loses it: refused.
    let cast = "/* @flow */
import * as stylex from '@stylexjs/stylex';
import {jsx as _jsx} from 'react/jsx-runtime';
const s=stylex.create({a:{color:'red'}});
export const C=()=>_jsx('div',{sx:s.a,[(k: string)]:1});
";
    match compile(cast, "/app/review.js", json!({"sxPropName": "sx"})) {
        Ok(code) => assert!(code.contains("(k: string)"), "{code}"),
        Err(error) => assert!(error.contains("Flow syntax it cannot reproduce"), "{error}"),
    }
}

/// `__sourceType: 'script'` holds for TypeScript too: a module declaration is
/// an error, as in Babel and in JavaScript files.
#[test]
fn an_explicit_script_rejects_module_syntax_in_typescript() {
    for (filename, source) in [
        // Each holds a needle of the pre-parse gate, so it is parsed.
        ("/app/review.ts", "export const v=stylex;"),
        ("/app/review.tsx", "export const v=stylex;"),
        ("/app/review.tsx", "export const v=<div sx={a}/>;"),
        ("/app/review.ts", "import x from '@stylexjs/stylex';\nx;"),
        ("/app/review.mts", "export {}; stylex;"),
        ("/app/review.js", "export const v=stylex;"),
        ("/app/review.ts", "import x=require('a');\nstylex;"),
        ("/app/review.tsx", "import x=require('a');\nstylex;"),
        ("/app/review.ts", "import x=N.y;\nstylex;"),
        ("/app/review.tsx", "import x=N.y;\nstylex;"),
        ("/app/review.ts", "namespace N { export const x=stylex; }"),
        ("/app/review.ts", "namespace A.B { export const x=stylex; }"),
        (
            "/app/review.ts",
            "declare module 'm' { export const x: typeof stylex; }",
        ),
        (
            "/app/review.ts",
            "namespace N { import x=require('a'); stylex; }",
        ),
    ] {
        let result = compile(
            source,
            filename,
            json!({"__sourceType": "script", "sxPropName": "sx"}),
        );
        let error = result.expect_err(&format!("{filename}: {source}"));
        assert!(
            error.contains("Cannot use") && error.contains("outside a module"),
            "{filename}: {error}"
        );
    }
    // Script TypeScript without module syntax still compiles.
    let code = compile(
        "const v: number = stylex;",
        "/app/review.ts",
        json!({"__sourceType": "script"}),
    )
    .unwrap();
    assert_eq!(code, "const v: number = stylex;");
    // A namespace without exports or imports is not module syntax.
    let namespace = "namespace N { const y = stylex; }";
    let code = compile(
        namespace,
        "/app/review.ts",
        json!({"__sourceType": "script"}),
    )
    .unwrap();
    assert_eq!(code, namespace);
}

/// An authored Flow `typeof` specifier keeps its keyword when the compiler
/// adds a specifier to its import, as Babel keeps it.
#[test]
fn flow_typeof_specifiers_survive_an_augmented_import() {
    let source = "import inject, {typeof Foo} from '@stylexjs/stylex/lib/stylex-inject';
import * as stylex from '@stylexjs/stylex';
export const s = stylex.create({a:{color:'red'}});
";
    let code = compile(source, "/app/review.js", json!({"runtimeInjection": true})).unwrap();
    assert!(
        code.contains("{ typeof Foo, default as _inject }"),
        "{code}"
    );
    for spelled in [
        "typeof /*c*/ Foo",
        "typeof // c\n Foo",
        "typeof /*a*/ /*b*/ Foo as Bar",
        "typeof //c \n Foo",
        "typeof //c\t\r\n Foo",
        "typeof // a \n // b \n Foo",
        "typeof\u{feff}Foo",
        "typeof /*a*/\u{feff}Foo as Bar",
    ] {
        let commented = source.replace("typeof Foo", spelled);
        let code = compile(
            &commented,
            "/app/review.js",
            json!({"runtimeInjection": true}),
        )
        .unwrap();
        assert!(code.contains("{ typeof "), "{spelled}: {code}");
        assert!(!code.contains("type Foo"), "{spelled}: {code}");
    }
    let typed = source.replace("typeof Foo", "type Foo");
    let code = compile(&typed, "/app/review.js", json!({"runtimeInjection": true})).unwrap();
    assert!(code.contains("{ type Foo, default as _inject }"), "{code}");
}

/// The decoded segments of a Source Map v3 `mappings` string, as
/// `(generated line, generated column, original line, original column)`.
fn decode_mappings(mappings: &str) -> Vec<(i64, i64, i64, i64)> {
    const BASE64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut source_line, mut source_column) = (0i64, 0i64);
    for (line, text) in mappings.split(';').enumerate() {
        let mut column = 0i64;
        for segment in text.split(',').filter(|segment| !segment.is_empty()) {
            let mut values = Vec::new();
            let (mut value, mut shift) = (0i64, 0);
            for byte in segment.bytes() {
                let digit = BASE64.iter().position(|b| *b == byte).unwrap() as i64;
                value |= (digit & 31) << shift;
                shift += 5;
                if digit & 32 == 0 {
                    values.push(if value & 1 == 1 {
                        -(value >> 1)
                    } else {
                        value >> 1
                    });
                    value = 0;
                    shift = 0;
                }
            }
            column += values[0];
            source_line += values[2];
            source_column += values[3];
            out.push((line as i64, column, source_line, source_column));
        }
    }
    out
}

/// Text kept from the input keeps its line terminators (CR, U+2028, U+2029
/// too): the map counts generated lines by them, as it counts original ones.
#[test]
fn source_maps_count_every_kept_line_terminator() {
    for separator in ["\n", "\r\n", "\r", "\u{2028}", "\u{2029}"] {
        let source = [
            "import * as stylex from '@stylexjs/stylex';",
            "export const s=stylex.create({a:{color:'red'}});",
            "export const x=1;",
        ]
        .join(separator);
        let output = transform_source(
            &source,
            "/app/review.js",
            &options(json!({"sourceMaps": true})),
        )
        .unwrap();
        let map = output.source_map.expect("a map");
        let segments = decode_mappings(map["mappings"].as_str().unwrap());
        // The generated line of the kept `export const x=1;`.
        let kept = output.code.find("export const x").unwrap();
        let before = &output.code[..kept];
        let line = before
            .chars()
            .filter(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
            .count()
            - before.matches("\r\n").count();
        let at = segments
            .iter()
            .find(|segment| segment.0 == line as i64 && segment.1 == 0)
            .unwrap_or_else(|| panic!("{separator:?}: no segment at line {line}: {segments:?}"));
        assert_eq!((at.2, at.3), (2, 0), "{separator:?}");
    }
}

/// Flow syntax in an unchanged method or accessor next to a rewritten `sx`
/// property is copied as written. Only text the printer really copied
/// counts as kept.
#[test]
fn flow_syntax_in_reused_methods_is_kept() {
    for (header, body) in [
        ("onClick()", "enum E of symbol {A}\n  return E.A;"),
        (
            "async onClick()",
            "type T=number;\n  const x:T=1;\n  return x;",
        ),
        ("*onClick()", "type T=number;\n  const x:T=1;\n  yield x;"),
        ("get onClick()", "enum E of symbol {A}\n  return E.A;"),
        (
            "set onClick(v)",
            "type T=number;\n  const x:T=v;\n  use(x);",
        ),
        ("onClick()", "match(x){1=>{touch();}_=>{}}"),
        // Generic headers: the type parameters come before the copied text.
        ("m<T>(v:T):T", "return v;"),
        ("async m<T>(v:T):Promise<T>", "return v;"),
        ("*m<T: string = 'a', U = number>(v:T)", "yield v;"),
        ("['m']<T>(v:T)", "type U=T;\n  const x:U=v;\n  return x;"),
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';
import {{jsx as _jsx}} from 'react/jsx-runtime';
const s=z.create({{a:{{color:'red'}}}});
export const C=()=>_jsx('div',{{sx:s.a,{header}{{
  {body}
}}}});
"
        );
        match compile(&source, "/app/review.js", json!({"sxPropName": "sx"})) {
            Ok(code) => {
                for line in body.lines() {
                    assert!(code.contains(line.trim()), "{header}: {code}");
                }
                if let Some(at) = header.find('<') {
                    let generics = &header[at..=header.find('>').unwrap()];
                    assert!(code.contains(generics), "{header}: {code}");
                }
                assert!(!code.contains("sx:s.a"), "{header}: {code}");
            }
            Err(error) => panic!("{header}: {error}"),
        }
    }
}

/// A decorator on a private method of a class the emitter reprints stays,
/// as Babel keeps it.
#[test]
fn private_method_decorators_survive_a_reprint() {
    for member in [
        "@dec #m(){}",
        "@dec static #m(){}",
        "@dec @other #m(){}",
        "@dec async #m(){}",
        "@dec get #g(){ return 1; }",
        "@dec #m(){ return z.props(s.a); }",
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
import {{jsx as _jsx}} from 'react/jsx-runtime';
export const C=()=>_jsx('div',{{
  sx:s.a,
  c:class {{
    {member}
    x=z.props(s.a);
  }}
}});
"
        );
        let code = compile(&source, "/app/review.ts", json!({"sxPropName": "sx"}))
            .unwrap_or_else(|error| panic!("{member}: {error}"));
        // A copied decorator expression may keep parentheses: `@(dec)`.
        let has =
            |name: &str| code.contains(&format!("@{name}")) || code.contains(&format!("@({name})"));
        assert!(has("dec"), "{member}: {code}");
        if member.contains("@other") {
            assert!(has("other"), "{member}: {code}");
        }
        assert!(!code.contains("z.props"), "{member}: {code}");
    }
}

/// A decorator whose expression is not a plain name, member chain or call of
/// one keeps its parentheses when its class is reprinted.
#[test]
fn reprinted_decorators_keep_needed_parentheses() {
    for (member, expect) in [
        // A copied operand may keep its own parentheses too: `@((k ? a : b))`.
        ("@(k ? a : b) m(){}", "(k ? a : b)"),
        ("@(k ? z.props(s.a) : null) #m(){}", "#m()"),
        ("@(f(z.props(s.a)).g) m(){}", ").g)"),
        ("@(a + b) m(){}", "(a + b)"),
        ("@a.b.c m(){}", "a.b.c"),
        ("@a.b(z.props(s.a)) m(){}", "a.b"),
        ("@(x=>x) #m(){}", "x=>x"),
        ("@(function(){}) m(){}", "function(){}"),
        ("@(z.props(s.a)) #m(){}", "@({"),
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
import {{jsx as _jsx}} from 'react/jsx-runtime';
export const C=()=>_jsx('div',{{sx:s.a,c:class {{
  {member}
  x=z.props(s.a);
}}}});
"
        );
        let code = compile(&source, "/app/review.ts", json!({"sxPropName": "sx"}))
            .unwrap_or_else(|error| panic!("{member}: {error}"));
        assert!(code.contains(expect), "{member}: {code}");
        assert!(!code.contains("z.props"), "{member}: {code}");
        if member.starts_with("@(") {
            assert!(code.contains("@("), "{member}: {code}");
        }
    }
}

/// A typed rest parameter in a reprinted Flow function keeps one `...` and
/// one annotation.
#[test]
fn reprinted_flow_rest_parameters_keep_one_annotation() {
    for (filename, header) in [("/app/review.js", "// @flow\n"), ("/app/review.ts", "")] {
        for member in [
            "c:class X { m(...rest: Array<number>): void {} x=z.props(s.a); }",
            "c:class X { m(a: number, ...rest: Array<number>) { return z.props(s.a); } }",
            "f:function(...rest: Array<number>) { return z.props(s.a); }",
            "g:(...rest: Array<number>) => z.props(s.a)",
            "h(...rest: Array<number>) { return z.props(s.a); }",
        ] {
            let source = format!(
                "{header}import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
import {{jsx as _jsx}} from 'react/jsx-runtime';
export const C=()=>_jsx('div',{{sx:s.a,{member}}});
"
            );
            let code = compile(&source, filename, json!({"sxPropName": "sx"}))
                .unwrap_or_else(|error| panic!("{filename} {member}: {error}"));
            let line = code.lines().find(|line| line.contains("rest")).unwrap();
            assert_eq!(
                line.matches("...").count(),
                1,
                "{filename} {member}: {code}"
            );
            assert_eq!(
                line.matches("Array<number>").count(),
                1,
                "{filename} {member}: {code}"
            );
        }
    }
}

/// A reprinted anonymous class keeps its type parameters.
#[test]
fn reprinted_anonymous_classes_keep_type_parameters() {
    for (class, expect) in [
        ("class<T> { v:T; x=z.props(s.a); }", "class<T>"),
        (
            "class<T: string> { v:T; x=z.props(s.a); }",
            "class<T: string>",
        ),
        (
            "class<T = number> { v:T; x=z.props(s.a); }",
            "class<T = number>",
        ),
    ] {
        for (filename, header) in [("/app/review.ts", ""), ("/app/review.js", "// @flow\n")] {
            if filename.ends_with(".ts") && class.contains(": string") {
                continue;
            }
            let source = format!(
                "{header}import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
import {{jsx as _jsx}} from 'react/jsx-runtime';
export const C=()=>_jsx('div',{{sx:s.a,c:{class}}});
"
            );
            match compile(&source, filename, json!({"sxPropName": "sx"})) {
                Ok(code) => assert!(code.contains(expect), "{filename} {class}: {code}"),
                Err(error) => panic!("{filename} {class}: {error}"),
            }
        }
    }
}

/// A reprinted expression statement that starts with `{`, `function` or
/// `class` is grouped, so it stays an expression.
#[test]
fn reprinted_object_statements_stay_expressions() {
    for (body, dev) in [
        ("static { if(ok){z.props(s.a)} }", true),
        ("static { if(ok){z.props(s.a)} }", false),
        ("static { try { z.props(s.a) } finally {} }", true),
        ("static { if(ok){z.props(s.a).className} }", false),
        ("m(){<const>z.props(s.a);}", false),
        ("m(){<const>z.props(s.a).className;}", true),
        ("m(){z.props(s.a)<any>;}", false),
        ("m(){z.props(s.a).k<string>;}", true),
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
import {{jsx as _jsx}} from 'react/jsx-runtime';
export const C=()=>_jsx('div',{{sx:s.a,c:class {{ {body} }}}});
"
        );
        let code = compile(
            &source,
            "/app/review.ts",
            json!({"sxPropName": "sx", "dev": dev}),
        )
        .unwrap_or_else(|error| panic!("{body} dev={dev}: {error}"));
        assert!(
            code.contains("({") || code.contains("<const>{"),
            "{body} dev={dev}: {code}"
        );
    }
}

/// A computed `__proto__` key sets the prototype, as Babel's evaluation
/// assigns it, rather than adding a style.
#[test]
fn computed_proto_keys_evaluate_like_babel() {
    for key in [
        "['__proto__']",
        "[\"__proto__\"]",
        "[`__proto__`]",
        "__proto__",
        "'__proto__'",
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{{key}:'red'}}}});
export const out=z.props(s.a);
"
        );
        let output = transform_source(&source, "/app/proto.js", &options(json!({})))
            .unwrap_or_else(|error| panic!("{key}: {error:#}"));
        assert!(
            output.metadata_stylex.is_empty(),
            "{key}: {:?}",
            output.code
        );
        assert!(
            output.code.contains("out=({})") || output.code.contains("out = {}"),
            "{key}: {}",
            output.code
        );
    }
}

/// A changed Flow callback keeps the unchanged local declarations the front
/// end blanked: the printer copies them back between the statements.
#[test]
fn changed_flow_callbacks_keep_local_declarations() {
    for member in [
        "m(){type T=number; return z.props(s.a)}",
        "get g(){ type T=number; const x:T=1; return z.props(s.a) }",
        "set g(v){ type T=number; use(z.props(s.a)); }",
        "f: function(){ type T=number; return z.props(s.a) }",
        "k: () => { type T=number; return z.props(s.a) }",
        "c: class { m(){ type T=number; return z.props(s.a) } }",
        "m(){ if (c) { type T=number; return z.props(s.a) } return null; }",
        "m(){ return z.props(s.a); type T=number; }",
        "m(){ type A=1; /* c */ type B=2; return z.props(s.a) }",
        "m(){ a()\n type T = number\n (b)(); return z.props(s.a) }",
        "m(){type T=number; \"x\"; return z.props(s.a);}",
        "m(){opaque type T=number; \"x\"; \"y\"; return z.props(s.a);}",
        "m(){try{type T=number; return z.props(s.a);}finally{}}",
        "m(){try{ f(); }catch(e){type T=number; return z.props(s.a);}}",
        "m(){try{ f(); }finally{type T=number; g(z.props(s.a));}}",
        "m(x){switch(x){case 1: type T=number; return z.props(s.a); default: return null;}}",
        "m(x){switch(x){default: f(); type T=number; return z.props(s.a);}}",
        "m(){switch(x){default:return z.props(s.a); type T=number;}}",
        "m(x){switch(x){case 1: return z.props(s.a); type T=number; case 2: return null;}}",
        "m(){try {type T=number;}finally{use(z.props(s.a));}}",
        "m(x){switch(x){case 1: type T=number; case 2:return z.props(s.a);}}",
        "m(x){switch(x){case 1 /* : hi */ :type T=number; return z.props(s.a);}}",
        "c: class { static {type T=number; use(z.props(s.a));} }",
        "c: class { static {use(z.props(s.a)); type T=number;} }",
    ] {
        let source = format!(
            "// @flow
import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
import {{jsx as _jsx}} from 'react/jsx-runtime';
export const C=()=>_jsx('div',{{sx:s.a,{member}}});
"
        );
        let code = compile(&source, "/app/review.js", json!({"sxPropName": "sx"}))
            .unwrap_or_else(|error| panic!("{member}: {error}"));
        for declaration in [
            "type T=number;",
            "type T = number",
            "type A=1;",
            "type B=2;",
            "opaque type T=number;",
        ] {
            if member.contains(declaration) {
                assert!(code.contains(declaration), "{member}: {code}");
            }
        }
        assert!(!code.contains("z.props"), "{member}: {code}");
        assert_eq!(
            code.matches("/* c */").count(),
            member.matches("/* c */").count(),
            "{member}: {code}"
        );
    }
}

/// A Flow type that reads a style object with `typeof` keeps its declaration,
/// as Babel counts that reference.
#[test]
fn flow_typeof_references_keep_their_declarations() {
    for body in [
        "type T=typeof s;\n",
        "export type T=typeof s;\n",
        "type K=$Keys<typeof s>;\n",
        "interface I { p: typeof s }\n",
        "declare var v: typeof s.a;\n",
        "function f(x: typeof s) { return x; }\n",
        "type T=typeof \\u0073;\n",
        "type T=typeof \\u{73}.a;\n",
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
{body}export const p=z.props(s.a);
"
        );
        let code = compile(&source, "/app/review.js", json!({"sxPropName": false}))
            .unwrap_or_else(|error| panic!("{body}: {error}"));
        assert!(code.contains("const s="), "{body}: {code}");
        assert!(code.contains(body.trim_end()), "{body}: {code}");
    }
    // Without the type reference the unused declaration still goes.
    let code = compile(
        "import * as z from '@stylexjs/stylex';
const s=z.create({a:{color:'red'}});
type T=typeof other;
export const p=z.props(s.a);
",
        "/app/review.js",
        json!({"sxPropName": false}),
    )
    .unwrap();
    assert!(!code.contains("const s="), "{code}");
}

/// `__proto__` assignments follow Babel's ordered evaluation: the setter
/// takes objects and null, ignores primitives, and after a null prototype the
/// key is an own property.
#[test]
fn proto_assignments_follow_babel() {
    for (color, expected) in [
        (
            "Object.keys({__proto__:null,['__proto__']:0}).length?'red':'blue'",
            "red",
        ),
        (
            "Object.keys({['__proto__']:null,__proto__:0}).length?'red':'blue'",
            "red",
        ),
        (
            "String({['__proto__']:void 0})==='[object Object]'?'red':'blue'",
            "red",
        ),
        (
            "({['__proto__']:void 0}).hasOwnProperty('x')?'blue':'red'",
            "red",
        ),
        (
            "({__proto__:'x'}).hasOwnProperty('__proto__')?'blue':'red'",
            "red",
        ),
        (
            "Object.keys({['__proto__']:{__proto__:null},['__proto__']:null,x:1}).length===1?'red':'blue'",
            "blue",
        ),
        ("String({['__proto__']:{},x:1})==='[object Object]'?'red':'blue'", "red"),
        ("Object.keys({['__proto__']:{},x:1}).length===1?'red':'blue'", "red"),
        ("({['__proto__']:{x:1},y:2}).hasOwnProperty('y')?'red':'blue'", "red"),
        ("Object.hasOwn({['__proto__']:{x:1},y:2},'x')?'blue':'red'", "red"),
        ("String({['__proto__']:{valueOf:0},x:1})==='[object Object]'?'red':'blue'", "red"),
        ("({['__proto__']:{x:1}}).x===1?'red':'blue'", "red"),
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:{color}}}}});
export const out=z.props(s.a);
"
        );
        let output = transform_source(&source, "/app/proto.js", &options(json!({})))
            .unwrap_or_else(|error| panic!("{color}: {error:#}"));
        let css = serde_json::to_string(&output.metadata_stylex).unwrap();
        assert!(css.contains(&format!("color:{expected}")), "{color}: {css}");
    }
    // A spread assigns its own entries through the setter too.
    let source = "import * as z from '@stylexjs/stylex';
const s=z.create({a:{color:Object.keys({...{__proto__:null,['__proto__']:0}}).length?'red':'blue'}});
export const out=z.props(s.a);
";
    let output = transform_source(source, "/app/proto.js", &options(json!({}))).unwrap();
    let css = serde_json::to_string(&output.metadata_stylex).unwrap();
    assert!(css.contains("color:blue"), "{css}");
    // A shorthand assigns too.
    let source = "import * as z from '@stylexjs/stylex';
const __proto__='red';
const s=z.create({a:{color:({__proto__}).hasOwnProperty('__proto__')?'red':'blue'}});
export const out=z.props(s.a);
";
    let output = transform_source(source, "/app/proto.js", &options(json!({}))).unwrap();
    let css = serde_json::to_string(&output.metadata_stylex).unwrap();
    assert!(css.contains("color:blue"), "{css}");
    // Object.keys on an object with a custom prototype keeps its own keys, or refuses.
    let source = "import * as z from '@stylexjs/stylex';
const s=z.create({a:{color:Object.keys({['__proto__']:{},x:1}).length===1?'red':'blue'}});
export const out=z.props(s.a);
";
    match transform_source(source, "/app/proto.js", &options(json!({}))) {
        Ok(output) => {
            let css = serde_json::to_string(&output.metadata_stylex).unwrap();
            assert!(css.contains("color:red"), "{css}");
        }
        Err(error) => assert!(!format!("{error:#}").is_empty()),
    }
}

/// A changed Flow callback with a `this` parameter keeps it.
#[test]
fn changed_flow_callbacks_keep_this_parameters() {
    for member in [
        "m:function(this: any){return z.props(s.a);}",
        "m(this: {x: number}, a: number){return z.props(s.a);}",
        "m:function(this /* c */ : any, ...r){return z.props(s.a);}",
        "m(/*c*/this:any){return z.props(s.a);}",
        "m(\u{feff}this:any){return z.props(s.a);}",
        "m(\u{2028}this:any, a){return z.props(s.a);}",
    ] {
        let source = format!(
            "// @flow
import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
import {{jsx as _jsx}} from 'react/jsx-runtime';
export const C=()=>_jsx('div',{{sx:s.a,{member}}});
"
        );
        let code = compile(&source, "/app/review.js", json!({"sxPropName": "sx"}))
            .unwrap_or_else(|error| panic!("{member}: {error}"));
        assert!(code.contains("this"), "{member}: {code}");
        assert!(!code.contains("z.props"), "{member}: {code}");
    }
}

/// A changed nested Flow hook is reprinted as the function Babel prints.
#[test]
fn changed_nested_flow_hooks_reprint_as_functions() {
    for member in [
        "m(){hook useV<T>(x:T):mixed{return z.props(s.a);}return useV;}",
        "m(){hook useV(){return z.props(s.a);}return useV;}",
    ] {
        let source = format!(
            "// @flow
import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
import {{jsx as _jsx}} from 'react/jsx-runtime';
export const C=()=>_jsx('div',{{sx:s.a,{member}}});
"
        );
        let code = compile(&source, "/app/review.js", json!({"sxPropName": "sx"}))
            .unwrap_or_else(|error| panic!("{member}: {error}"));
        assert!(code.contains("function useV"), "{member}: {code}");
        assert!(!code.contains("z.props"), "{member}: {code}");
    }
}

/// A reprinted typed concise arrow body that starts with an object is grouped.
#[test]
fn reprinted_typed_arrow_bodies_stay_expressions() {
    for body in [
        "()=>z.props(s.a) as any",
        "()=>z.props(s.a) satisfies object",
        "()=>z.props(s.a)!",
        "async ()=>z.props(s.a).className as string",
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
export const p=<div sx={{s.a}} f={{{body}}}/>;
"
        );
        let code = compile(&source, "/app/review.tsx", json!({"sxPropName": "sx"}))
            .unwrap_or_else(|error| panic!("{body}: {error}"));
        assert!(code.contains("=>({"), "{body}: {code}");
    }
}

/// A reprinted private method keeps `?` and `override`.
#[test]
fn reprinted_private_methods_keep_their_modifiers() {
    for (class, expect) in [
        ("class {#m?(){} p=z.props(s.a);}", "#m?()"),
        ("class {static async #m?(){} p=z.props(s.a);}", "#m?()"),
        (
            "class extends B {override #m(){return z.props(s.a);}}",
            "override #m",
        ),
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';
const s=z.create({{a:{{color:'red'}}}});
export const p=<div sx={{s.a}} c={{{class}}}/>;
"
        );
        let code = compile(&source, "/app/review.tsx", json!({"sxPropName": "sx"}))
            .unwrap_or_else(|error| panic!("{class}: {error}"));
        assert!(code.contains(expect), "{class}: {code}");
    }
}

/// Shapes the last review found: TypeScript comparisons that could read as
/// type arguments, nested Flow `this` parameters, declared Flow fields,
/// exponentiation, and generic calls through an instantiation.
#[test]
fn round_seven_shapes_compile_as_babel_reads_them() {
    let pre = "import * as z from '@stylexjs/stylex';\nconst s=z.create({a:{color:'red'}});\n";
    // A `<` comparison followed by `>` is grouped, never a generic call.
    let code = compile(
        &format!("{pre}export const p=<div sx={{s.a}} c={{()=>z.props(s.a) <any> + x}}/>;\n"),
        "/app/review.tsx",
        json!({"sxPropName": "sx"}),
    )
    .unwrap();
    assert!(code.contains(") > "), "{code}");
    // Nested defaults with `this` parameters.
    let code = compile(
        &format!(
            "// @flow\n{pre}export const p=<div sx={{s.a}} c={{function(this:any,x=function(this:any){{return z.props(s.a);}}){{return x;}}}}/>;\n"
        ),
        "/app/review.js",
        json!({"sxPropName": "sx"}),
    )
    .unwrap();
    assert!(!code.contains("z.props"), "{code}");
    // Declared Flow fields in a regenerated class.
    for class in [
        "class {declare x:number;p=z.props(s.a);}",
        "class {p=z.props(s.a); declare static y: string;}",
    ] {
        let code = compile(
            &format!("// @flow\n{pre}export const p=<div sx={{s.a}} c={{{class}}}/>;\n"),
            "/app/review.js",
            json!({"sxPropName": "sx"}),
        )
        .unwrap_or_else(|error| panic!("{class}: {error}"));
        assert!(code.contains("declare"), "{class}: {code}");
    }
    // A generic call through a parenthesized instantiation passes the check.
    compile(
        &format!(
            "{pre}function f<T>(x:T):T{{return x;}}\nexport const p=(f<any>)(z.props(s.a));\n"
        ),
        "/app/review.ts",
        json!({"sxPropName": false}),
    )
    .unwrap();
    // Exponentiation: Node's NaN rule, and no result Node may round differently.
    let output = transform_source(
        &format!("{pre}const t=z.create({{a:{{content:String(1 ** NaN)}}}});\nexport const out=z.props(t.a);\n"),
        "/app/pow.js",
        &options(json!({})),
    )
    .unwrap();
    let css = serde_json::to_string(&output.metadata_stylex).unwrap();
    assert!(css.contains("content:\\\"NaN\\\""), "{css}");
    let source = format!(
        "{pre}const t=z.create({{a:{{color:(9007199254740992 ** 1.5) === 8.548396450010091e23?'red':'blue'}}}});\nexport const out=z.props(t.a);\n"
    );
    if let Ok(output) = transform_source(&source, "/app/pow.js", &options(json!({}))) {
        let css = serde_json::to_string(&output.metadata_stylex).unwrap();
        assert!(!css.contains("color:blue"), "{css}");
    }
}

/// Shapes the eighth review found.
#[test]
fn round_eight_shapes() {
    // A Flow match keeps its authored patterns: only the matched argument and
    // the case bodies are planned, never the surrogate case arrows.
    let code = compile(
        "import * as z from '@stylexjs/stylex';\nexport const p=<div sx={[]} c={match(x){[const y]=>z.props()}}/>;\n",
        "/app/review.js",
        json!({"sxPropName": "sx"}),
    )
    .unwrap();
    assert!(code.contains("match(x){[const y]=>"), "{code}");
    // Own methods win over the intrinsic own-property answer.
    let color = |expr: &str| {
        let source = format!(
            "import * as z from '@stylexjs/stylex';\nconst s=z.create({{a:{{color:{expr}?'red':'blue'}}}});\nexport const out=z.props(s.a);\n"
        );
        let output = transform_source(&source, "/app/review.js", &options(json!({})))
            .unwrap_or_else(|error| panic!("{expr}: {error:#}"));
        serde_json::to_string(&output.metadata_stylex).unwrap()
    };
    assert!(
        color("({['__proto__']:{x:1},y:2,hasOwnProperty:()=>false}).hasOwnProperty('y')")
            .contains("color:blue")
    );
    assert!(color("4 ** 1.5 === 8").contains("color:red"));
    // Engines' pows round this one differently: it refuses, never guessing.
    for expr in [
        "10 ** 13.375 === 23713737056616.55",
        "Math.pow(10, 13.375) === 23713737056616.55",
    ] {
        let source = format!(
            "import * as z from '@stylexjs/stylex';\nconst s=z.create({{a:{{color:{expr}?'red':'blue'}}}});\nexport const out=z.props(s.a);\n"
        );
        assert!(
            transform_source(&source, "/app/review.js", &options(json!({}))).is_err(),
            "{expr}"
        );
    }
    assert!(color("Math.pow(4, 1.5) === 8").contains("color:red"));
    assert!(color("({['__proto__']:[],y:2}).hasOwnProperty('y')").contains("color:red"));
    assert!(
        color("({['__proto__']:{['__proto__']:{x:1}},y:2}).hasOwnProperty('y')")
            .contains("color:red")
    );
    // Flow class members and heritage beside a regenerated field.
    for class in [
        "class {;declare x:number;p=z.props();}",
        "class {declare x:number;;p=z.props();}",
        "class extends B<T>{p=z.props();}",
    ] {
        let code = compile(
            &format!("import * as z from '@stylexjs/stylex';\nexport const p=<div sx={{[]}} c={{{class}}}/>;\n"),
            "/app/review.js",
            json!({"sxPropName": "sx"}),
        )
        .unwrap_or_else(|error| panic!("{class}: {error}"));
        assert!(!code.contains("z.props"), "{class}: {code}");
    }
    // A commented callback whose changed statement the body planner lacks.
    compile(
        "import * as z from '@stylexjs/stylex';\nexport const p=<div sx={[]} c={function(){/*c*/if(x)return z.props();}}/>;\n",
        "/app/review.js",
        json!({"sxPropName": "sx"}),
    )
    .unwrap();
    // An escaped type import beside an unrelated typeof import.
    compile(
        "import {type \\u0066oo as a} from '@stylexjs/stylex/lib/stylex-inject';\nimport {typeof foo as b} from 'other';\nimport * as z from '@stylexjs/stylex';\nconst s=z.create({a:{color:'red'}});\nexport {s};\n",
        "/app/review.js",
        json!({"sxPropName": false, "runtimeInjection": true}),
    )
    .unwrap();
    // A sequence in a TSX attribute, as Babel's grammar reads it.
    compile(
        "import * as z from '@stylexjs/stylex';\nexport const p=<div sx={[]} c={0,z.props()}/>;\n",
        "/app/review.tsx",
        json!({"sxPropName": "sx"}),
    )
    .unwrap();
}

/// A default-exported Flow enum compiles and stays as written.
#[test]
fn default_exported_flow_enums_compile() {
    for (enum_, file) in [
        ("export default enum E{A}", "/app/e.js"),
        (
            "export default enum E of string {A = 'a', B = 'b'}",
            "/app/e.js",
        ),
        ("export default enum E {}", "/app/e.js"),
        (
            "export default /* c */ enum Tab {\n  A,\n  B,\n}",
            "/app/e.js",
        ),
    ] {
        let source = format!(
            "// @flow\nimport * as z from '@stylexjs/stylex';\n{enum_}\nconst s=z.create({{a:{{color:'red'}}}});\nexport const p=z.props(s.a);\n"
        );
        let code = compile(&source, file, json!({"sxPropName": false}))
            .unwrap_or_else(|error| panic!("{enum_}: {error}"));
        assert!(code.contains(enum_), "{enum_}: {code}");
        assert!(!code.contains("z.create"), "{enum_}: {code}");
    }
}

/// `component` before a line break is an identifier for Hermes and Babel, so
/// such input refuses instead of compiling as a declaration.
#[test]
fn component_and_hook_keywords_before_a_line_break_read_as_hermes_does() {
    let source = |body: &str| {
        format!(
            "// @flow\nimport * as z from '@stylexjs/stylex';\nconst s=z.create({{a:{{color:'red'}}}});\n{body}\nexport const done=1;\n"
        )
    };
    let result = compile(
        &source("component\nC(s)\n{z.props(s.a);}"),
        "/app/review.js",
        json!({"sxPropName": false}),
    );
    assert!(result.is_err(), "{result:?}");
    // Flow's parser reads a `hook` before a line break as Hermes does: three
    // statements, with `s` kept for the call that reads it.
    let code = compile(
        &source("hook\nuseX(s)\n{z.props(s.a);}"),
        "/app/review.js",
        json!({"sxPropName": false}),
    )
    .unwrap();
    assert!(code.contains("const s="), "{code}");
    // A line break after the name is fine.
    let source = "// @flow\nimport * as z from '@stylexjs/stylex';\nconst s=z.create({a:{color:'red'}});\ncomponent C\n() {return z.props(s.a);}\nexport {C};\n";
    let code = compile(source, "/app/review.js", json!({"sxPropName": false})).unwrap();
    assert!(!code.contains("z.props"), "{code}");
}

/// Shapes the tenth review found.
#[test]
fn round_ten_shapes() {
    let pre = "// @flow\nimport * as z from '@stylexjs/stylex';\n";
    // A bodyless component with a line break: Hermes reads runtime statements.
    let result = compile(
        &format!("{pre}const s=z.create({{a:{{color:'red'}}}});\ncomponent\nC(s);\nexport const out=z.props(s.a);\n"),
        "/app/review.js",
        json!({"sxPropName": false}),
    );
    assert!(result.is_err(), "{result:?}");
    // A bodyless component is a syntax error for Hermes and Babel.
    let result = compile(
        &format!("{pre}component C(a: number);\nexport const done=1;\n"),
        "/app/review.js",
        json!({"sxPropName": false}),
    );
    assert!(result.is_err(), "{result:?}");
    // A component the transform copies into generated code would lose its
    // props-object calling convention: refuse.
    let result = compile(
        &format!("{pre}const t=z.create({{a:(x)=>({{\n  color:(function(){{\n    component C(color:string){{return color;}}\n    return C;\n  }})()({{color:x}})\n}})}});\nexport const out=t.a('red');\n"),
        "/app/copied-flow.js",
        json!({"sxPropName": false}),
    );
    assert!(result.is_err(), "{result:?}");
}

/// A map composed through an `inputSourceMap` accepts output whose kept
/// lines end with any JavaScript line terminator.
#[test]
fn composed_maps_accept_every_line_terminator() {
    for separator in ["\n", "\r\n", "\r", "\u{2028}", "\u{2029}"] {
        let source = format!("export const x=1;{separator}export const y=2;");
        let output = transform_source(
            &source,
            "/app/min.js",
            &options(json!({
                "sourceMaps": true,
                "inputSourceMap": {"version": 3, "sources": ["a.js"], "names": [], "mappings": "AAAA"},
            })),
        );
        assert!(output.is_ok(), "{separator:?}: {:?}", output.err());
    }
}
