//! Early errors: the compiler accepts and rejects what it did with the SWC
//! front end (crates/stylex-frontend-oxc/src/early_errors.rs). Each case in
//! support/early_errors.txt is compiled; support/early_errors_swc_verdicts.txt
//! holds the SWC front end's verdict for each case, in order, recorded before
//! SWC was removed.

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

fn compile(dialect: &str, source: &str) -> Result<(), String> {
    let mut options = StyleXTransformOptions::default();
    // Parse every file: these test the parser.
    options
        .additional_options
        .insert("__preParseGate".into(), false.into());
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

/// Input SWC accepts and the oxc front end rejects: oxc's parser gives a
/// different tree for the first two; Babel rejects `new import(...)` too.
const KNOWN_DIFFERENCES: &[&str] = &[
    "class C { constructor(this: C) {} }",
    "interface I { [a: string] }",
    "x = new import('a');",
];

#[test]
fn oxc_accepts_and_rejects_what_swc_did() {
    let cases = cases();
    assert!(cases.len() > 500);
    let verdicts: Vec<bool> = include_str!("support/early_errors_swc_verdicts.txt")
        .lines()
        .map(|line| line == "ok")
        .collect();
    assert_eq!(verdicts.len(), cases.len());
    let mut differences = Vec::new();
    for ((dialect, source), swc) in cases.iter().zip(verdicts) {
        let oxc = compile(dialect, source);
        if (swc != oxc.is_ok()) != KNOWN_DIFFERENCES.contains(&source.as_str()) {
            differences.push(format!(
                "[{dialect}] {source:?}\n  swc ok: {swc}\n  oxc: {oxc:?}"
            ));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
