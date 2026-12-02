//! Early errors: the oxc front end accepts and rejects what the SWC front end
//! does (crates/stylex-frontend-oxc/src/early_errors.rs). Each case in
//! support/early_errors.txt is compiled with both front ends.
#![cfg(all(feature = "frontend-swc", feature = "frontend-oxc"))]

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

fn compile(front_end: &str, dialect: &str, source: &str) -> Result<(), String> {
    let mut options = StyleXTransformOptions::default();
    options
        .additional_options
        .insert("__frontEnd".into(), front_end.into());
    let extension = match dialect.strip_prefix('s') {
        Some(extension) => {
            options
                .additional_options
                .insert("__sourceType".into(), "script".into());
            extension
        }
        None => dialect,
    };
    transform_source(source, &format!("input.{extension}"), &options)
        .map(|_| ())
        .map_err(|error| format!("{error:#}"))
}

fn cases() -> Vec<(String, String)> {
    let mut cases: Vec<(String, String)> = Vec::new();
    for line in include_str!("support/early_errors.txt").lines() {
        match line.split_once('|') {
            Some((dialect, source)) if matches!(dialect, "js" | "ts" | "tsx" | "sjs" | "sts") => {
                cases.push((dialect.into(), source.into()));
            }
            _ if line.starts_with('#') => {}
            _ => {
                let (_, source) = cases.last_mut().expect("a case before a continuation");
                source.push('\n');
                source.push_str(line);
            }
        }
    }
    cases
}

/// Input SWC accepts and the oxc front end rejects, because oxc's parser
/// gives a different tree for it.
const KNOWN_DIFFERENCES: &[&str] = &[
    "class C { constructor(this: C) {} }",
    "interface I { [a: string] }",
];

#[test]
fn oxc_accepts_and_rejects_what_swc_does() {
    let cases = cases();
    assert!(cases.len() > 500);
    let mut differences = Vec::new();
    for (dialect, source) in &cases {
        let swc = compile("swc", dialect, source);
        let oxc = compile("oxc", dialect, source);
        if (swc.is_ok() != oxc.is_ok()) != KNOWN_DIFFERENCES.contains(&source.as_str()) {
            differences.push(format!(
                "[{dialect}] {source:?}\n  swc: {swc:?}\n  oxc: {oxc:?}"
            ));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
