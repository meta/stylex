//! Deeply nested input through both front ends, each compile in its own
//! process so that a stack overflow fails the test instead of the runner.
//! The default build checks that the oxc front end accepts and rejects what
//! SWC does, with the same message; the oxc-only build checks that it rejects
//! with SWC's nesting message and never crashes.

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

const CHILD: &str = "STYLEX_RESOURCE_LIMIT_CASE";
/// Far past every budget, and past the oxc front end's pre-parse bound.
const DEEP: usize = 40_000;
/// Past every budget, for cases whose SWC parse is slow in debug builds.
const DEEP_SLOW: usize = 12_000;
/// Within SWC's budgets.
const SHALLOW: usize = 400;

fn source(case: &str, n: usize) -> (String, &'static str) {
    let js = |source: String| (source, "js");
    let ts = |source: String| (source, "ts");
    let tsx = |source: String| (source, "tsx");
    match case {
        "parens" => js(format!("const x={}1{};", "(".repeat(n), ")".repeat(n))),
        "member" => js(format!("const x=a{};", ".x".repeat(n))),
        "optional-member" => js(format!("const x=a{};", "?.x".repeat(n))),
        "call" => js(format!("const x=a{};", "()".repeat(n))),
        "plus" => js(format!("const x=a{};", "+a".repeat(n))),
        "blocks" => js(format!("{}{}", "{".repeat(n), "}".repeat(n))),
        "arrays" => js(format!("const x={}{};", "[".repeat(n), "]".repeat(n))),
        "objects" => js(format!("const x={}1{};", "{a:".repeat(n), "}".repeat(n))),
        "arrows" => js(format!("const x={}1;", "()=>".repeat(n))),
        "arrow-bodies" => js(format!("const x={}{};", "()=>{".repeat(n), "}".repeat(n))),
        "functions" => js(format!("{}{}", "function f(){".repeat(n), "}".repeat(n))),
        "classes" => js(format!("{}{}", "class A{m(){".repeat(n), "}}".repeat(n))),
        "conditionals" => js(format!("const x={}c;", "a?b:".repeat(n))),
        "conditional-members" => js(format!("const x={}c;", "a?b.default:".repeat(n))),
        "assignments" => js(format!("{}=1;", vec!["a"; n].join("="))),
        "unary" => js(format!("const x={}a;", "!".repeat(n))),
        "new" => js(format!("const x={}a;", "new ".repeat(n))),
        "templates" => js(format!("x={}a{};", "`${".repeat(n), "}`".repeat(n))),
        "tagged-templates" => js(format!("const x=a{};", "``".repeat(n))),
        "ifs" => js(format!("{}x;", "if(a)".repeat(n))),
        "else-ifs" => js(format!("if(a)x;{}x;", "else if(a)x;".repeat(n))),
        "labels" => js(format!(
            "{}x;",
            (0..n).map(|i| format!("l{i}:")).collect::<String>()
        )),
        "patterns" => js(format!("const {}a{}=x;", "[".repeat(n), "]".repeat(n))),
        "jsx" => js(format!(
            "const x={}{};",
            "<div>".repeat(n),
            "</div>".repeat(n)
        )),
        "jsx-containers" => js(format!(
            "const x={}{};",
            "<a>{".repeat(n),
            "}</a>".repeat(n)
        )),
        "jsx-members" => js(format!("const x=<A{}/>;", ".A".repeat(n))),
        "ts-generics" => ts(format!("type T={}1{};", "Array<".repeat(n), ">".repeat(n))),
        "ts-generic-lists" => ts(format!("type T={}1{};", "Map<K,".repeat(n), ">".repeat(n))),
        "ts-conditional-types" => ts(format!("type T={}c;", "A extends B?C:".repeat(n))),
        "ts-function-types" => ts(format!("type T={}c;", "()=>".repeat(n))),
        "ts-tuples" => ts(format!("type T={}c{};", "[".repeat(n), "]".repeat(n))),
        "ts-object-types" => ts(format!("type T={}c{};", "{a:".repeat(n), "}".repeat(n))),
        "ts-casts" => ts(format!("x=a{};", " as T".repeat(n))),
        "ts-qualified-names" => ts(format!("let x: A{};", ".B".repeat(n))),
        "tsx-generics" => tsx(format!("type T={}1{};", "Array<".repeat(n), ">".repeat(n))),
        // Flow types Flow's parser recurses on and the pre-parse scan does
        // not count (`??` lexes as one operator).
        "flow-maybe" => js(format!("const x: {}T = 1;", "?".repeat(n))),
        "flow-renders" => js(format!("type T = {}x;", "renders ".repeat(n))),
        _ => panic!("unknown case {case}"),
    }
}

const CASES: &[&str] = &[
    "parens",
    "member",
    "optional-member",
    "call",
    "plus",
    "blocks",
    "arrays",
    "objects",
    "arrows",
    "arrow-bodies",
    "functions",
    "classes",
    "conditionals",
    "conditional-members",
    "assignments",
    "unary",
    "new",
    "templates",
    "tagged-templates",
    "ifs",
    "else-ifs",
    "labels",
    "patterns",
    "jsx",
    "jsx-containers",
    "jsx-members",
    "ts-generics",
    "ts-generic-lists",
    "ts-conditional-types",
    "ts-function-types",
    "ts-tuples",
    "ts-object-types",
    "ts-casts",
    "ts-qualified-names",
    "tsx-generics",
];

/// Compiles one case in this process and prints the outcome. Runs only in a
/// child process the tests below start.
#[test]
fn child() {
    let Ok(spec) = std::env::var(CHILD) else {
        return;
    };
    let mut parts = spec.split('|');
    let (front_end, case, n) = (
        parts.next().unwrap(),
        parts.next().unwrap(),
        parts.next().unwrap().parse().unwrap(),
    );
    let (source, extension) = source(case, n);
    let mut options = StyleXTransformOptions::default();
    options
        .additional_options
        .insert("__frontEnd".into(), front_end.into());
    let outcome = match transform_source(&source, &format!("input.{extension}"), &options) {
        Ok(_) => "ok".to_owned(),
        Err(error) => format!(
            "error {}",
            format!("{error:#}").lines().next().unwrap_or("")
        ),
    };
    println!("OUTCOME {outcome}");
}

/// Compiles `case` at nesting `n` with `front_end` in a child process.
fn outcome(front_end: &str, case: &str, n: usize) -> String {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, format!("{front_end}|{case}|{n}"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{front_end} crashed on {case} at {n}: {:?}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
        .lines()
        .find_map(|line| line.split_once("OUTCOME ").map(|(_, outcome)| outcome))
        .unwrap_or_else(|| panic!("no outcome for {front_end} {case} {n}:\n{stdout}"))
        .to_owned()
}

fn check(cases: &[&str]) {
    for case in cases {
        let deep = if matches!(*case, "else-ifs" | "labels") {
            DEEP_SLOW
        } else {
            DEEP
        };
        for n in [SHALLOW, deep] {
            let oxc = outcome("oxc", case, n);
            if cfg!(feature = "frontend-swc") {
                let swc = outcome("swc", case, n);
                assert_eq!(oxc, swc, "{case} at {n}");
            } else if n == deep {
                assert!(
                    oxc.starts_with("error ") && oxc.contains("Expected bounded syntax"),
                    "{case} at {n}: {oxc}"
                );
            }
        }
    }
}

#[test]
fn expressions_stay_within_the_stack() {
    check(&CASES[..10]);
}

#[test]
fn statements_and_operators_stay_within_the_stack() {
    check(&CASES[10..23]);
}

#[test]
fn jsx_and_types_stay_within_the_stack() {
    check(&CASES[23..]);
}

/// Flow's parser has its own stack guard (crates/flow-parser/src/depth.rs):
/// past it, a Flow file gets the resource-limit error (and, in the default
/// build, SWC's answer) instead of overflowing the stack.
#[test]
fn flow_types_stay_within_the_stack() {
    for case in ["flow-maybe", "flow-renders"] {
        let oxc = outcome("oxc", case, 4_000_000);
        if !cfg!(feature = "frontend-swc") {
            assert!(
                oxc.starts_with("error ") && oxc.contains("Expected bounded syntax"),
                "{case}: {oxc}"
            );
        }
    }
}
