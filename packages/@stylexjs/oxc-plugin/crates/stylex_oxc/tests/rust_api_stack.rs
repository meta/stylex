//! The Rust entry point on small threads: deep input compiles or fails with an error, never a
//! stack overflow. Like #2008's tests/rust_api_stack.rs.

use serde_json::json;

fn on_thread(prefix: String, stack: usize) -> Result<usize, String> {
  std::thread::Builder::new()
    .stack_size(stack)
    .spawn(move || {
      let source = format!(
        "import * as stylex from '@stylexjs/stylex';\n{prefix}\nexport const s = stylex.create({{a: {{color: 'red'}}}});\n"
      );
      stylex_oxc::transform_json(&source, &json!({"filename": "/app/small-stack.js"}))
        .map(|out| out["metadata"]["stylex"].as_array().map_or(0, Vec::len))
    })
    .unwrap()
    .join()
    .expect("the transform must not overflow its caller's stack")
}

#[test]
fn deep_parentheses_compile_on_a_512_kib_thread() {
  let prefix = format!("const x = {}1{};", "(".repeat(1000), ")".repeat(1000));
  assert_eq!(on_thread(prefix, 512 * 1024), Ok(1));
}

#[test]
fn deep_shapes_compile_on_a_2_mib_thread() {
  for prefix in [
    format!("const x = {}1;", "() => ".repeat(1000)),
    format!("const x = a{};", "()".repeat(1000)),
    format!("const x = a{};", ".b".repeat(1000)),
    format!("const x = {}0{};", "a ? ".repeat(1000), " : 0".repeat(1000)),
    format!("const x = {}{};", "<a>".repeat(1000), "</a>".repeat(1000)),
    format!("{}const y = 1;{}", "{".repeat(1000), "}".repeat(1000)),
  ] {
    let shape = prefix[..prefix.len().min(24)].to_owned();
    assert_eq!(on_thread(prefix, 2 * 1024 * 1024), Ok(1), "{shape}");
  }
}

#[test]
fn long_files_over_the_budget_fail_with_an_error_on_a_2_mib_thread() {
  for n in [40_000, 100_000, 1_000_000] {
    for prefix in [
      format!("const x = {}1{};", "(".repeat(n), ")".repeat(n)),
      format!("const x = {}1{};", "[".repeat(n), "]".repeat(n)),
      format!("const x = a{};", ".b".repeat(n)),
      format!("const x = f{};", "()".repeat(n)),
      format!("const x = {}{};", "<a>".repeat(n), "</a>".repeat(n)),
      format!("const x = {}0{};", "a?".repeat(n), ":0".repeat(n)),
    ] {
      let shape = format!("{} x{n}", &prefix[..prefix.len().min(16)]);
      let r = on_thread(prefix, 2 * 1024 * 1024);
      let err = r.expect_err(&shape);
      assert!(
        err.starts_with("Maximum call stack size exceeded"),
        "{shape}: {err}"
      );
    }
  }
}
