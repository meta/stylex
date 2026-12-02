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
const STYLES: &str = "import * as stylex from 'stylex';\nconst styles = stylex.create({root: {color: 'red'}});\n";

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
            transform_source(&source, "/app/Foo.js", &options(serde_json::json!({}))).unwrap_err()
        );
        assert!(!message.contains("Flow is not supported"), "{message}");
    }
}
