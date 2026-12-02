//! Differential test of the front ends: parses each file with SWC and oxc and
//! compares the IR dumps (spans, raw text, comments).
//!
//! cargo run --release --example frontend_diff -- <list-file> [--show N] [--out DIR]
//!
//! The list file has one path per line. Prints a summary and, for the first N
//! mismatches, the first differing lines.

use std::fs;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list = args.first().expect("list file");
    let show: usize = args
        .iter()
        .position(|a| a == "--show")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let out_dir = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .cloned();
    let files: Vec<String> = fs::read_to_string(list)
        .expect("read list")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect();
    let (mut same, mut differ, mut swc_err, mut oxc_err, mut both_err) = (0, 0, 0, 0, 0);
    let mut shown = 0;
    for path in &files {
        let Ok(source) = fs::read_to_string(path) else {
            continue;
        };
        let name = Path::new(path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let swc = stylex_swc_plugin::debug_parse(&source, path, "swc");
        let oxc = std::panic::catch_unwind(|| stylex_swc_plugin::debug_parse(&source, path, "oxc"))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("oxc front end panicked")));
        match (swc, oxc) {
            (Ok(a), Ok(b)) if a == b => same += 1,
            (Ok(a), Ok(b)) => {
                differ += 1;
                if shown < show {
                    shown += 1;
                    let (al, bl): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
                    let first = al
                        .iter()
                        .zip(&bl)
                        .position(|(x, y)| x != y)
                        .unwrap_or(al.len().min(bl.len()));
                    println!("DIFF {path} at line {first}");
                    for i in first.saturating_sub(6)..(first + 4) {
                        println!("  swc| {}", al.get(i).unwrap_or(&""));
                    }
                    for i in first.saturating_sub(6)..(first + 4) {
                        println!("  oxc| {}", bl.get(i).unwrap_or(&""));
                    }
                }
                if let Some(dir) = &out_dir {
                    let _ = fs::create_dir_all(dir);
                    let _ = fs::write(format!("{dir}/{name}.swc.txt"), &a);
                    let _ = fs::write(format!("{dir}/{name}.oxc.txt"), &b);
                }
            }
            (Err(_), Err(_)) => both_err += 1,
            (Err(e), Ok(_)) => {
                swc_err += 1;
                if shown < show {
                    shown += 1;
                    println!("SWC-ONLY-ERROR {path}: {e}");
                }
            }
            (Ok(_), Err(e)) => {
                oxc_err += 1;
                if shown < show {
                    shown += 1;
                    println!("OXC-ONLY-ERROR {path}: {e}");
                }
            }
        }
    }
    println!(
        "files {} identical {same} differ {differ} oxc-only-error {oxc_err} swc-only-error {swc_err} both-error {both_err}",
        files.len()
    );
}
