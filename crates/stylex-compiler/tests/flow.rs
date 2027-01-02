//! The Flow front end through the pure Rust entry. tests/flow/run.cjs compares against Babel.
use serde_json::json;

const RAW_TEXT: &str = "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({a: {color: 'red'}});\nexport const C = () => <div {...stylex.props(s.a)}>a > b } -> {1} >> <b>}}</b><i>}</i>{2}> </div>;\n";

#[test]
fn raw_gt_and_rbrace_in_jsx_text_parse_like_babel_7() {
  for (code, opts) in [
    (RAW_TEXT.to_string(), json!({})),
    (format!("// @flow\n{RAW_TEXT}"), json!({})),
    (
      format!(
        "// @flow\n{}",
        RAW_TEXT.replace("() =>", "(p: {x: number}): React.Node =>")
      ),
      json!({}),
    ),
    (
      format!("// @flow\n{RAW_TEXT}component D() {{ return <i>x > y</i>; }}\n"),
      json!({}),
    ),
    (RAW_TEXT.to_string(), json!({"filename": "/app/C.tsx"})),
  ] {
    let out =
      stylex_compiler::transform_json(&code, &opts).unwrap_or_else(|e| panic!("{e}\n{code}"));
    let text = out["code"].as_str().unwrap();
    assert!(
      text.contains("a > b } -> {1} >> <b>}}</b><i>}</i>{2}> </div>"),
      "{text}"
    );
    assert_eq!(out["metadata"]["stylex"].as_array().unwrap().len(), 1);
  }
}
