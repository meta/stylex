/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// The public Rust entry point must not overflow small threads on deep input.

use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

fn run_on_small_thread(prefix: String, stack: usize) -> Result<usize, String> {
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let source = format!(
                "import * as stylex from '@stylexjs/stylex';\n{prefix}\nexport const s = stylex.create({{a:{{color:'red'}}}});"
            );
            transform_source(&source, "small-stack.js", &StyleXTransformOptions::default())
                .map(|output| output.metadata_stylex.len())
                .map_err(|error| format!("{error:#}"))
        })
        .unwrap()
        .join()
        .expect("the transform must not overflow its caller's stack")
}

#[test]
fn deep_parentheses_compile_on_a_512_kib_thread() {
    let prefix = format!("const x = {}1{};", "(".repeat(1000), ")".repeat(1000));
    assert_eq!(run_on_small_thread(prefix, 512 * 1024), Ok(1));
}

#[test]
fn deep_arrows_compile_on_a_2_mib_thread() {
    let prefix = format!("const x = {}1;", "() => ".repeat(1000));
    assert_eq!(run_on_small_thread(prefix, 2 * 1024 * 1024), Ok(1));
}

/// Deep calls, member chains, patterns and blocks on a default-size test thread.
#[test]
fn deep_calls_members_patterns_and_blocks_compile_on_a_2_mib_thread() {
    let stack = 2 * 1024 * 1024;
    for prefix in [
        format!("const x = a{};", "()".repeat(1000)),
        format!("const x = a{};", ".b".repeat(1000)),
        format!(
            "const {}c{} = theme;",
            "{ outer: ".repeat(500),
            " }".repeat(500)
        ),
        format!("{}const y = 1;{}", "{".repeat(1000), "}".repeat(1000)),
    ] {
        let shape = prefix[..prefix.len().min(24)].to_owned();
        assert_eq!(run_on_small_thread(prefix, stack), Ok(1), "{shape}");
    }
}

#[test]
fn over_limit_input_fails_catchably_on_a_small_thread() {
    let prefix = format!("const x = {}1{};", "(".repeat(20_000), ")".repeat(20_000));
    let result = run_on_small_thread(prefix, 512 * 1024);
    assert!(result.is_err(), "{result:?}");
}

const DEEP_OPTIONS_CHILD: &str = "STYLEX_DEEP_OPTIONS_CHILD";

/// Compiles with deeply nested option data on a 512 KiB thread and prints the
/// outcome. Runs only in the child process the next test starts (an overflow
/// aborts the process).
#[test]
fn deep_options_child() {
    let Ok(spec) = std::env::var(DEEP_OPTIONS_CHILD) else {
        return;
    };
    // `<levels>:<thread stack bytes>`
    let (levels, stack) = spec.split_once(':').unwrap();
    let (levels, stack): (usize, usize) = (levels.parse().unwrap(), stack.parse().unwrap());
    let mut deep = serde_json::Value::Null;
    for _ in 0..levels {
        deep = serde_json::Value::Array(vec![deep]);
    }
    let mut options = StyleXTransformOptions::default();
    options.additional_options.insert("unused".into(), deep);
    let (result, options) = std::thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let result = transform_source("export const x=1;", "deep-options.js", &options)
                .map(|output| output.code)
                .map_err(|error| format!("{error:#}"));
            (result, options)
        })
        .unwrap()
        .join()
        .unwrap();
    // The nested value is freed recursively: leave it to the process exit.
    std::mem::forget(options);
    println!("OUTCOME {result:?}");
}

fn deep_options_outcome(levels: usize, stack: usize) {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "deep_options_child",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(DEEP_OPTIONS_CHILD, format!("{levels}:{stack}"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "the transform overflowed: {:?}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("OUTCOME Ok(\"export const x=1;\")"),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn deep_option_data_does_not_overflow_a_512_kib_thread() {
    deep_options_outcome(3000, 512 * 1024);
}

/// Option data the cache keeps (63 levels) on a thread with little stack.
#[test]
fn cached_option_data_does_not_overflow_a_64_kib_thread() {
    deep_options_outcome(63, 64 * 1024);
}

const DEEP_HOST_CHILD: &str = "STYLEX_DEEP_HOST_CHILD";

/// A resolver that owns deeply nested data, freed recursively when dropped.
#[derive(Debug)]
struct DeepResolver(#[allow(dead_code)] serde_json::Value);

impl stylex_swc_plugin::ImportResolver for DeepResolver {
    fn resolve_theme_import(&self, _: &str, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// Transforms a file the pre-parse gate passes over, with a resolver that only
/// the transform holds, on a 512 KiB thread. Runs only in the child process
/// the next test starts.
#[test]
fn deep_host_child() {
    if std::env::var_os(DEEP_HOST_CHILD).is_none() {
        return;
    }
    let mut deep = serde_json::Value::Null;
    for _ in 0..3000 {
        deep = serde_json::Value::Array(vec![deep]);
    }
    let result = std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || {
            let resolver: std::rc::Rc<dyn stylex_swc_plugin::ImportResolver> =
                std::rc::Rc::new(DeepResolver(deep));
            stylex_swc_plugin::transform_source_with_resolver(
                "export const x=1;",
                "deep-host.js",
                &StyleXTransformOptions::default(),
                resolver,
            )
            .map(|output| output.code)
            .map_err(|error| format!("{error:#}"))
        })
        .unwrap()
        .join()
        .unwrap();
    println!("OUTCOME {result:?}");
}

#[test]
fn host_data_is_freed_on_the_large_stack_for_a_gated_file() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "deep_host_child",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(DEEP_HOST_CHILD, "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "the transform overflowed: {:?}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("OUTCOME Ok(\"export const x=1;\")"),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}
