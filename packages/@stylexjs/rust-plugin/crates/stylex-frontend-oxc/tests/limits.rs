//! The front end's stack bounds (src/limits.rs): input nested past them fails
//! with a resource-limit error instead of overflowing the stack.

mod common;

use stylex_frontend_oxc::Dialect;

fn on_stack(size: usize, f: impl FnOnce() + Send + 'static) {
  std::thread::Builder::new()
    .stack_size(size)
    .spawn(f)
    .unwrap()
    .join()
    .unwrap();
}

fn deep(n: usize) -> Vec<(Dialect, String)> {
  vec![
    (
      Dialect::JavaScript,
      format!("x = {}1{};", "(".repeat(n), ")".repeat(n)),
    ),
    (
      Dialect::JavaScript,
      format!("{}{}", "{".repeat(n), "}".repeat(n)),
    ),
    (Dialect::JavaScript, format!("x = {}1;", "() => ".repeat(n))),
    (
      Dialect::JavaScript,
      format!("x = {}c;", "a ? b : ".repeat(n)),
    ),
    (
      Dialect::JavaScript,
      format!("x = {}c;", "a ? b.default : ".repeat(n)),
    ),
    (Dialect::JavaScript, format!("x = {}a;", "!".repeat(n))),
    (Dialect::JavaScript, format!("{}x;", "if (a) ".repeat(n))),
    (
      Dialect::JavaScript,
      format!("if (a) x;{}x;", " else if (a) x;".repeat(n)),
    ),
    (
      Dialect::JavaScript,
      format!("if (a) {{}}{}", "\nelse if (a) {}".repeat(n)),
    ),
    (
      Dialect::JavaScript,
      format!("{}x;{}", "do ".repeat(n), " while (a);".repeat(n)),
    ),
    (
      Dialect::JavaScript,
      format!("x = {}a{};", "`${".repeat(n), "}`".repeat(n)),
    ),
    (Dialect::JavaScript, format!("x = a{};", ".b".repeat(n))),
    (Dialect::JavaScript, format!("x = a{};", "()".repeat(n))),
    (
      Dialect::JavaScript,
      format!("x = {}{};", "<a>".repeat(n), "</a>".repeat(n)),
    ),
    (
      Dialect::JavaScript,
      format!("x = {}{};", "<a>{".repeat(n), "}</a>".repeat(n)),
    ),
    (
      Dialect::TypeScript,
      format!("type T = {}1{};", "Array<".repeat(n), ">".repeat(n)),
    ),
    (
      Dialect::TypeScript,
      format!("type T = {}1{};", "Map<K, ".repeat(n), ">".repeat(n)),
    ),
    (
      Dialect::TypeScript,
      format!(
        "type T = {}1{};",
        "Map<K, A extends B ? ".repeat(n),
        " : D>".repeat(n)
      ),
    ),
    (
      Dialect::TypeScript,
      format!("type T = {}c;", "A extends B ? C : ".repeat(n)),
    ),
    (Dialect::TypeScript, format!("let x: A{};", ".B".repeat(n))),
  ]
}

#[track_caller]
fn assert_limited(dialect: Dialect, src: &str) {
  match common::oxc_module_check(src, dialect) {
    Err(error) if error.is_resource_limit() => {},
    other => panic!("{}: {other:?}", &src[..src.len().min(30)]),
  }
}

#[test]
fn deep_input_stops_at_the_limit() {
  on_stack(512 << 20, || {
    for (dialect, src) in deep(200_000) {
      assert_limited(dialect, &src);
    }
  });
}

#[test]
fn limits_shrink_with_the_stack_left() {
  // A small stack lowers both limits, so input the root crate's 256 MiB
  // stack would take still stops cleanly here.
  on_stack(16 << 20, || {
    for (dialect, src) in deep(20_000) {
      assert_limited(dialect, &src);
    }
  });
}

#[test]
fn shallow_input_parses() {
  on_stack(512 << 20, || {
    for (dialect, src) in deep(500) {
      if let Err(error) = common::oxc_module_check(&src, dialect) {
        panic!("{}: {error}", &src[..src.len().min(30)]);
      }
    }
    // Statements, strings, comments and regexes do not count toward the
    // scan, nor do quotes and comment markers in JSX text.
    let flat = format!(
      "{}x = <p>{}</p>; y = '{}'; /* {} */ z = /{}/;",
      "a = 1;\n".repeat(50_000),
      "it's // /* \" ".repeat(50_000),
      "[".repeat(50_000),
      "{".repeat(50_000),
      "\\(".repeat(50_000),
    );
    common::oxc_module_check(&flat, Dialect::JavaScript).unwrap();
  });
}

#[test]
fn a_generic_arrow_the_scan_cannot_classify_is_counted_as_code() {
  // A comment or a `const` modifier inside `<T,>` made the scan read the
  // arrow as JSX and skip its body; its unary chain must still stop.
  on_stack(16 << 20, || {
    for head in ["<T/**/,>", "<T // c\n,>", "<const T,>", "<T = U>"] {
      let src = format!("const f = {head}(p) => {}p;", "!".repeat(200_000));
      assert_limited(Dialect::Tsx, &src);
    }
  });
}

#[test]
fn flow_type_arguments_are_refused_in_an_expression_too() {
  for src in ["f<T>(x)", "f< T >( x )", "f<T>`x`"] {
    let error = common::oxc_expr(src, Dialect::Flow).unwrap_err();
    assert!(error.contains("Flow type arguments"), "{src}: {error}");
  }
  common::oxc_expr("a < b > (c)", Dialect::JavaScript).unwrap();
}

#[test]
fn unicode_spaces_and_line_ends_do_not_hide_code_from_the_scan() {
  on_stack(16 << 20, || {
    let chain = "!".repeat(200_000);
    let cases = [
      // U+00A0 between the name and `extends`: still a generic arrow.
      (
        Dialect::Tsx,
        format!("const f = <T\u{a0}extends U>(p) => {chain}p;"),
      ),
      (
        Dialect::Tsx,
        format!("const f = <T\u{feff},>(p) => {chain}p;"),
      ),
      // U+2028 and U+2029 end a line comment.
      (
        Dialect::JavaScript,
        format!("x = 1; // c\u{2028}y = {chain}p;"),
      ),
      (
        Dialect::JavaScript,
        format!("x = 1; // c\u{2029}y = {chain}p;"),
      ),
    ];
    for (dialect, src) in cases {
      assert_limited(dialect, &src);
    }
  });
}
