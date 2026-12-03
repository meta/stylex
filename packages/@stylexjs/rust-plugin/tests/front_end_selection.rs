//! Parser selection (docs/oxc-front-end.md). The oxc front end is the only
//! parser; the removed SWC front end is refused by name.

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

fn options(front_end: Option<&str>) -> StyleXTransformOptions {
    let mut options = StyleXTransformOptions::default();
    if let Some(front_end) = front_end {
        options
            .additional_options
            .insert("__frontEnd".into(), front_end.into());
    }
    options
}

fn error(source: &str, filename: &str, front_end: Option<&str>) -> String {
    match transform_source(source, filename, &options(front_end)) {
        Ok(output) => panic!("expected an error, got {:?}", output.code),
        Err(error) => format!("{error:#}"),
    }
}

#[test]
fn unknown_front_end_is_an_error() {
    assert!(error("const a = 1;", "a.js", Some("babel")).contains("options.parser"));
}

fn with_parser(parser: serde_json::Value) -> StyleXTransformOptions {
    serde_json::from_value(serde_json::json!({ "parser": parser })).unwrap()
}

#[test]
fn the_parser_option_accepts_oxc_and_rejects_anything_else() {
    for parser in stylex_swc_plugin::available_parsers() {
        let output = transform_source("const a = 1;", "a.js", &with_parser(parser.into())).unwrap();
        assert_eq!(output.code, "const a = 1;");
    }
    for parser in [serde_json::json!("babel"), serde_json::json!(1)] {
        let message = match transform_source("const a = 1;", "a.js", &with_parser(parser)) {
            Ok(output) => panic!("expected an error, got {:?}", output.code),
            Err(error) => format!("{error:#}"),
        };
        assert!(message.contains("options.parser must be"), "{message}");
    }
}

#[test]
fn oxc_is_the_only_parser_and_the_default() {
    assert_eq!(stylex_swc_plugin::available_parsers(), ["oxc"]);
    let output = transform_source("const a = 1;", "a.js", &options(None)).unwrap();
    assert_eq!(output.code, "const a = 1;");
}

#[test]
fn selecting_swc_is_an_error_that_names_its_removal() {
    for selected in [options(Some("swc")), with_parser(serde_json::json!("swc"))] {
        let message = match transform_source("const a = 1;", "a.js", &selected) {
            Ok(output) => panic!("expected an error, got {:?}", output.code),
            Err(error) => format!("{error:#}"),
        };
        assert!(message.contains("SWC front end was removed"), "{message}");
    }
}

/// Babel 7 accepts a raw `>` or `}` in JSX text, and so does the compiler.
#[test]
fn raw_jsx_text_brackets_compile_in_every_grammar() {
    for filename in ["a.js", "a.tsx"] {
        let source = "export const a = <div>a > b } c</div>;";
        let output = transform_source(source, filename, &options(None)).unwrap();
        assert_eq!(output.code, source, "{filename}");
        let styled = "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({root: {color: 'red'}});\nexport const a = <div {...stylex.props(s.root)}>a > b } c</div>;";
        let output = transform_source(styled, filename, &options(None)).unwrap();
        assert!(
            output.code.contains(">a > b } c</div>"),
            "{filename}: {}",
            output.code
        );
        assert_eq!(output.metadata_stylex.len(), 1, "{filename}");
    }
}

/// Flow type arguments are valid JavaScript with another meaning; Flow input
/// is read through Flow's parser, so its StyleX calls compile.
#[test]
fn flow_type_arguments_compile() {
    for source in [
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<T>({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create<A, B>({root: {color: 'blue'}});",
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<T> /* c */ ({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<A<B<C>>>({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({root: {color: 'red'}});\nexport const v = tag<T>`a${s.root}b`;",
    ] {
        let output = transform_source(source, "a.js", &options(None))
            .unwrap_or_else(|error| panic!("{source}: {error:#}"));
        assert!(!output.metadata_stylex.is_empty(), "{source}");
    }
}

/// TypeScript namespaces that merge, alias or name a module: the binder's
/// namespace pass handles them.
#[test]
fn typescript_namespace_shapes_compile() {
    let style = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({root: {color: 'red'}});\n";
    for shape in [
        "namespace N { export const a = 1; }\nnamespace N { export const b = a; }",
        "namespace N { export const a = 1; }\nimport x = N.a;\nexport const y = x;",
        "declare module 'm' { export const v: number; }\nnamespace M { const w = 1; export { w }; }",
        "namespace E { export const v = 1; }\nenum E { A }\nfunction F() {}\nnamespace F { export const g = F; }",
    ] {
        let source = format!("{style}{shape}");
        let output = transform_source(&source, "a.ts", &options(None))
            .unwrap_or_else(|error| panic!("{shape}: {error:#}"));
        assert!(!output.metadata_stylex.is_empty(), "{shape}");
    }
}

/// Input diagnostics the parser tolerates (as SWC accepted the input) do not
/// fail the output check either.
#[test]
fn tolerated_typescript_diagnostics_pass_the_output_check() {
    let source = "declare let a = 1;\nimport * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red'}});\n";
    let options: StyleXTransformOptions = serde_json::from_value(serde_json::json!({
        "runtimeInjection": true,
        "__verifyOutput": true,
    }))
    .unwrap();
    let output =
        transform_source(source, "a.ts", &options).unwrap_or_else(|error| panic!("{error:#}"));
    assert!(
        output.code.contains("declare let a = 1;"),
        "{}",
        output.code
    );
}

/// JavaScript comparisons that only look like Flow call type arguments compile.
#[test]
fn comparisons_that_look_like_type_arguments_compile() {
    for (source, filename) in [
        ("const a = 1 < 2;\nconst b = 3 > (1);", "a.js"),
        ("const view = <div/>; const b = 8 >> (1);", "a.jsx"),
    ] {
        let output = transform_source(source, filename, &options(None))
            .unwrap_or_else(|error| panic!("{source}: {error:#}"));
        assert_eq!(output.code, source);
    }
}

/// Any number of raw `>` or `}` characters in JSX text compile.
#[test]
fn many_raw_jsx_text_brackets_compile() {
    for count in [64, 65, 300] {
        let source = format!(
            "const view = <div>{}{}</div>;",
            ">".repeat(count),
            "}".repeat(count)
        );
        let output = transform_source(&source, "a.js", &options(None))
            .unwrap_or_else(|error| panic!("{count}: {error:#}"));
        assert_eq!(output.code, source);
    }
}
