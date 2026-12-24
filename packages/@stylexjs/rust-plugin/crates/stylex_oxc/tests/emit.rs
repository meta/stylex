//! Emit tests: splicing, output fidelity and source maps.
use serde_json::{Value, json};

fn compile(code: &str, opts: Value) -> Value {
  stylex_oxc::transform_json(code, &opts).expect("compiles")
}

/// `compile` with `sourceMaps: true`.
fn compile_map(code: &str, mut opts: Value) -> Value {
  opts["sourceMaps"] = json!(true);
  compile(code, opts)
}

fn code_of(out: &Value) -> String {
  out["code"].as_str().unwrap().to_string()
}

/// A fresh directory, named by its canonical path as bundlers name files.
fn temp_dir(name: &str) -> std::path::PathBuf {
  let d = std::env::temp_dir().join(format!("oxs-emit-{name}-{}", std::process::id()));
  let _ = std::fs::remove_dir_all(&d);
  std::fs::create_dir_all(&d).unwrap();
  let real = std::fs::canonicalize(&d).unwrap();
  let text = real.to_string_lossy();
  std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

#[test]
fn rewrite_aliases_rewrites_stylex_import_sources() {
  let d = temp_dir("rewrite");
  std::fs::create_dir_all(d.join("src/theme")).unwrap();
  std::fs::create_dir_all(d.join("lib")).unwrap();
  std::fs::write(d.join("src/theme/tokens.stylex.ts"), "export const t = 1;").unwrap();
  std::fs::write(d.join("lib/colors.stylex.js"), "export const c = 1;").unwrap();
  let code = r#"import { t } from '@/theme/tokens.stylex';
import { c } from '#lib/colors.stylex.js';
import { d } from '../lib/colors.stylex';
import { e } from './missing.stylex';
import { f } from "./theme/tokens.stylex.ts";
import { g } from './plain.js';
export { t, c, d, e, f, g };
"#;
  let filename = d.join("src/app.js");
  let opts = json!({
    "rewriteAliases": true,
    "filename": filename.to_str().unwrap(),
    "aliases": { "@/*": format!("{}/src/*", d.display()), "#lib/*": ["../lib/*"] },
  });
  let out = code_of(&compile(code, opts));
  assert_eq!(
    out,
    r#"import { t } from "./theme/tokens.stylex";
import { c } from "../lib/colors.stylex";
import { d } from '../lib/colors.stylex';
import { e } from './missing.stylex';
import { f } from "./theme/tokens.stylex";
import { g } from './plain.js';
export { t, c, d, e, f, g };
"#
  );
  // Off by default, and a no-op without a filename.
  let same = compile(code, json!({ "filename": filename.to_str().unwrap() }));
  assert_eq!(code_of(&same), code);
  let same = compile(code, json!({ "rewriteAliases": true }));
  assert_eq!(code_of(&same), code);
}

/// Decoded mappings: per generated line, (column, source, line, column, name).
fn decode(map: &Value) -> Vec<Vec<(i64, i64, i64, i64, Option<i64>)>> {
  let mut out = vec![];
  let mut prev = [0i64; 4];
  for line in map["mappings"].as_str().unwrap().split(';') {
    let mut segs = vec![];
    let mut col = 0;
    for seg in line.split(',').filter(|s| !s.is_empty()) {
      let mut f = vec![];
      let (mut v, mut shift) = (0i64, 0);
      for b in seg.bytes() {
        let d = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
          .find(b as char)
          .unwrap() as i64;
        v |= (d & 31) << shift;
        if d & 32 != 0 {
          shift += 5;
        } else {
          f.push(if v & 1 == 1 { -(v >> 1) } else { v >> 1 });
          v = 0;
          shift = 0;
        }
      }
      col += f[0];
      for i in 0..3 {
        prev[i] += f[i + 1];
      }
      let name = f.get(4).map(|d| {
        prev[3] += d;
        prev[3]
      });
      segs.push((col, prev[0], prev[1], prev[2], name));
    }
    out.push(segs);
  }
  out
}

/// Greatest-lower-bound lookup, like browsers. 0-based (source line, column, name).
fn lookup(map: &Value, line: usize, col: i64) -> Option<(i64, i64, Option<String>)> {
  let lines = decode(map);
  let seg = lines.get(line)?.iter().rev().find(|s| s.0 <= col)?;
  let name = seg
    .4
    .map(|n| map["names"][n as usize].as_str().unwrap().to_string());
  Some((seg.2, seg.3, name))
}

/// The 0-based (line, UTF-16 column) of the first `needle` in `text`, lines split at LF.
fn pos_of(text: &str, needle: &str) -> (usize, i64) {
  let at = text
    .find(needle)
    .unwrap_or_else(|| panic!("{needle} not in {text}"));
  let line = text[..at].matches('\n').count();
  let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
  (line, text[start..at].encode_utf16().count() as i64)
}

/// Asserts that `needle` in the output maps to the same text in the input.
fn assert_maps_home(input: &str, out: &Value, needle: &str, js_lines: &[&str]) {
  let code = code_of(out);
  let (l, c) = pos_of(&code, needle);
  let (ol, oc, _) = lookup(&out["map"], l, c).unwrap_or_else(|| panic!("{needle} unmapped"));
  let src: Vec<u16> = js_lines[ol as usize].encode_utf16().collect();
  let at = String::from_utf16(&src[oc as usize..]).unwrap();
  assert!(
    at.starts_with(needle),
    "{needle} maps to {ol}:{oc} `{at}`\n{input}"
  );
}

const SM_INPUT: &str = "import * as stylex from '@stylexjs/stylex';\n// note: 😀 é\nconst emoji = \"😀😀\"; const after = emoji;\nexport const styles = stylex.create({\n  red: { color: 'red' },\n  blue: { color: 'blue' },\n});\nexport function App() {\n  return stylex.props(styles.red, after && styles.blue);\n}\n";

#[test]
fn map_generated_tokens_anchor_to_their_source() {
  let out = compile_map(SM_INPUT, json!({}));
  let lines: Vec<&str> = SM_INPUT.split('\n').collect();
  let code = code_of(&out);
  // Namespace keys of the compiled create map to the keys in the source object.
  assert_maps_home(SM_INPUT, &out, "red:", &lines);
  assert_maps_home(SM_INPUT, &out, "blue:", &lines);
  // The conditional test copied into the props output maps to the source `after`.
  let i = code.find("!!(after)").expect(&code) + 3;
  let line = code[..i].matches('\n').count();
  let col = (i - code[..i].rfind('\n').map_or(0, |k| k + 1)) as i64;
  let (ol, oc, name) = lookup(&out["map"], line, col).unwrap();
  assert_eq!(
    (ol, &lines[ol as usize][oc as usize..oc as usize + 5]),
    (8, "after")
  );
  assert_eq!(name.as_deref(), Some("after"));
}

#[test]
fn map_original_lines_follow_js_line_terminators() {
  let input = "import * as stylex from '@stylexjs/stylex';\r\nconst a = 1;\u{2028}const b = 2;\rconst c = 3;\nexport const s = stylex.create({ x: { color: 'red' } });\nconst d = 4;\n";
  let out = compile_map(input, json!({}));
  let code = code_of(&out);
  // Generated lines count LF only. Original lines count CRLF, U+2028 and CR as breaks.
  for (needle, want) in [
    ("a = 1", (1, 6)),
    ("b = 2", (2, 6)),
    ("c = 3", (3, 6)),
    ("d = 4", (5, 6)),
  ] {
    let at = code.find(needle).unwrap();
    let line = code[..at].matches('\n').count();
    let col = code[code[..at].rfind('\n').map_or(0, |k| k + 1)..at]
      .encode_utf16()
      .count() as i64;
    let got = lookup(&out["map"], line, col).unwrap();
    assert_eq!((got.0, got.1), want, "{needle}");
  }
}

#[test]
fn map_composes_input_source_map() {
  // An upstream map that moved every token down 10 lines and right 2 columns.
  let input = "import * as stylex from '@stylexjs/stylex';\nconst keep = 1;\nexport const s = stylex.create({ x: { color: 'red' } });\n";
  let up_mappings = encode(&[
    vec![(0, 10, 2)],
    vec![(0, 11, 2), (6, 11, 8)],
    vec![(0, 12, 2)],
  ]);
  let upstream = json!({
    "version": 3, "file": "a.js", "sources": ["a.ts"], "sourcesContent": ["// the original"],
    "names": ["upKeep"], "mappings": up_mappings,
  });
  let out = compile(input, json!({ "inputSourceMap": upstream }));
  let map = &out["map"];
  assert_eq!(map["sources"], json!(["a.ts"]));
  assert_eq!(map["sourcesContent"], json!(["// the original"]));
  assert_eq!(map["file"], json!("a.js"));
  let code = code_of(&out);
  let (l, c) = pos_of(&code, "keep = 1");
  // Upstream's segment for `keep` (line 1, col 6) points at a.ts 11:8.
  let (ol, oc, _) = lookup(map, l, c).unwrap();
  assert_eq!((ol, oc), (11, 8));
  // A JSON string works too.
  let s = compile(input, json!({ "inputSourceMap": upstream.to_string() }));
  assert_eq!(s["map"]["sources"], json!(["a.ts"]));
}

#[test]
fn map_reads_inline_source_mapping_url_when_asked() {
  let upstream =
    json!({ "version": 3, "sources": ["b.ts"], "names": [], "mappings": "AAAA;AACA;AACA" });
  let b64 = base64(upstream.to_string().as_bytes());
  let input = format!(
    "import * as stylex from '@stylexjs/stylex';\nconst k = 1;\nexport const s = stylex.create({{ x: {{ color: 'red' }} }});\n//# sourceMappingURL=data:application/json;charset=utf-8;base64,{b64}\n"
  );
  let out = compile_map(&input, json!({ "inputSourceMap": true }));
  assert_eq!(out["map"]["sources"], json!(["b.ts"]));
  assert!(!code_of(&out).contains("sourceMappingURL"));
  // Without the option the comment stays and the map points at the file itself.
  let plain = compile_map(&input, json!({}));
  assert!(code_of(&plain).contains("sourceMappingURL"));
  assert_eq!(plain["map"]["sources"], json!(["unknown"]));
}

/// Encodes single-source mappings from (generated column, line, column) per line.
fn encode(lines: &[Vec<(i64, i64, i64)>]) -> String {
  fn vlq(out: &mut String, v: i64) {
    let mut v = if v < 0 { ((-v) << 1) | 1 } else { v << 1 };
    loop {
      let mut d = v & 31;
      v >>= 5;
      if v != 0 {
        d |= 32;
      }
      out.push(
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"[d as usize] as char,
      );
      if v == 0 {
        break;
      }
    }
  }
  let mut out = String::new();
  let (mut pl, mut pc) = (0, 0);
  for (i, segs) in lines.iter().enumerate() {
    if i > 0 {
      out.push(';');
    }
    let mut gc = 0;
    for (j, &(g, l, c)) in segs.iter().enumerate() {
      if j > 0 {
        out.push(',');
      }
      vlq(&mut out, g - gc);
      vlq(&mut out, 0);
      vlq(&mut out, l - pl);
      vlq(&mut out, c - pc);
      (gc, pl, pc) = (g, l, c);
    }
  }
  out
}

fn base64(b: &[u8]) -> String {
  const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let mut s = String::new();
  for c in b.chunks(3) {
    let n =
      (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
    for i in 0..4 {
      if i <= c.len() {
        s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
      } else {
        s.push('=');
      }
    }
  }
  s
}

fn out_of(code: &str) -> String {
  code_of(&compile(code, json!({})))
}

const HDR: &str = "import * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({ a: { color: 'red' } });\n";

#[test]
fn hazard_object_at_statement_start_is_parenthesized() {
  let out = out_of(&format!("{HDR}stylex.defaultMarker().x;\n"));
  assert!(out.contains("({\n\"x-default-marker\""), "{out}");
}

#[test]
fn hazard_asi_gets_a_semicolon() {
  let out = out_of(&format!(
    "{HDR}let q = 1\nstylex.props(styles.a).className\n"
  ));
  assert!(out.contains("let q = 1\n;({"), "{out}");
  // A terminated previous statement needs nothing.
  let out = out_of(&format!(
    "{HDR}let q = 1;\nstylex.props(styles.a).className\n"
  ));
  assert!(out.contains("let q = 1;\n({"), "{out}");
  // An if statement whose body is unterminated counts too.
  let out = out_of(&format!("{HDR}if (x) y()\nstylex.props(styles.a)\n"));
  assert!(out.contains("y()\n;({"), "{out}");
  // A block or function declaration ends the statement.
  let out = out_of(&format!("{HDR}function f() {{}}\nstylex.props(styles.a)\n"));
  assert!(out.contains("{}\n({"), "{out}");
}

#[test]
fn hazard_expression_positions_stay_valid() {
  for (src, want) in [
    ("foo(stylex.props(styles.a));", "foo(({"),
    ("export const arr = [stylex.defaultMarker()];", "[{"),
    ("export const o = { m: stylex.defaultMarker() };", "m: {"),
    (
      "export const el = <div x={stylex.defaultMarker()} />;",
      "x={{",
    ),
    (
      "export function f() { return stylex.defaultMarker(); }",
      "return {",
    ),
    (
      "export function f() { throw stylex.defaultMarker(); }",
      "throw {",
    ),
    (
      "export const t = typeof stylex.defaultMarker();",
      "typeof {",
    ),
    ("export const d = stylex.defaultMarker()['x'];", "= {"),
  ] {
    let out = out_of(&format!("{HDR}{src}\n"));
    assert!(out.contains(want), "{src}\n{out}");
  }
}

#[test]
fn hazard_primary_and_comma_checks() {
  // Not used by today's APIs. Checks the classifier the wrapper relies on.
  let out = out_of(&format!(
    "{HDR}export const k = q ? stylex.props(styles.a) : null;\n"
  ));
  assert!(out.contains("q ? ({"), "{out}");
}

const FLOW_LOWERED: &str = "// @flow\nimport * as stylex from '@stylexjs/stylex';\nconst styles = stylex.create({ a: { color: 'red' } });\nexport component Foo(x: number, y?: string = 'q') {\n  return <div {...stylex.props(styles.a)}>{x}</div>;\n}\nexport const after = 1;\n";

/// An upstream map over `text` that shifts every character `dl` lines down and `dc` right.
fn shifted_map(text: &str, dl: i64, dc: i64) -> Value {
  let lines: Vec<Vec<(i64, i64, i64)>> = text
    .split('\n')
    .enumerate()
    .map(|(l, s)| {
      (0..s.len() as i64)
        .map(|c| (c, l as i64 + dl, c + dc))
        .collect()
    })
    .collect();
  json!({ "version": 3, "sources": ["up.js"], "sourcesContent": ["// up"], "names": [], "mappings": encode(&lines) })
}

#[test]
fn map_flow_lowered_chains_with_input_source_map() {
  let up = shifted_map(FLOW_LOWERED, 10, 2);
  let out = compile(
    FLOW_LOWERED,
    json!({ "filename": "/p/a.js", "inputSourceMap": up }),
  );
  let code = code_of(&out);
  assert_eq!(out["map"]["sources"], json!(["up.js"]));
  assert_eq!(out["map"]["sourcesContent"], json!(["// up"]));
  // Output -> lowered -> source -> upstream: each position moves 10 lines and 2 columns.
  for (needle, at) in [
    ("after", (6, 13)),
    ("Foo", (3, 17)),
    ("stylex from", (1, 12)),
  ] {
    let (l, c) = pos_of(&code, needle);
    assert_eq!(
      lookup(&out["map"], l, c).map(|p| (p.0, p.1)),
      Some((at.0 + 10, at.1 + 2)),
      "{needle}"
    );
  }
}

#[test]
fn debug_data_uses_the_input_source_map() {
  let debug = |code: &str, map: Value| {
    let out = compile(
      code,
      json!({ "filename": "/p/build/a.js", "debug": true, "inputSourceMap": map }),
    );
    let code = code_of(&out);
    let tag = code.split("$$css: \"").nth(1).unwrap();
    tag.split('"').next().unwrap().to_string()
  };
  let code = "import * as stylex from '@stylexjs/stylex';\nexport const s = stylex.create({\n  a: { color: 'red' } });\n";
  let mut up = shifted_map(code, 10, 2);
  assert_eq!(debug(code, up.clone()), "build/up.js:13");
  // The map can come from the file's comment.
  let comment = format!(
    "{code}//# sourceMappingURL=data:application/json;base64,{}\n",
    base64(up.to_string().as_bytes())
  );
  assert_eq!(debug(&comment, json!(true)), "build/up.js:13");
  up["sourceRoot"] = json!("../src");
  assert_eq!(debug(code, up.clone()), "src/up.js:13");
  up["sources"] = json!(["<stdin>"]);
  assert_eq!(debug(code, up), "build/a.js:13");
  assert_eq!(debug(code, json!({ "version": 3 })), "build/a.js:3");
}
