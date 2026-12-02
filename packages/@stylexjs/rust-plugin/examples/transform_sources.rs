//! Runs `transform_source` over a JSONL of `{source, options, filename?}`
//! records (from `stylex_frontend_oxc`'s `extract_babel_sources` example).
//! Used to fill the print corpus: set `STYLEX_CAPTURE_PRINT` and every node
//! the emitter prints is captured. With `STYLEX_FRONT_END=oxc`, it also
//! exercises the oxc front end.
//!
//! cargo run --release --example transform_sources -- <sources.jsonl> [--compare]
//!
//! `--compare` transforms each record with both front ends and counts the
//! records whose output code differs.

use serde_json::{json, Value};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().expect("sources.jsonl");
    let compare = args.iter().any(|a| a == "--compare");
    let text = std::fs::read_to_string(path).expect("read");
    let (mut ok, mut failed, mut same, mut differ) = (0, 0, 0, 0);
    let run = |source: &str, filename: &str, options: &Value, front_end: Option<&str>| {
        let mut options = options.clone();
        if let Some(front_end) = front_end {
            options["__frontEnd"] = json!(front_end);
        }
        let options =
            serde_json::from_value::<stylex_swc_plugin::StyleXTransformOptions>(options).ok()?;
        std::panic::catch_unwind(|| stylex_swc_plugin::transform_source(source, filename, &options))
            .ok()?
            .ok()
    };
    for line in text.lines() {
        let record: Value = serde_json::from_str(line).expect("json");
        let source = record["source"].as_str().unwrap_or("");
        let mut options = record["options"].clone();
        if !options.is_object() {
            options = json!({});
        }
        let filename = options
            .get("filename")
            .and_then(Value::as_str)
            .unwrap_or("/stylex/packages/TestTheme.stylex.js")
            .to_owned();
        if options.get("unstable_moduleResolution").is_none() {
            options["unstable_moduleResolution"] = json!({ "type": "haste" });
        }
        if compare {
            let swc = run(source, &filename, &options, Some("swc"));
            let oxc = run(source, &filename, &options, Some("oxc"));
            match (swc, oxc) {
                (Some(a), Some(b)) if a.code == b.code => same += 1,
                (None, None) => failed += 1,
                _ => differ += 1,
            }
        } else if run(source, &filename, &options, None).is_some() {
            ok += 1;
        } else {
            failed += 1;
        }
    }
    if compare {
        println!("same {same} differ {differ} both-failed {failed}");
    } else {
        println!("ok {ok} failed {failed}");
    }
}
