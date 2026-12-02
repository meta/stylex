//! Per-file compile time of the SWC and oxc front ends.
//!
//! cargo run --release --example bench_frontends -- <list-file> [--iters N] [--root DIR] [--csv out.csv]
//!
//! Each file is compiled through `transform_source` with `__frontEnd` set,
//! once to warm up, then N times per front end, interleaved, alternating which
//! runs first. Build with `--features bench-mimalloc` to time with the addon's
//! allocator (the default is the system allocator). Reports the
//! median per file, totals over files both front ends compile, and per-phase
//! time (parse+lower, bind, core, emit). Files are only counted when both
//! front ends succeed and give the same code.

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
    let fes = ["swc", "oxc"];
    let extra: Option<serde_json::Value> = flag("--options").map(|p| {
        serde_json::from_str(&fs::read_to_string(p).expect("options file")).expect("options json")
    });
    let opts = [
        options("swc", &root, extra.as_ref()),
        options("oxc", &root, extra.as_ref()),
    ];
    let mut rows = Vec::new();
    let (mut both_ok, mut differ, mut swc_only, mut oxc_only, mut neither) = (0, 0, 0, 0, 0);
    let mut totals = [0u64; 2];
    let mut phases = [[0u64; 4]; 2];
    let mut bytes = 0usize;
    for path in &files {
        let Ok(source) = fs::read_to_string(path) else {
            continue;
        };
        // Warm up (and check both succeed with the same output).
        let results: Vec<_> = opts
            .iter()
            .map(|o| {
                std::panic::catch_unwind(|| transform_source(&source, path, o))
                    .map_err(|_| anyhow::anyhow!("panic"))
                    .and_then(|r| r)
            })
            .collect();
        phase_timing::take();
        match (&results[0], &results[1]) {
            (Ok(a), Ok(b)) if a.code == b.code => both_ok += 1,
            (Ok(_), Ok(_)) => {
                differ += 1;
                continue;
            }
            (Ok(_), Err(_)) => {
                swc_only += 1;
                continue;
            }
            (Err(_), Ok(_)) => {
                oxc_only += 1;
                continue;
            }
            (Err(e), Err(_)) => {
                neither += 1;
                if std::env::var_os("BENCH_VERBOSE").is_some() {
                    let msg = e.to_string();
                    eprintln!("both-fail {path}: {}", msg.lines().next().unwrap_or(""));
                }
                continue;
            }
        }
        bytes += source.len();
        let mut samples = [Vec::with_capacity(iters), Vec::with_capacity(iters)];
        for iteration in 0..iters {
            // Alternate which front end runs first, so neither always runs
            // on caches the other warmed.
            let order: [usize; 2] = if iteration % 2 == 0 { [0, 1] } else { [1, 0] };
            for i in order {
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
        let m = [median(&mut samples[0]), median(&mut samples[1])];
        totals[0] += m[0];
        totals[1] += m[1];
        rows.push(format!("{path},{},{},{}", source.len(), m[0], m[1]));
    }
    if let Some(csv) = csv {
        fs::write(
            csv,
            format!("file,bytes,swc_ns,oxc_ns\n{}\n", rows.join("\n")),
        )
        .ok();
    }
    println!(
        "files {} compared {both_ok} (bytes {bytes}) differ {differ} swc-only-ok {swc_only} oxc-only-ok {oxc_only} both-fail {neither}",
        files.len()
    );
    for (i, fe) in fes.iter().enumerate() {
        let per = |k: usize| phases[i][k] as f64 / iters as f64 / 1e6;
        println!(
            "{fe}: sum of per-file medians {:.1} ms, mean {:.3} ms/file | phases per pass: parse+lower {:.1} ms, bind {:.1} ms, core {:.1} ms, emit {:.1} ms",
            totals[i] as f64 / 1e6,
            totals[i] as f64 / 1e6 / both_ok.max(1) as f64,
            per(0),
            per(1),
            per(2),
            per(3)
        );
    }
    if totals[0] > 0 {
        println!(
            "oxc/swc total ratio {:.3}",
            totals[1] as f64 / totals[0] as f64
        );
    }
}
