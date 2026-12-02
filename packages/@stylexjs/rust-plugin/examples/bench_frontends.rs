//! Per-file compile time of each front end this build has (`available_parsers`;
//! today only oxc).
//!
//! cargo run --release --example bench_frontends -- <list-file> [--iters N] [--root DIR] [--csv out.csv]
//!
//! Each file is compiled through `transform_source` with `__frontEnd` set,
//! once to warm up, then N times per front end, interleaved, alternating which
//! runs first. Build with `--features bench-mimalloc` to time with the addon's
//! allocator (the default is the system allocator). Reports the
//! median per file, totals over files every front end compiles, and per-phase
//! time (parse, bind, core, emit). With several front ends, files are only
//! counted when all succeed and give the same code.

use std::fs;
use std::time::Instant;

use stylex_swc_plugin::{phase_timing, transform_source, StyleXTransformOptions};

fn options(
    front_end: &str,
    root: &str,
    extra: Option<&serde_json::Value>,
) -> StyleXTransformOptions {
    let mut value = serde_json::json!({
        "dev": false,
        "test": false,
        "unstable_moduleResolution": { "type": "commonJS", "rootDir": root },
    });
    if let (Some(serde_json::Value::Object(extra)), serde_json::Value::Object(base)) =
        (extra, &mut value)
    {
        for (k, v) in extra {
            base.insert(k.clone(), v.clone());
        }
    }
    value["__frontEnd"] = serde_json::Value::String(front_end.into());
    serde_json::from_value(value).expect("options")
}

fn median(v: &mut [u64]) -> u64 {
    v.sort_unstable();
    v[v.len() / 2]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list = args.first().expect("list file");
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let iters: usize = flag("--iters").and_then(|v| v.parse().ok()).unwrap_or(10);
    let root = flag("--root").unwrap_or_else(|| "/".into());
    let csv = flag("--csv");
    let files: Vec<String> = fs::read_to_string(list)
        .expect("list")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect();
    let fes = stylex_swc_plugin::available_parsers();
    let extra: Option<serde_json::Value> = flag("--options").map(|p| {
        serde_json::from_str(&fs::read_to_string(p).expect("options file")).expect("options json")
    });
    let opts: Vec<_> = fes
        .iter()
        .map(|fe| options(fe, &root, extra.as_ref()))
        .collect();
    let n = fes.len();
    let mut rows = Vec::new();
    let (mut compared, mut differ, mut failed) = (0, 0, 0);
    let mut totals = vec![0u64; n];
    let mut phases = vec![[0u64; 4]; n];
    let mut bytes = 0usize;
    for path in &files {
        let Ok(source) = fs::read_to_string(path) else {
            continue;
        };
        // Warm up (and check every front end succeeds with the same output).
        let results: Vec<_> = opts
            .iter()
            .map(|o| {
                std::panic::catch_unwind(|| transform_source(&source, path, o))
                    .map_err(|_| anyhow::anyhow!("panic"))
                    .and_then(|r| r)
            })
            .collect();
        phase_timing::take();
        if let Some(error) = results.iter().find_map(|r| r.as_ref().err()) {
            failed += 1;
            if std::env::var_os("BENCH_VERBOSE").is_some() {
                let msg = error.to_string();
                eprintln!("fail {path}: {}", msg.lines().next().unwrap_or(""));
            }
            continue;
        }
        let codes: Vec<&str> = results
            .iter()
            .map(|r| r.as_ref().expect("checked").code.as_str())
            .collect();
        if codes.iter().any(|code| *code != codes[0]) {
            differ += 1;
            continue;
        }
        compared += 1;
        bytes += source.len();
        let mut samples = vec![Vec::with_capacity(iters); n];
        for iteration in 0..iters {
            // Rotate which front end runs first, so none always runs on caches
            // another warmed.
            for k in 0..n {
                let i = (iteration + k) % n;
                let o = &opts[i];
                let t = Instant::now();
                let _ = transform_source(&source, path, o);
                samples[i].push(t.elapsed().as_nanos() as u64);
                let p = phase_timing::take();
                for k in 0..4 {
                    phases[i][k] += p[k];
                }
            }
        }
        let medians: Vec<u64> = samples.iter_mut().map(|s| median(s)).collect();
        for (total, m) in totals.iter_mut().zip(&medians) {
            *total += m;
        }
        rows.push(format!(
            "{path},{},{}",
            source.len(),
            medians
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ));
    }
    if let Some(csv) = csv {
        let header: Vec<String> = fes.iter().map(|fe| format!("{fe}_ns")).collect();
        fs::write(
            csv,
            format!("file,bytes,{}\n{}\n", header.join(","), rows.join("\n")),
        )
        .ok();
    }
    println!(
        "files {} compared {compared} (bytes {bytes}) differ {differ} failed {failed}",
        files.len()
    );
    for (i, fe) in fes.iter().enumerate() {
        let per = |k: usize| phases[i][k] as f64 / iters as f64 / 1e6;
        println!(
            "{fe}: sum of per-file medians {:.1} ms, mean {:.3} ms/file | phases per pass: parse {:.1} ms, bind {:.1} ms, core {:.1} ms, emit {:.1} ms",
            totals[i] as f64 / 1e6,
            totals[i] as f64 / 1e6 / compared.max(1) as f64,
            per(0),
            per(1),
            per(2),
            per(3)
        );
    }
}
