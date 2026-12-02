//! Front-end selection in each build (docs/oxc-front-end.md, Selection).
//! `cargo test --test front_end_selection` checks the default build;
//! `cargo test --no-default-features --features frontend-oxc --test
//! front_end_selection` checks the oxc-only build.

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
fn the_parser_option_selects_the_front_end_and_rejects_anything_else() {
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
fn available_parsers_lists_the_default_first() {
    let parsers = stylex_swc_plugin::available_parsers();
    let expected: &[&str] = match (cfg!(feature = "frontend-swc"), cfg!(feature = "frontend-oxc")) {
        (true, true) => &["swc", "oxc"],
        (true, false) => &["swc"],
        (false, true) => &["oxc"],
        (false, false) => &[],
    };
    assert_eq!(parsers, expected);
}


#[cfg(feature = "frontend-swc")]
#[test]
fn swc_is_the_default_with_the_swc_front_end() {
    let output = transform_source("const a = 1;", "a.js", &options(None)).unwrap();
    assert_eq!(output.code, "const a = 1;");
}

#[cfg(not(feature = "frontend-swc"))]
#[test]
fn selecting_swc_without_it_is_an_error() {
    let message = error("const a = 1;", "a.js", Some("swc"));
    assert!(
        message.contains("SWC front end is not part of this build"),
        "{message}"
    );
}

/// The oxc-only build reads Flow with Flow's parser and keeps the types in
/// its output.
#[cfg(not(feature = "frontend-swc"))]
#[test]
fn flow_compiles_without_the_swc_flow_parser() {
    for front_end in [None, Some("oxc")] {
        let source = "type A = number;\nconst a: A = 1;";
        let output = transform_source(source, "a.js", &options(front_end)).unwrap();
        assert_eq!(output.code, source);
    }
}

/// Flow the oxc front end does not rewrite names the missing SWC Flow
/// parser in an oxc-only build.
#[cfg(not(feature = "frontend-swc"))]
#[test]
fn unsupported_flow_names_the_missing_swc_flow_parser() {
    let source = "const v = match (x) { {a: 1 as const y} => y };";
    let message = error(source, "a.js", None);
    assert!(
        message.contains("is not supported by the oxc front end")
            && message.contains("frontend-swc"),
        "{message}"
    );
}

/// Babel 7 accepts a raw `>` or `}` in JSX text. oxc stops there, so the oxc
/// front end hands such a file to the SWC parser when it is built.
#[cfg(all(feature = "frontend-swc", feature = "frontend-oxc"))]
#[test]
fn raw_jsx_text_brackets_fall_back_to_swc_in_every_grammar() {
    for filename in ["a.js", "a.tsx"] {
        let source = "export const a = <div>a > b } c</div>;";
        let swc = transform_source(source, filename, &options(Some("swc"))).unwrap();
        let oxc = transform_source(source, filename, &options(Some("oxc"))).unwrap();
        assert_eq!(oxc.code, swc.code, "{filename}");
    }
}

/// Flow type arguments are valid JavaScript with another meaning; Flow input
/// must still compile its StyleX calls (code and rules) as SWC does.
#[cfg(all(feature = "frontend-swc", feature = "frontend-oxc"))]
#[test]
fn flow_type_arguments_compile_like_swc() {
    for source in [
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<T>({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create<A, B>({root: {color: 'blue'}});",
        "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create<T>({root: {color: 'green'}});",
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<T> ({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<T>\n({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<T> /* c */ ({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<T> // c\n({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<A<B>>({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nexport const v = stylex.create<A<B<C>>>({root: {color: 'red'}}).root;",
        "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({root: {color: 'red'}});\nexport const v = f?.<T>(s.root);",
        "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({root: {color: 'red'}});\nexport const v = new C<T>(s.root);",
        "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({root: {color: 'red'}});\nexport const v = tag<T>`a${s.root}b`;",
        "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({root: {color: 'red'}});\nexport const v = a < b > (s.root);",
    ] {
        let swc = transform_source(source, "a.js", &options(Some("swc"))).unwrap();
        let oxc = transform_source(source, "a.js", &options(Some("oxc"))).unwrap();
        assert_eq!(oxc.code, swc.code, "{source}");
        assert_eq!(oxc.metadata_stylex, swc.metadata_stylex, "{source}");
        assert!(!swc.metadata_stylex.is_empty(), "{source}");
    }
}

/// TypeScript namespaces that merge, alias or name a module need SWC's
/// namespace lookup. The oxc front end binds them itself, so the oxc-only
/// build compiles them too, as SWC does.
#[cfg(feature = "frontend-oxc")]
#[test]
fn typescript_namespace_shapes_compile_with_oxc() {
    let style = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({root: {color: 'red'}});\n";
    for shape in [
        "namespace N { export const a = 1; }\nnamespace N { export const b = a; }",
        "namespace N { export const a = 1; }\nimport x = N.a;\nexport const y = x;",
        "declare module 'm' { export const v: number; }\nnamespace M { const w = 1; export { w }; }",
        "namespace E { export const v = 1; }\nenum E { A }\nfunction F() {}\nnamespace F { export const g = F; }",
    ] {
        let source = format!("{style}{shape}");
        let oxc = transform_source(&source, "a.ts", &options(Some("oxc")))
            .unwrap_or_else(|error| panic!("{shape}: {error:#}"));
        assert!(!oxc.metadata_stylex.is_empty(), "{shape}");
        #[cfg(feature = "frontend-swc")]
        {
            let swc = transform_source(&source, "a.ts", &options(Some("swc"))).unwrap();
            assert_eq!(oxc.code, swc.code, "{shape}");
            assert_eq!(oxc.metadata_stylex, swc.metadata_stylex, "{shape}");
        }
    }
}
