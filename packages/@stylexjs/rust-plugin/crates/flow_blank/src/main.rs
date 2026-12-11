//! flow_blank CLI.
//!
//!   flow_blank blank <file>            print blanked source
//!   flow_blank fastcheck <list>        the oxc fast path vs Flow's parser, byte for byte
//!   flow_blank lower <file> [parse]    print the lowered splice text (or the parse text);
//!                                      env LOWER_ENUMS=1, REACT_19=1 set those options

use flow_blank::Options;

fn opts_from_env() -> Options {
    Options { remove_uninitialized_class_fields: std::env::var("BABEL7_FIELDS").is_ok(), ..Options::default() }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("lower") => {
            // flow_blank lower <file> [parse]: print the splice text (or the parse text)
            let src = std::fs::read_to_string(&args[2]).unwrap();
            let lopts = Options {
                lower_enums: std::env::var("LOWER_ENUMS").is_ok(),
                react_19: std::env::var("REACT_19").is_ok(),
                ..Options::default()
            };
            match flow_blank::prepare_with(&src, lopts) {
                Ok(p) => {
                    let text = if args.get(3).map(|s| s.as_str()) == Some("parse") {
                        p.parse
                    } else {
                        p.splice.unwrap_or(src)
                    };
                    print!("{text}");
                    for i in &p.internal {
                        eprintln!("internal: {i}");
                    }
                    for (k, at) in &p.unsupported {
                        eprintln!("unsupported: {k} at {at}");
                    }
                }
                Err(e) => {
                    eprintln!("{}", e.join("\n"));
                    std::process::exit(1);
                }
            }
        }
        Some("fastcheck") => {
            // flow_blank fastcheck <list>: the oxc fast path against Flow's parser, file by file.
            let list = std::fs::read_to_string(&args[2]).unwrap();
            let (mut n, mut fast, mut same, mut refs_same, mut slow_err) = (0, 0, 0, 0, 0);
            let mut shown = 0;
            for path in list.lines().filter(|l| !l.is_empty()) {
                let Ok(src) = std::fs::read_to_string(path) else { continue };
                n += 1;
                let Some(f) = flow_blank::fast_prepare(&src) else { continue };
                fast += 1;
                match flow_blank::prepare_flow_parser(&src, Options::default()) {
                    Err(e) => {
                        slow_err += 1;
                        if shown < 10 {
                            shown += 1;
                            println!("SLOW-ERR {path}: {}", e.join(" | "));
                        }
                    }
                    Ok(s) => {
                        let text = s.splice.is_none() && s.parse == f.parse;
                        if text {
                            same += 1;
                        } else if shown < 10 {
                            shown += 1;
                            let at = s.parse.bytes().zip(f.parse.bytes()).position(|(a, b)| a != b).unwrap_or(0);
                            let lo = at.saturating_sub(40);
                            let show = |t: &str| t.get(lo..(at + 40).min(t.len())).unwrap_or("").replace('\n', "⏎");
                            println!("TEXT {path} @{at}\n  flow: {:?}\n  fast: {:?}", show(&s.parse), show(&f.parse));
                        }
                        if s.type_refs == f.type_refs {
                            refs_same += 1;
                        } else if shown < 10 {
                            shown += 1;
                            let a: std::collections::BTreeSet<_> = s.type_refs.iter().collect();
                            let b: std::collections::BTreeSet<_> = f.type_refs.iter().collect();
                            println!(
                                "REFS {path}: flow-only {:?} fast-only {:?}",
                                a.difference(&b).collect::<Vec<_>>(),
                                b.difference(&a).collect::<Vec<_>>()
                            );
                        }
                    }
                }
            }
            println!(
                "{{\"files\":{n},\"fast\":{fast},\"text_same\":{same},\"refs_same\":{refs_same},\"flow_errors\":{slow_err}}}"
            );
            if same != fast || refs_same != fast || slow_err != 0 {
                std::process::exit(1);
            }
        }
        Some("blank") => {
            let src = std::fs::read_to_string(&args[2]).unwrap();
            match flow_blank::blank_with(&src, opts_from_env()) {
                Ok(out) => {
                    print!("{}", out.code);
                    for (k, off) in &out.unsupported {
                        eprintln!("unsupported {k} at byte {off}");
                    }
                    for m in &out.internal {
                        eprintln!("internal: {m}");
                    }
                }
                Err(errs) => {
                    eprintln!("flow parse error: {errs:?}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("usage: flow_blank blank|fastcheck|lower ...");
            std::process::exit(2);
        }
    }
}
