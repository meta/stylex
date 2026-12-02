//! Early errors the front end reports itself (src/early_errors.rs), as SWC's
//! parser does. The root crate's tests/front_end_early_errors.rs compares the
//! two front ends on a longer list.

mod common;

use stylex_frontend_oxc::{Dialect, SourceType};

fn parses(src: &str, dialect: Dialect, source_type: SourceType) -> Result<(), String> {
  common::oxc_program(src, dialect, source_type).map(|_| ())
}

#[track_caller]
fn rejects(dialect: Dialect, source_type: SourceType, sources: &[&str]) {
  for src in sources {
    assert!(
      parses(src, dialect, source_type).is_err(),
      "accepted {src:?}"
    );
  }
}

#[track_caller]
fn accepts(dialect: Dialect, source_type: SourceType, sources: &[&str]) {
  for src in sources {
    if let Err(error) = parses(src, dialect, source_type) {
      panic!("rejected {src:?}: {error}");
    }
  }
}

use Dialect::{Flow, JavaScript, TypeScript};
use SourceType::{Module, Script};

#[test]
fn break_continue_and_labels() {
  rejects(
    Flow,
    Module,
    &[
      "break;",
      "continue;",
      "outer: { continue outer; }",
      "switch (a) { case 1: continue; }",
      "a: a: ;",
      "a: { a: ; }",
      "while (a) { break b; }",
      "while (a) { continue b; }",
      "b: while (a) { (function () { break b; }); }",
      "while (a) { (() => { continue; }); }",
      "while (a) { class C { m() { break; } } }",
      "a: { class C { static { a: ; } } }",
      "a: if (x) continue a;",
    ],
  );
  accepts(
    Flow,
    Module,
    &[
      "outer: { break outer; }",
      "a: { break; }",
      "while (a) { a: { continue a; } }",
      "a: b: while (x) { continue a; }",
      "a: { b: ; } a: ;",
      "while (a) { switch (b) { case 1: continue; } }",
      "while (a) { class C { static { break; } } }",
      "a: { function f() { a: ; } }",
    ],
  );
}

#[test]
fn strict_mode() {
  let strict = [
    "with (a) {}",
    "a: function f() {}",
    "010",
    "09.5",
    "'\\07'",
    "'\\1'",
    "var eval;",
    "function f(arguments) {}",
    "eval = 1;",
    "[...eval] = a;",
    "({ eval } = a);",
    "x = { eval };",
    "var implements;",
    "static = 1;",
    "var yield;",
    "var let;",
    "for (var x = 1 in a) {}",
  ];
  rejects(JavaScript, Module, &strict);
  accepts(JavaScript, Script, &strict);
  let prefixed: Vec<String> = strict
    .iter()
    .map(|src| format!("'use strict'; {src}"))
    .collect();
  rejects(
    JavaScript,
    Script,
    &prefixed.iter().map(String::as_str).collect::<Vec<_>>(),
  );
  rejects(
    JavaScript,
    Script,
    &[
      "function f() { 'use strict'; with (a) {} }",
      "class C { m() { with (a) {} } }",
      "class C extends (function () { with (a) {} }) {}",
    ],
  );
  accepts(
    JavaScript,
    Script,
    &[
      "function f() { 'a'; 'use strict'; with (a) {} }",
      "function eval() { 'use strict' }",
      "function f(eval) { 'use strict' }",
    ],
  );
  accepts(
    JavaScript,
    Module,
    &[
      "x = '\\0' + '\\8' + '\\08' + 0 + 0.5 + 0e1 + 0n;",
      "x = <a b=\"\\07\">\\1</a>;",
      "import { eval } from 'x';",
      "x = { eval: 1, static: 2, yield: 3 }; x.let = x.await;",
      "({ eval: a } = b);",
    ],
  );
}

#[test]
fn module_await() {
  rejects(
    JavaScript,
    Module,
    &[
      "function f() { var await; }",
      "function f() { await; }",
      "function f() { await: ; }",
      "function f(await) {}",
    ],
  );
  accepts(
    JavaScript,
    Script,
    &["function f() { var await; await = 1; }"],
  );
  accepts(
    JavaScript,
    Module,
    &["function f() { x.await; ({ await: 1 }); }"],
  );
}

#[test]
fn declarations_heads_and_classes() {
  rejects(
    JavaScript,
    Script,
    &[
      "let let = 1;",
      "if (a) function f() {}",
      "while (a) function f() {}",
      "for (var x = 1 of a) {}",
    ],
  );
  rejects(
    JavaScript,
    Module,
    &[
      "class let {}",
      "class C { constructor() {} constructor() {} }",
      "class C { #a; #a; }",
      "class C { get #a() {} get #a() {} }",
      "class C { #a; m() { delete this.#a } }",
      "function f(a = 1) { 'use strict' }",
      "(a = 1) => { 'use strict' }",
      "function* g(a = yield) {}",
      "function* g() { (a = yield) => 1 }",
      "async function f(a = await 1) {}",
      "async (a = await 1) => 1",
    ],
  );
  accepts(
    JavaScript,
    Module,
    &[
      "class C { constructor() {} static constructor() {} }",
      "class C { get #a() {} set #a(v) {} }",
      "class C { #a; m() { delete (this.#a) } }",
      "async function f() { (a = await 1) => 1 }",
    ],
  );
  rejects(TypeScript, Module, &["class C { abstract m(); }"]);
  accepts(
    TypeScript,
    Module,
    &[
      "abstract class C { abstract m(); }",
      "class C { constructor(); constructor() {} }",
      "declare let x = 1;",
      "let x!: number = 1;",
      "function f(a?: number, b: number) {}",
    ],
  );
}

#[test]
fn super_outside_methods() {
  rejects(
    Flow,
    Module,
    &[
      "super.x",
      "function f() { super.x }",
      "x = { m: () => super.x }",
      "class C extends B { m() { function f() { super.x } } }",
      "x = class extends super.y {}",
      "super()",
      "class C { m() { super() } }",
      "class C { static { super() } }",
    ],
  );
  accepts(
    Flow,
    Module,
    &[
      "x = { m() { super.x }, get a() { return super.a } }",
      "class C extends B { m() { () => super.x } static x = super.y; [super.k]() {} }",
      "class C extends B { constructor() { super(); function f() { super() } } }",
    ],
  );
  accepts(
    TypeScript,
    Module,
    &["super.x; super();", "function f() { super() }"],
  );
}
