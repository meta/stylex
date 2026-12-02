//! Flow differential test: parses each file with the SWC Flow parser and with
//! the oxc front end (Flow's parser, blanking, oxc) and compares the IR with
//! the type syntax SWC keeps stripped (spans, raw text and binding-free
//! structure), and separately the comment tables.
//!
//! cargo run --release --example flow_diff -- <list-file> [--show N] [--out DIR]
//!
//! With `--bind`, also compares binding as `frontend_diff --bind` does.

use std::collections::BTreeMap;
use std::fs;

fn first_difference(a: &str, b: &str) -> (usize, Vec<String>) {
    let (al, bl): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
    let first = al
        .iter()
        .zip(&bl)
        .position(|(x, y)| x != y)
        .unwrap_or(al.len().min(bl.len()));
    let mut lines = Vec::new();
    for i in first.saturating_sub(8)..(first + 4) {
        lines.push(format!("  swc| {}", al.get(i).unwrap_or(&"")));
    }
    for i in first.saturating_sub(8)..(first + 4) {
        lines.push(format!("  oxc| {}", bl.get(i).unwrap_or(&"")));
    }
    (first, lines)
}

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
    let bind = args.iter().any(|a| a == "--bind");
    let files: Vec<String> = fs::read_to_string(list)
        .expect("read list")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut shown = 0;
    let fallbacks_before = stylex_swc_plugin::flow_fallbacks();
    for path in &files {
        let Ok(source) = fs::read_to_string(path) else {
            continue;
        };
        // Every non-TypeScript file is Flow.
        let filename = if path.ends_with(".js") {
            path.clone()
        } else {
            format!("{path}.js")
        };
        let swc = stylex_swc_plugin::debug_parse_flow(&source, &filename, "swc");
        let before = stylex_swc_plugin::flow_fallbacks();
        let oxc = std::panic::catch_unwind(|| {
            stylex_swc_plugin::debug_parse_flow(&source, &filename, "oxc")
        })
        .unwrap_or_else(|_| Err(anyhow::anyhow!("oxc front end panicked")));
        if stylex_swc_plugin::flow_fallbacks() > before {
            *counts.entry("oxc fell back to SWC").or_default() += 1;
        }
        let outcome = match (&swc, &oxc) {
            (Ok((a, ac)), Ok((b, bc))) if a == b && ac == bc => "identical",
            // The emitter reads only the comments' ranges (which comments
            // exist and where), never where they are keyed.
            (Ok((a, ac)), Ok((b, bc))) if a == b && comment_ranges(ac) == comment_ranges(bc) => {
                "identical (comments keyed elsewhere)"
            }
            (Ok((a, _)), Ok((b, _))) if a == b => "IR identical, comments differ",
            (Ok(_), Ok(_)) => "IR differs",
            (Err(_), Err(_)) => "both reject",
            (Err(_), Ok(_)) => "only SWC rejects",
            (Ok(_), Err(_)) => "only oxc rejects",
        };
        *counts.entry(outcome).or_default() += 1;
        if !outcome.starts_with("identical") && outcome != "both reject" && shown < show {
            shown += 1;
            println!("{outcome}: {path}");
            match (&swc, &oxc) {
                (Ok((a, ac)), Ok((b, bc))) => {
                    let (first, lines) = if a != b {
                        first_difference(a, b)
                    } else {
                        first_difference(ac, bc)
                    };
                    println!("  at line {first}");
                    for line in lines {
                        println!("{line}");
                    }
                }
                (Err(e), _) | (_, Err(e)) => println!("  {e:#}"),
            }
        }
        if let (Some(dir), Ok((a, ac)), Ok((b, bc))) = (&out_dir, &swc, &oxc) {
            if !outcome.starts_with("identical") {
                let name = path.replace('/', "_");
                let _ = fs::create_dir_all(dir);
                let _ = fs::write(format!("{dir}/{name}.swc.txt"), format!("{a}{ac}"));
                let _ = fs::write(format!("{dir}/{name}.oxc.txt"), format!("{b}{bc}"));
            }
        }
        if bind {
            let swc = stylex_swc_plugin::debug_bind(&source, &filename, "swc");
            let oxc = stylex_swc_plugin::debug_bind(&source, &filename, "oxc");
            let outcome = match (swc, oxc) {
                (Ok((a, _)), Ok((b, _))) => {
                    let (pa, pb) = partitions(&a, &b);
                    if pa == pb {
                        "bind: same partition"
                    } else {
                        "bind: partition differs"
                    }
                }
                _ => "bind: a side failed",
            };
            *counts.entry(outcome).or_default() += 1;
        }
    }
    println!("files {}", files.len());
    for (outcome, count) in counts {
        println!("{count:6} {outcome}");
    }
    println!(
        "flow fallbacks to SWC {}",
        stylex_swc_plugin::flow_fallbacks() - fallbacks_before
    );
}

type Items = Vec<(String, &'static str, usize)>;

/// The comments of a dump without their keys: `kind span text`, sorted.
fn comment_ranges(dump: &str) -> Vec<&str> {
    let mut ranges: Vec<&str> = dump
        .lines()
        .filter_map(|line| {
            line.split_once(' ')
                .and_then(|(_, rest)| rest.split_once(' '))
        })
        .map(|(_, rest)| rest)
        .collect();
    ranges.sort_unstable();
    ranges.dedup();
    ranges
}

/// The binding partitions of two sides over the nodes both have: SWC keeps
/// nodes in type syntax that the oxc front end blanked. Classes are
/// renumbered in order of first appearance over the shared nodes.
fn partitions(
    a: &Items,
    b: &Items,
) -> (
    Vec<(String, &'static str, usize)>,
    Vec<(String, &'static str, usize)>,
) {
    let keys_a: std::collections::HashSet<&String> = a.iter().map(|(k, _, _)| k).collect();
    let keys_b: std::collections::HashSet<&String> = b.iter().map(|(k, _, _)| k).collect();
    let shared = |items: &Items, other: &std::collections::HashSet<&String>| {
        let mut renumber: BTreeMap<usize, usize> = BTreeMap::new();
        items
            .iter()
            .filter(|(key, _, _)| other.contains(key))
            .map(|(key, role, class)| {
                let next = renumber.len();
                let class = *renumber.entry(*class).or_insert(next);
                (key.clone(), *role, class)
            })
            .collect::<Vec<_>>()
    };
    (shared(a, &keys_b), shared(b, &keys_a))
}
