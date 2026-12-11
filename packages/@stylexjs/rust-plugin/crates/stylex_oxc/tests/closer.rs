use serde_json::{Value, json};

// Fuzz and real-app fixes. Expected values are Babel's output for the same input.

fn compile(code: &str, options: Value) -> Value {
  stylex_oxc::transform_json(code, &options).expect("compiles")
}

// Fuzz 11fdp8l. Runtime injection prints constVal as a number or String(value), and leaves
// constKey/constVal out for null.
#[test]
fn runtime_injected_const_vals_use_js_string() {
  let code = r#"import * as stylex from "@stylexjs/stylex";
export const consts = stylex.defineConsts({ list: [1, [2, null], "x"], n: null, t: true });
"#;
  let out = compile(
    code,
    json!({"runtimeInjection": true, "filename": "/app/src/c.stylex.js",
      "unstable_moduleResolution": {"type": "haste"}}),
  );
  let text = out["code"].as_str().unwrap();
  assert!(text.contains("constVal: \"1,2,,x\""), "{text}");
  assert!(text.contains("constVal: \"true\""), "{text}");
  assert!(!text.contains("constVal: \"null\""), "{text}");
}

// Fuzz 1kmvx43 (accuracy). Babel maps each frame's entries through generateRtl and then builds an
// object, so two properties that flip to the same key collapse to one (first position, last
// value). borderStartStyle under the logical polyfill becomes border-right-style in RTL.
#[test]
fn keyframes_rtl_collapses_duplicate_keys() {
  let code = r#"import * as stylex from "@stylexjs/stylex";
const fadeIn = stylex.keyframes({ "0%": { borderRightStyle: "red", borderStartStyle: "red" } });
"#;
  let out = compile(
    code,
    json!({"styleResolution": "legacy-expand-shorthands", "enableLogicalStylesPolyfill": true}),
  );
  let r = &out["metadata"]["stylex"][0][1];
  assert_eq!(
    r["ltr"],
    json!("@keyframes x1jm6x9k-B{0%{border-right-style:red;border-left-style:red;}}")
  );
  assert_eq!(
    r["rtl"],
    json!("@keyframes x1jm6x9k-B{0%{border-right-style:red;}}")
  );
}
