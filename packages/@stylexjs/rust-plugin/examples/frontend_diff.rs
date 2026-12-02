//! Differential test of the front ends: parses each file with SWC and oxc and
//! compares the IR dumps (spans, raw text, comments).
//!
//! cargo run --release --example frontend_diff -- <list-file> [--show N] [--out DIR]
//!
//! The list file has one path per line. Prints a summary and, for the first N
//! mismatches, the first differing lines.
//!
//! With `--bind`, compares binding instead: each file is parsed and bound as a
//! transform does, by SWC (parser and resolver) and by oxc (lowering with the
//! binder, SWC's resolver only for what the binder leaves). Every identifier
//! and every node with a context is matched by kind, span and name, and the
//! two context partitions must be equal, with empty, unresolved and top-level
//! contexts in the same places.

use std::fs;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list = args.first().expect("list file");
    if args.iter().any(|a| a == "--bind") {
        let show: usize = args
            .iter()
            .position(|a| a == "--show")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(10);
        bind_mode(list, show);
        return;
    }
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
    // A gate: any difference, or a file only one front end accepts, fails.
    if differ + oxc_err + swc_err > 0 {
        std::process::exit(1);
    }
}

type Items = Vec<(String, &'static str, usize)>;

/// Differences between two bindings of the same file: items both have whose
/// role or class differs, and the keys only one side has.
fn compare_binding(swc: &Items, oxc: &Items) -> (Vec<String>, usize, usize) {
    use std::collections::HashMap;
    let oxc_by_key: HashMap<&str, (&str, usize)> = oxc
        .iter()
        .map(|(key, role, class)| (key.as_str(), (*role, *class)))
        .collect();
    let swc_keys: std::collections::HashSet<&str> =
        swc.iter().map(|(k, _, _)| k.as_str()).collect();
    let mut s2o: HashMap<usize, (usize, &str)> = HashMap::new();
    let mut o2s: HashMap<usize, (usize, &str)> = HashMap::new();
    let mut diffs = Vec::new();
    let mut only_swc = 0;
    for (key, role, class) in swc {
        let Some(&(orole, oclass)) = oxc_by_key.get(key.as_str()) else {
            only_swc += 1;
            continue;
        };
        if *role != orole {
            diffs.push(format!("{key}: swc {role}, oxc {orole}"));
            continue;
        }
        if *role == "empty" {
            continue;
        }
        match s2o.get(class) {
            Some(&(o, first)) if o != oclass => {
                diffs.push(format!("{key}: split from {first} (same SWC context)"));
                continue;
            }
            Some(_) => {}
            None => {
                s2o.insert(*class, (oclass, key));
            }
        }
        match o2s.get(&oclass) {
            Some(&(s, first)) if s != *class => {
                diffs.push(format!("{key}: merged with {first} (same oxc context)"));
            }
            Some(_) => {}
            None => {
                o2s.insert(oclass, (*class, key));
            }
        }
    }
    let only_oxc = oxc
        .iter()
        .filter(|(k, _, _)| !swc_keys.contains(k.as_str()))
        .count();
    (diffs, only_swc, only_oxc)
}

fn bind_mode(list: &str, show: usize) {
    use std::collections::BTreeMap;
    let files: Vec<String> = fs::read_to_string(list)
        .expect("read list")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_owned)
        .collect();
    let mut how_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut identical, mut differ, mut swc_err, mut oxc_err) = (0, 0, 0, 0);
    let (mut items, mut diff_items, mut only_swc, mut only_oxc) = (0, 0, 0, 0);
    let mut roles: BTreeMap<&str, usize> = BTreeMap::new();
    let mut shown = 0;
    for path in &files {
        let Ok(source) = fs::read_to_string(path) else {
            continue;
        };
        let swc = stylex_swc_plugin::debug_bind(&source, path, "swc");
        let oxc = std::panic::catch_unwind(|| stylex_swc_plugin::debug_bind(&source, path, "oxc"))
            .unwrap_or_else(|_| Err(anyhow::anyhow!("oxc front end panicked")));
        let (swc, (oxc, how)) = match (swc, oxc) {
            (Ok((swc, _)), Ok(oxc)) => (swc, oxc),
            (Err(_), _) => {
                swc_err += 1;
                continue;
            }
            (_, Err(e)) => {
                oxc_err += 1;
                if shown < show {
                    shown += 1;
                    println!("OXC-ERROR {path}: {e}");
                }
                continue;
            }
        };
        *how_counts.entry(how).or_default() += 1;
        if how == "flow-fallback" {
            continue;
        }
        let (diffs, a, b) = compare_binding(&swc, &oxc);
        items += swc.len();
        for (_, role, _) in &swc {
            *roles.entry(role).or_default() += 1;
        }
        diff_items += diffs.len();
        only_swc += a;
        only_oxc += b;
        if diffs.is_empty() && a == 0 && b == 0 {
            identical += 1;
        } else {
            differ += 1;
            if shown < show {
                shown += 1;
                println!(
                    "DIFF {path} ({how}): {} items differ, {a} only in SWC, {b} only in oxc",
                    diffs.len()
                );
                for d in diffs.iter().take(5) {
                    println!("  {d}");
                }
                if a + b > 0 {
                    let oxc_keys: std::collections::HashSet<&str> =
                        oxc.iter().map(|(k, _, _)| k.as_str()).collect();
                    let swc_keys: std::collections::HashSet<&str> =
                        swc.iter().map(|(k, _, _)| k.as_str()).collect();
                    for (k, _, _) in swc
                        .iter()
                        .filter(|(k, _, _)| !oxc_keys.contains(k.as_str()))
                        .take(3)
                    {
                        println!("  only SWC: {k}");
                    }
                    for (k, _, _) in oxc
                        .iter()
                        .filter(|(k, _, _)| !swc_keys.contains(k.as_str()))
                        .take(3)
                    {
                        println!("  only oxc: {k}");
                    }
                }
            }
        }
    }
    println!(
        "files {} compared {} identical {identical} differ {differ} swc-error {swc_err} oxc-error {oxc_err}",
        files.len(),
        identical + differ
    );
    println!("how oxc bound: {how_counts:?} (flow-fallback files are not compared)");
    println!(
        "items {items} {roles:?} differing {diff_items} only-in-swc {only_swc} only-in-oxc {only_oxc}"
    );
    if differ + diff_items + only_swc + only_oxc > 0 {
        std::process::exit(1);
    }
}
