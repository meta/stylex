use serde_json::{Value, json};

// Fixes found by corpus2008 and fuzz2. Expected values are Babel's output.

fn compile(code: &str, options: Value) -> Value {
  stylex_oxc::transform_json(code, &options).expect("compiles")
}

fn code_of(out: &Value) -> &str {
  out["code"].as_str().unwrap()
}

// fuzz2 33cb3c8d. Babel's readRequires binds each `key: name` of a destructured require.
#[test]
fn destructured_require_binds_named_apis() {
  let code = "const { create, props: p, firstThatWorks: f = 1 } = require('@stylexjs/stylex');\nexport const s = create({a: {color: 'red'}});\nexport const q = p(s.a);\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let rules = out["metadata"]["stylex"].as_array().unwrap();
  assert_eq!(rules.len(), 1);
  assert_eq!(rules[0][0], "x1e2nbdu");
  assert!(
    code_of(&out).contains("className: \"x1e2nbdu\""),
    "{}",
    code_of(&out)
  );
}

// A named import's `from` counts for require too. A require with two arguments does not.
#[test]
fn require_of_a_named_source_and_extra_arguments() {
  let code = "const { create } = require('rsd');\nexport const s = create({a: {color: 'red'}});\n";
  let out = compile(
    code,
    json!({"filename": "/app/a.js", "importSources": [{"from": "rsd", "as": "css"}]}),
  );
  assert_eq!(out["metadata"]["stylex"].as_array().unwrap().len(), 1);
  let code = "const { create } = require('@stylexjs/stylex', 1);\nexport const s = create({a: {color: 'red'}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  assert_eq!(out["metadata"]["stylex"].as_array().unwrap().len(), 0);
}

// fuzz2 b02899cd, corpus2008 6022b049b2da. Dynamic style params keep their Flow types.
#[test]
fn flow_dynamic_style_parameters_keep_their_annotations() {
  let code = "// @flow\nimport * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: (v: number, w /* c, d */: ?{a: string, b: (x: number) => void}) => ({width: v, color: w}), b: (x: Array<string>, y: 'a,b') => ({width: 1})});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let text = code_of(&out);
  assert!(
    text.contains("a: (v: number, w /* c, d */: ?{a: string, b: (x: number) => void}) => ["),
    "{text}"
  );
  assert!(
    text.contains("b: (x: Array<string>, y: 'a,b') => ["),
    "{text}"
  );
}

// corpus2008 cf0b1c426f33. Babel evaluates a coverage sequence to its last item.
#[test]
fn create_inside_a_sequence_still_folds_props() {
  let code = "import * as stylex from '@stylexjs/stylex';\nconst styles = (c(), stylex.create({root: {color: 'red'}}));\nexport function f() { return stylex.props(styles.root); }\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let text = code_of(&out);
  assert!(text.contains("const styles = (c(), {"), "{text}");
  assert!(text.contains("className: \"x1e2nbdu\""), "{text}");
}

// corpus2008 677503fc2f41. Babel's `value[key] = v` makes `__proto__` the prototype.
#[test]
fn proto_key_is_not_a_namespace() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({__proto__: {color: 'red'}, root: {color: 'blue'}, ['__proto__']: (v) => ({width: v})});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let rules = out["metadata"]["stylex"].as_array().unwrap();
  assert_eq!(rules.len(), 1, "{rules:?}");
  assert_eq!(rules[0][0], "xju2f9n");
  assert!(!code_of(&out).contains("__proto__"), "{}", code_of(&out));
}

// corpus2008 1d561f21539e. Babel calls Node's ES2023 array copies.
#[test]
fn es2023_array_copies_fold() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({root: {width: [1, 2].toSpliced(1, 1, 3)[1], height: [1, 2, 3].with(-1, 9)[2], margin: [1, 2, 3].toSpliced(1).length, padding: [5, 6].toSpliced().length}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let ltr: Vec<&str> = out["metadata"]["stylex"]
    .as_array()
    .unwrap()
    .iter()
    .map(|r| r[1]["ltr"].as_str().unwrap())
    .collect();
  assert_eq!(
    ltr,
    [
      ".x1g8rjiy{width:3px}",
      ".xegnrdp{height:9px}",
      ".x1qyo9ns{margin:1px}",
      ".x1i3ajwb{padding:2px}"
    ]
  );
}

// fuzz2 39f537d6. Babel's isPlainObject is `obj.constructor === Object`.
#[test]
fn an_own_constructor_key_fails_like_babel() {
  let err = |code: &str| {
    let e = stylex_oxc::transform_json(code, &json!({"filename": "/app/a.js"})).unwrap_err();
    format!("{e:?}")
  };
  let head = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create(";
  assert!(
    err(&format!("{head}{{a: {{constructor: 1, color: 'red'}}}});"))
      .contains("A StyleX namespace must be an object.")
  );
  assert!(
    err(&format!(
      "{head}{{a: {{color: {{default: 'red', constructor: 'x'}}}}}});"
    ))
    .contains("A style value can only contain an array, string or number.")
  );
}

// fuzz2 d5da2afc. An empty override of an imported nested group compiles to the theme class.
#[test]
fn create_theme_nested_on_an_imported_group_with_no_overrides() {
  let dir = std::env::temp_dir().join(format!("oxs-accuracy-ctn-{}", std::process::id()));
  std::fs::create_dir_all(&dir).unwrap();
  std::fs::write(dir.join("package.json"), "{\"name\":\"ctn\"}").unwrap();
  std::fs::write(
    dir.join("tokens.stylex.js"),
    "import * as stylex from '@stylexjs/stylex';\nexport const tokens = stylex.unstable_defineVarsNested({ button: { text2: 'red' } });\n",
  )
  .unwrap();
  let code = "import * as stylex from '@stylexjs/stylex';\nimport { tokens } from './tokens.stylex';\nexport const t = stylex.unstable_createThemeNested(tokens, { button: {} });\n";
  let out = compile(
    code,
    json!({"filename": dir.join("a.js").to_str().unwrap(), "unstable_moduleResolution": {"type": "commonJS", "rootDir": dir.to_str().unwrap()}}),
  );
  assert!(
    code_of(&out).contains("x15uyjwl: \"xph554m x15uyjwl\""),
    "{}",
    code_of(&out)
  );
  let _ = std::fs::remove_dir_all(&dir);
}

// fuzz2 c05bab30. A dynamic style body that cannot be evaluated loses its reason in Babel.
#[test]
fn dynamic_body_failure_reports_the_generic_message() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: (v) => ({...o2, color: 'red'})});\n";
  let e = stylex_oxc::transform_json(code, &json!({"filename": "/app/a.js"})).unwrap_err();
  assert!(
    format!("{e:?}").contains("Only static values are allowed inside of a create() call."),
    "{e:?}"
  );
}

// corpus2008 04b2934b75ac. Colliding defineConsts ids keep the first slot and the last value.
#[test]
fn define_consts_colliding_ids_keep_the_last_value() {
  let code = "import * as stylex from \"@stylexjs/stylex\"; export const output = stylex.defineConsts({\"aĀ\":1,\"aȀ\":2});";
  let out = compile(
    code,
    json!({"filename": "/app/tokens.stylex.js", "unstable_moduleResolution": {"type": "haste"}}),
  );
  let rules = out["metadata"]["stylex"].as_array().unwrap();
  assert_eq!(rules.len(), 1, "{rules:?}");
  assert_eq!(rules[0][1]["constVal"].as_f64(), Some(2.0));
}

// fuzz2 9348365e. Babel calls a replacement function with (match, UTF-16 offset, string).
#[test]
fn replace_with_a_function_folds() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {content: 'abcab'.replace('b', (m) => m.toUpperCase())}, b: {content: '😀a'.replaceAll('a', (m, i) => String(i))}, c: {content: 'ab'.replaceAll('', (m, i) => '-' + i)}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let ltr: Vec<&str> = out["metadata"]["stylex"]
    .as_array()
    .unwrap()
    .iter()
    .map(|r| r[1]["ltr"].as_str().unwrap())
    .collect();
  assert!(ltr[0].contains("content:\"aBcab\""), "{ltr:?}");
  assert!(ltr[1].contains("content:\"😀2\""), "{ltr:?}");
  assert!(ltr[2].contains("content:\"-0a-1b-2\""), "{ltr:?}");
}

// fuzz2 bi1. Built-ins Babel calls on Node (Math.hypot, trimLeft/trimRight, normalize).
#[test]
fn hypot_trim_aliases_and_ascii_normalize_match_node() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {content: String(Math.hypot(1000, 16))}, b: {content: String(Math.hypot(1e200, 1e200))}, c: {content: ' x'.trimLeft() + 'y '.trimRight() + 'z'.normalize('NFD')}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let ltr: Vec<&str> = out["metadata"]["stylex"]
    .as_array()
    .unwrap()
    .iter()
    .map(|r| r[1]["ltr"].as_str().unwrap())
    .collect();
  assert!(ltr[0].contains("content:\"1000.1279918090485\""), "{ltr:?}");
  assert!(
    ltr[1].contains("content:\"1.414213562373095e+200\""),
    "{ltr:?}"
  );
  assert!(ltr[2].contains("content:\"xyz\""), "{ltr:?}");
}

// fuzz2 sc1. A create under `as const` is not in Babel's styleMap, so props() evaluates.
#[test]
fn wrapped_create_respects_shadowing_and_dynamic_namespaces() {
  let head = "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({a: {color: 'red'}, d: (v) => ({width: v})}) as const;\n";
  let out = compile(
    &format!("{head}export function f(s) {{ return stylex.props(s.a); }}\n"),
    json!({"filename": "/app/a.tsx"}),
  );
  assert!(
    code_of(&out).contains("return stylex.props(s.a);"),
    "{}",
    code_of(&out)
  );
  let out = compile(
    &format!("{head}export const p = stylex.props(s.a, s.d);\n"),
    json!({"filename": "/app/a.tsx"}),
  );
  assert!(
    code_of(&out).contains("stylex.props(s.a, s.d)"),
    "{}",
    code_of(&out)
  );
}

// fuzz2 big-1 34a8bf71. Number.prototype.toString(radix) prints V8's digits for fractions.
#[test]
fn radix_strings_match_v8() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {content: (123456789012 ** -1).toString(36) + ' ' + (0.1 * 1).toString(3) + ' ' + (1e21 * 1).toString(7)}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let ltr = out["metadata"]["stylex"][0][1]["ltr"]
    .as_str()
    .unwrap()
    .to_string();
  assert!(
    ltr.contains(
      "0.0000000mumvt6oz8r 0.0022002200220022002200220022002201 5135235413265003022600000"
    ),
    "{ltr}"
  );
}

// toPrecision rounds the exact value with ties to the larger digits, carrying into the exponent.
#[test]
fn to_precision_ties_round_up() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {content: (22.3125 * 1).toPrecision(5) + ' ' + (999.99 * 1).toPrecision(3) + ' ' + (9.5 * 1).toPrecision(1)}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let ltr = out["metadata"]["stylex"][0][1]["ltr"]
    .as_str()
    .unwrap()
    .to_string();
  assert!(ltr.contains("22.313 1.00e+3 1e+1"), "{ltr}");
}

// Under legacy-expand-shorthands a blank shorthand gives `undefined` longhands, still as rules.
#[test]
fn legacy_blank_shorthand_expands_to_empty_longhands() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {margin: '', color: 'red'}, b: {borderWidth: ' '}, c: {padding: ','}});\n";
  let out = compile(
    code,
    json!({"filename": "/app/a.js", "styleResolution": "legacy-expand-shorthands"}),
  );
  let rules = out["metadata"]["stylex"].as_array().unwrap();
  assert_eq!(rules[0][0], "xb5anph");
  assert_eq!(rules[0][1]["ltr"], ".xb5anph{margin-top:}");
  assert_eq!(rules.len(), 13, "{rules:?}");
}

// defineVars function values from a call are called. `tokens.__IS_PROXY` is Babel's proxy flag.
#[test]
fn define_vars_closure_values_from_a_call() {
  let opts =
    json!({"filename": "/app/tokens.stylex.js", "unstable_moduleResolution": {"type": "haste"}});
  let code = "import * as stylex from '@stylexjs/stylex';\nconst make = (color) => ({base: 'blue', accent: () => color, typed: () => stylex.types.color(color)});\nexport const tokens = stylex.defineVars(make('red'));\n";
  let out = compile(code, opts.clone());
  let css = out["metadata"]["stylex"].to_string();
  assert!(css.contains(":red;"), "{css}");
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const tokens = stylex.defineVars({base: 'blue', accent: () => tokens.__IS_PROXY ? 'red' : 'blue'});\n";
  let out = compile(code, opts);
  assert!(out["metadata"]["stylex"].to_string().contains(":red;"));
}

// The injection import joins the file's first value import of that module, as in Babel.
#[test]
fn inject_import_merges_into_an_existing_import() {
  let opts = json!({"filename": "/app/a.js", "runtimeInjection": true});
  let body = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {color: 'red'}});\n";
  let out = compile(
    &format!("import inject from '@stylexjs/stylex/lib/stylex-inject';\n{body}"),
    opts.clone(),
  );
  let text = code_of(&out);
  assert!(text.starts_with("import inject, { default as _inject } from '@stylexjs/stylex/lib/stylex-inject';\nimport * as stylex from '@stylexjs/stylex';\nvar _inject2 = _inject;"), "{text}");
  let out = compile(
    &format!("import {{ x }} from '@stylexjs/stylex/lib/stylex-inject';\n{body}"),
    opts,
  );
  let text = code_of(&out);
  assert!(
    text.starts_with(
      "import _inject, { x } from '@stylexjs/stylex/lib/stylex-inject';\nvar _inject2 = _inject;"
    ),
    "{text}"
  );
}

// fuzz2 cycle 0233Z. An empty legacy shadow flip (`text-shadow: ','`) gives no RTL rule.
#[test]
fn empty_shadow_flip_has_no_rtl() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {textShadow: ','}});\n";
  let out = compile(
    code,
    json!({"filename": "/app/a.js", "enableLegacyValueFlipping": true}),
  );
  assert!(
    out["metadata"]["stylex"][0][1]["rtl"].is_null(),
    "{}",
    out["metadata"]
  );
}

// corpus2008 f12c353ea919. `===`, `==` and `!=` on two objects or arrays compare identity.
#[test]
fn object_equality_is_identity() {
  let code = "import * as stylex from '@stylexjs/stylex';\nconst a = [1];\nexport const s = stylex.create({x: {width: [2].map((v, i, arr) => arr === arr ? 1 : 2)[0], height: [1] == [1] ? 1 : 2, margin: a === a ? 1 : 2}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let css = out["metadata"]["stylex"].to_string();
  assert!(
    css.contains("width:1px") && css.contains("height:2px") && css.contains("margin:1px"),
    "{css}"
  );
}

// fuzz2 big-3 088dd0fa. A key like `var(--x)ü` must not slice inside a multi-byte character.
#[test]
fn var_like_key_with_a_trailing_non_ascii_character() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({root: {['var(--x)ü']: '1'}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  assert!(out["metadata"]["stylex"].as_array().is_some());
}

// localeCompare on ASCII follows ICU's root collation. NFC of Latin-1 text is the text itself.
#[test]
fn ascii_locale_compare_and_latin1_nfc() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({a: {content: String('a'.localeCompare('B')) + String('ab'.localeCompare('Ab')) + String('_'.localeCompare('-')) + 'é'.normalize()}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let ltr = out["metadata"]["stylex"][0][1]["ltr"]
    .as_str()
    .unwrap()
    .to_string();
  assert!(ltr.contains("content:\"-1-1-1é\""), "{ltr}");
}

// fuzz2 big-3 b139feb8. A repeated dynamic key keeps its first slot and last expression.
#[test]
fn repeated_dynamic_key_has_one_inline_variable() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({b: (v, w) => ({ ['--a']: v, ['--a']: w })});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let text = code_of(&out);
  assert_eq!(text.matches("\"--x---a\"").count(), 1, "{text}");
  assert!(
    text.contains("\"--x---a\": (w) != null ? (w) : undefined"),
    "{text}"
  );
}

// In dev, an integer-like key enumerates before the dev class name, as in Babel's object.
#[test]
fn dev_class_name_follows_integer_keys() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const styles = stylex.create({a: {['0']: 'x', color: 'red'}});\n";
  let out = compile(
    code,
    json!({"filename": "/app/Button.js", "dev": true, "enableMinifiedKeys": false}),
  );
  let text = code_of(&out);
  let zero = text.find("\"0\":").unwrap();
  let dev = text.find("Button__styles.a").unwrap();
  assert!(zero < dev, "{text}");
}

// props()/attrs() keep objects without `$$css` as inline style, as Babel's styleq merge does.
#[test]
fn inline_style_objects_in_props() {
  let head = "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({a: {color: 'red'}, f: (v) => ({color: v})});\n";
  let out = compile(
    &format!(
      "{head}export const p = stylex.props(s.a, {{opacity: 1}});\nexport const q = stylex.attrs({{fontSize: 12, '--x': 'y'}});\n"
    ),
    json!({"filename": "/app/a.js"}),
  );
  let text = code_of(&out);
  assert!(
    text.contains("style: {") && text.contains("opacity: 1"),
    "{text}"
  );
  assert!(text.contains("\"font-size:12;--x:y\""), "{text}");
  let out = compile(
    &format!(
      "{head}export function C(props) {{ return stylex.props(props.on ? [s.a, s.f('red')] : null); }}\n"
    ),
    json!({"filename": "/app/a.js"}),
  );
  let text = code_of(&out);
  assert!(text.contains("\"--x-color\": \"red\""), "{text}");
}

// A file the host parsed as a script is sloppy. Legacy octal literals and `with` compile.
#[test]
fn script_files_are_sloppy() {
  let code = "// stylex\nconst legacy = 010; with (obj) { read(value); }\n";
  let out = compile(code, json!({"filename": "/app/a.js", "script": true}));
  assert!(code_of(&out).contains("with (obj)"));
  let strict = "'use strict';\nconst legacy = 010; // stylex\n";
  assert!(
    stylex_oxc::transform_json(strict, &json!({"filename": "/app/a.js", "script": true})).is_err()
  );
}

// An unused create is removed with its line break, unless the next line could continue.
#[test]
fn removed_create_takes_its_line() {
  let code = "import * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({a: {color: 'red'}});\n// a comment\nexport const x = 1;\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  assert!(
    code_of(&out).contains("'@stylexjs/stylex';\n// a comment"),
    "{}",
    code_of(&out)
  );
  let asi = "import * as stylex from '@stylexjs/stylex';\nif (cond) touch()\nconst unused = stylex.create({a: {color: 'red'}});\n[1].forEach(use);\n";
  let out = compile(asi, json!({"filename": "/app/a.js"}));
  assert!(
    code_of(&out).contains("touch()\n;\n[1]"),
    "{}",
    code_of(&out)
  );
}

// fuzz2 big-4 60ea58d1. Integer-like class names (empty classNamePrefix) are injected first.
#[test]
fn integer_like_class_names_are_injected_first() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const styles = stylex.create({a: {color: 'blue', textAlign: {default: 'abc', '@media (-webkit-min-device-pixel-ratio: 2)': 'red'}}});\n";
  let out = compile(
    code,
    json!({"filename": "/app/a.js", "classNamePrefix": ""}),
  );
  let rules = out["metadata"]["stylex"].as_array().unwrap();
  let names: Vec<&str> = rules.iter().map(|r| r[0].as_str().unwrap()).collect();
  let first_int = names
    .iter()
    .position(|n| n.bytes().all(|b| b.is_ascii_digit()));
  assert!(first_int.is_none_or(|i| i == 0), "{names:?}");
}

// fuzz2 87413c29. sort and toSorted move undefined to the end without calling the comparator.
#[test]
fn sort_with_a_comparator_puts_undefined_last() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({root: {width: [undefined, 0.5].sort((x, y) => y - x)[0], height: [3, undefined, 1].toSorted((x, y) => x - y).join('-')}});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let ltr: Vec<&str> = out["metadata"]["stylex"]
    .as_array()
    .unwrap()
    .iter()
    .map(|r| r[1]["ltr"].as_str().unwrap())
    .collect();
  assert_eq!(ltr, [".x197jcof{width:.5px}", ".x15lzjd2{height:1-3-}"]);
}

// fuzz3 parenthesized-props-spread. `{...(stylex.props(x))}` folds like `{...stylex.props(x)}`.
#[test]
fn parenthesized_props_spread_folds() {
  let code = "import * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({a: {padding: 4}});\nexport function C() { return <div {...((stylex.props(styles.a)))} />; }\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  assert!(
    code_of(&out).contains("<div className=\"xfawy5m\" />"),
    "{}",
    code_of(&out)
  );
}

// fuzz3 dynamic-temp-key-order. Babel hoists `_temp` objects in the namespace's key order.
#[test]
fn dynamic_temps_follow_js_key_order() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const styles = stylex.create({\n  dyn: () => ({ color: 'blue' }),\n  b: (x) => ({ color: 'green' }),\n  '10': () => ({ color: 'red' }),\n  '2': () => ({ color: 'pink' }),\n});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let text = code_of(&out);
  let at = |s: &str| {
    text
      .find(s)
      .unwrap_or_else(|| panic!("{s} missing: {text}"))
  };
  // _temp .. _temp4 hold pink, red, blue, green
  assert!(at("x1prwzq3") > at("xju2f9n"), "{text}");
  assert!(at("xju2f9n") > at("x1e2nbdu"), "{text}");
  assert!(at("x1e2nbdu") > at("x15j3gkr"), "{text}");
  assert!(text.contains("\"2\": () => [_temp,"), "{text}");
  assert!(
    text.contains("b: x => [_temp4,") || text.contains("b: (x) => [_temp4,"),
    "{text}"
  );
}

// The same for positionTry and viewTransitionClass (tests/repros/null-boolean-shorthand-legacy-expand).
#[test]
fn position_try_and_view_transition_drop_null_and_boolean_shorthands() {
  let opts = json!({"filename": "/app/a.js", "styleResolution": "legacy-expand-shorthands"});
  let out = compile(
    "import * as stylex from '@stylexjs/stylex';\nexport const f = stylex.positionTry({ inset: null, insetInline: true, top: '0' });\n",
    opts.clone(),
  );
  assert_eq!(
    out["metadata"]["stylex"][0][1]["ltr"].as_str().unwrap(),
    "@position-try --x17o73 {top:0;}"
  );
  let out = compile(
    "import * as stylex from '@stylexjs/stylex';\nexport const f = stylex.viewTransitionClass({ group: { margin: true, color: 'red' } });\n",
    opts,
  );
  assert_eq!(
    out["metadata"]["stylex"][0][1]["ltr"].as_str().unwrap(),
    "::view-transition-group(*.x1tp323t){color:red;}"
  );
}

// fuzz2 650db130. Babel cannot evaluate `st2[k3]()` in a bailed props(), so null longhands stay.
#[test]
fn computed_dynamic_namespace_before_a_kept_namespace_keeps_nulls() {
  let code = "import { create, props } from '@stylexjs/stylex';\nconst k3 = 'active';\nconst styles = create({ b2: { flex: 1 } });\nexport const st2 = create({ active: () => ({}) });\nexport function C() {\n  return props([st2[k3](), styles.b2]);\n}\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let text = code_of(&out);
  let direct_code = code.replace("st2[k3]()", "st2.active()");
  let direct_out = compile(&direct_code, json!({"filename": "/app/a.js"}));
  let direct = code_of(&direct_out);
  assert!(direct.contains(": null"), "{direct}");
  assert_eq!(
    text.matches(": null").count(),
    direct.matches(": null").count(),
    "{text}"
  );
}

// fuzz2 34a8bf71. Babel evaluates an arrow to `evaluatedFn` (length 0, name "evaluatedFn").
#[test]
fn evaluated_arrow_length_and_name() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({ a: { content: typeof (() => 1).length, zIndex: ((a, b) => 1).length, fontFamily: ((a) => 1).name } });\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let css = format!("{}", out["metadata"]);
  assert!(
    css.contains("content:\\\\\\\"number\\\\\\\"") || css.contains("content:\\\"number\\\""),
    "{css}"
  );
  assert!(css.contains("z-index:0"), "{css}");
  assert!(css.contains("font-family:evaluatedFn"), "{css}");
}

// Every call returns the same class objects, so that `stylex.props` can cache them.
#[test]
fn dynamic_styles_hoist_their_class_objects() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({\n  single: (a) => ({color: a}),\n  one: (a) => ({color: {default: a, ':hover': 'blue'}}),\n  two: (a, b) => ({color: {default: a, ':hover': b}}),\n  same: (a) => ({color: {default: a, ':hover': a, ':active': a}}),\n  three: (a, b, c) => ({color: {default: a, ':hover': b, ':active': c}}),\n  four: (a, b, c, d) => ({color: {default: a, ':hover': b, ':active': c, ':focus': d}}),\n});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let text = code_of(&out);
  for expected in [
    "const _temp = {\nkMwMTN: \"x14rh7hd\",\n$$css: true\n};",
    "const _temp2 = {\nkMwMTN: \"\",\n$$css: true\n};",
    "const _temp3 = {\nkMwMTN: \"x3d248p x17z2mba\",\n$$css: true\n};",
    "const _temp4 = {\nkMwMTN: \"x17z2mba\",\n$$css: true\n};",
    "const _temp5 = {\nkMwMTN: \"x3d248p x1qvlgnj\",\n$$css: true\n};",
    "const _temp6 = {\nkMwMTN: \"x3d248p \",\n$$css: true\n};",
    "const _temp7 = {\nkMwMTN: \"x1qvlgnj\",\n$$css: true\n};",
    "const _temp8 = {\nkMwMTN: \"x3d248p x1qvlgnj xx746rz\",\n$$css: true\n};",
    "single: (a) => [(a) !== undefined && ((a) != null ? _temp : _temp2), {",
    "one: (a) => [(a) != null ? _temp3 : _temp4, {",
    "two: (a, b) => [(a) != null ? (b) != null ? _temp5 : _temp6 : (b) != null ? _temp7 : _temp2, {",
    // Uses of the same parameter are one condition
    "same: (a) => [(a) != null ? _temp8 : _temp2, {",
    "three: (a, b, c) => [(a) != null ? (b) != null ? (c) != null ? _temp8 : _temp9 : (c) != null ? _temp0 : _temp6 : (b) != null ? (c) != null ? _temp1 : _temp10 : (c) != null ? _temp11 : _temp2, {",
    // Cached, as every outcome would need sixteen
    "const _temp12 = {};",
    "const _temp13 = style => _temp12[style[\"kMwMTN\"]] || (_temp12[style[\"kMwMTN\"]] = style);",
    "four: (a, b, c, d) => [_temp13({\nkMwMTN: ((a) != null ? \"x3d248p \" : \"\") + ",
  ] {
    assert!(text.contains(expected), "no {expected} in {text}");
  }
  assert!(!text.contains("_temp14"), "{text}");
}

#[test]
fn four_or_more_dynamic_values_can_be_evaluated() {
  let code = "import * as stylex from '@stylexjs/stylex';\nconst s = stylex.create({\n  root: (p, b, c, d) => ({color: {default: p.color, ':hover': b, ':active': c, ':focus': d}}),\n});\nconst root = s.root({color: 'red'}, null, 'green', 'blue');\nexport const out = stylex.props(root);\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let text = code_of(&out);
  assert!(
    text.contains("className: \"x3d248p xx746rz x152n5rj\""),
    "{text}"
  );
}

#[test]
fn parenthesized_parameters_are_one_condition() {
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({\n  root: (a, b, c) => ({color: {default: a, ':hover': (a), ':active': b, ':focus': c}}),\n});\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let text = code_of(&out);
  assert!(
    text
      .contains("root: (a, b, c) => [(a) != null ? (b) != null ? (c) != null ? _temp : _temp2 : "),
    "{text}"
  );
}

#[test]
fn dynamic_atoms_hoist_their_class_objects() {
  let code = "import * as stylex from '@stylexjs/stylex';\nimport css from '@stylexjs/atoms';\nexport const f = (x) => stylex.props(css.width(x));\n";
  let out = compile(code, json!({"filename": "/app/a.js"}));
  let text = code_of(&out);
  for expected in [
    "const _temp = {\n\"kzqmXN\": \"x5lhr3w\",\n\"$$css\": true\n};",
    "const _temp2 = {\n\"kzqmXN\": null,\n\"$$css\": true\n};",
    "width: _v => [_v !== undefined && (_v != null ? _temp : _temp2), {",
    "stylex.props(_temp3.width(x))",
  ] {
    assert!(text.contains(expected), "no {expected} in {text}");
  }
}
