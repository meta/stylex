//! Whole-transform Flow differential: transforms each file with the SWC
//! front end and the oxc front end and compares the code, source map,
//! metadata, errors and warnings byte for byte, under a few option sets.
//!
//! cargo run --release --example flow_transform_diff -- <list-file> [--show N]
//!
//! Prints counts per outcome and the oxc front end's SWC Flow fallbacks.

use std::collections::BTreeMap;

use serde_json::{json, Value};

fn run(source: &str, filename: &str, options: &Value, parser: &str) -> Result<String, String> {
    let mut options = options.clone();
    options["parser"] = json!(parser);
    let options = serde_json::from_value::<stylex_swc_plugin::StyleXTransformOptions>(options)
        .map_err(|e| e.to_string())?;
    match std::panic::catch_unwind(|| {
        stylex_swc_plugin::transform_source(source, filename, &options)
    }) {
        Ok(Ok(output)) => Ok(format!(
            "{}\n--map {}\n--meta {:?}\n--errors {:?}\n--warnings {:?}",
            output.code,
            output.source_map.map(|m| m.to_string()).unwrap_or_default(),
            output.metadata_stylex,
            output.errors,
            output.warnings
        )),
        Ok(Err(error)) => Err(format!("{error:#}")),
        Err(_) => Err("panic".into()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list = args.first().expect("list file");
    let show: usize = args
        .iter()
        .position(|a| a == "--show")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let option_sets = [
        json!({"sourceMaps": true, "__verifyOutput": true}),
        json!({"sourceMaps": true, "runtimeInjection": true, "dev": true, "__verifyOutput": true,
               "unstable_moduleResolution": {"type": "haste"}}),
        json!({"sourceMaps": true, "sxPropName": "sx", "enableDebugClassNames": true,
               "__verifyOutput": true, "__guidedEmit": false}),
    ];
    let files: Vec<String> = std::fs::read_to_string(list)
        .expect("read list")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut shown = 0;
    let fallbacks_before = stylex_swc_plugin::flow_fallbacks();
    for path in &files {
        let Ok(source) = std::fs::read_to_string(path) else {
            continue;
        };
        let filename = if path.ends_with(".js") {
            path.clone()
        } else {
            format!("{path}.js")
        };
        for options in &option_sets {
            let swc = run(&source, &filename, options, "swc");
            let oxc = run(&source, &filename, options, "oxc");
            let outcome = match (&swc, &oxc) {
                (Ok(a), Ok(b)) if a == b => "same output",
                (Err(a), Err(b)) if a == b => "same error",
                (Err(_), Err(_)) => "both error, messages differ",
                (Ok(_), Ok(_)) => "output differs",
                (Ok(_), Err(_)) => "only oxc errors",
                (Err(_), Ok(_)) => "only SWC errors",
            };
            *counts.entry(outcome).or_default() += 1;
            if !outcome.starts_with("same") && shown < show {
                shown += 1;
                println!("{outcome}: {path} {options}");
                match (&swc, &oxc) {
                    (Ok(a), Ok(b)) => {
                        let (al, bl): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
                        let first = al.iter().zip(&bl).position(|(x, y)| x != y).unwrap_or(0);
                        for i in first.saturating_sub(2)..(first + 3) {
                            println!(
                                "  swc| {}",
                                al.get(i)
                                    .unwrap_or(&"")
                                    .chars()
                                    .take(200)
                                    .collect::<String>()
                            );
                        }
                        for i in first.saturating_sub(2)..(first + 3) {
                            println!(
                                "  oxc| {}",
                                bl.get(i)
                                    .unwrap_or(&"")
                                    .chars()
                                    .take(200)
                                    .collect::<String>()
                            );
                        }
                    }
                    _ => {
                        println!("  swc: {:?}", swc.as_ref().map(|s| s.len()));
                        println!("  oxc: {:?}", oxc.as_ref().map(|s| s.len()));
                    }
                }
            }
        }
    }
    println!("files {} option sets {}", files.len(), option_sets.len());
    for (outcome, count) in counts {
        println!("{count:6} {outcome}");
    }
    println!(
        "flow fallbacks to SWC {}",
        stylex_swc_plugin::flow_fallbacks() - fallbacks_before
    );
}
