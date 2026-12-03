//! `StripTypes` finds what SWC's `strip` found: every expression of a module is
//! looked up in the stripped reparse, and must land on the span SWC's
//! normalization gave for the same expression (or be missing from both).
//!
//! The expected spans were recorded from the SWC implementation (SWC's
//! `StripTypes` and `TplConverter`, which its own test held equal to SWC's
//! `strip`), keyed by the expression's source text. Offsets are 0-based.
//!
//! `STYLEX_STRIP_CORPUS` names a file listing more sources (one path per
//! line) to check for panics and for unparsed files.

use std::{collections::HashMap, path::Path};

use stylex_oxc_ast::{
  CloneKeep,
  allocator::Allocator,
  ast::{Expression, Program},
  parser::Parser,
  span::{GetSpan, Span},
  testing::test_allocator,
  visit::{Visit, VisitMut, walk},
};
use stylex_utils::node_kind::source_type_for_file;

use super::StripTypes;
use crate::code_frame::{ExpressionFinder, TplConverter};

const CASES: [(&str, &str); 15] = [
  (
    "a.ts",
    "const x = (a as any).b; const y = c!; const z = <T>d; f<T>(1); g(e satisfies E);",
  ),
  (
    "a.ts",
    "const s = stylex.create({ root: { color: (red as string) } }); export default s;",
  ),
  (
    "a.tsx",
    "export const C = <T,>(p: T): JSX.Element => <div {...stylex.props(s.root)} />;",
  ),
  (
    "a.ts",
    "function f(this: Window, a?: number, { b }: { b: string } = x): void { return a!; }",
  ),
  (
    "a.ts",
    "class K<T> extends B<T> implements I { declare x: number; y?: T = 1 as T; constructor(private p: T) { super(); } m<U>(u: U): U { return u; } }",
  ),
  (
    "a.ts",
    "enum E { A = 1, B = A } namespace N { export const v = 1; } const e = stylex.create({ root: { color: 'red' } });",
  ),
  (
    "a.ts",
    "class P extends Q { a = x; #b = y; static c = z; constructor(private x: X, public y = w) { super(x); g(x, y); } }",
  ),
  (
    "a.ts",
    "class R { a = x; constructor(readonly x: X) { f(x); } }",
  ),
  (
    "a.ts",
    "import type { T } from 't'; import { type U, v } from 'u'; export type { T }; const w: U = v as const;",
  ),
  (
    "a.ts",
    "let q = obj?.a!.b?.(x as y)!; const t = `a${(b as c)}d`; (o as any).p = 1; (o!).q ??= 2;",
  ),
  (
    "a.ts",
    "const fn = async <T,>(x: T): Promise<T> => x; const n = new Map<string, number>(); abstract class A { abstract m(): void; }",
  ),
  (
    "a.ts",
    "class S extends T { a = this.b; constructor(public b: B) { const k = () => super(b); k(); } }",
  ),
  (
    "a.ts",
    "class U extends V { a = x; constructor(public x: X) { if (x) { super(x); } else { super(); } } }",
  ),
  (
    "a.ts",
    "class W { a = x; ['k'] = y; 1 = z; constructor(public x: X) { g(x); } }",
  ),
  (
    "a.ts",
    "const r = 'a' + b + 'c'; const s2 = `a${b}c`; const u = `plain`; h(`x` + y);",
  ),
];

/// Per case, an expression's source text and where SWC found it in the
/// stripped module: `start..end`, `none`, or `dummy` for a node the strip made.
const SWC_FOUND: &[(usize, &str, &str)] = &[
  // case 0
  (0, "(a as any).b", "none"),
  (0, "(a as any)", "none"),
  (0, "a as any", "none"),
  (0, "a", "11..12"),
  (0, "c!", "none"),
  (0, "c", "34..35"),
  (0, "<T>d", "none"),
  (0, "d", "51..52"),
  (0, "f<T>(1)", "none"),
  (0, "f", "54..55"),
  (0, "1", "59..60"),
  (0, "g(e satisfies E)", "none"),
  (0, "g", "63..64"),
  (0, "e satisfies E", "none"),
  (0, "e", "65..66"),
  // case 1
  (
    1,
    "stylex.create({ root: { color: (red as string) } })",
    "none",
  ),
  (1, "stylex.create", "10..23"),
  (1, "stylex", "10..16"),
  (1, "{ root: { color: (red as string) } }", "none"),
  (1, "{ color: (red as string) }", "none"),
  (1, "(red as string)", "none"),
  (1, "red as string", "none"),
  (1, "red", "42..45"),
  (1, "s", "78..79"),
  // case 2
  (
    2,
    "<T,>(p: T): JSX.Element => <div {...stylex.props(s.root)} />",
    "none",
  ),
  (2, "<div {...stylex.props(s.root)} />", "44..77"),
  (2, "stylex.props(s.root)", "53..73"),
  (2, "stylex.props", "53..65"),
  (2, "stylex", "53..59"),
  (2, "s.root", "66..72"),
  (2, "s", "66..67"),
  // case 3
  (3, "b", "none"),
  (3, "x", "60..61"),
  (3, "a!", "none"),
  (3, "a", "78..79"),
  // case 4
  (4, "1 as T", "none"),
  (4, "1", "66..67"),
  (4, "super()", "102..109"),
  (4, "u", "136..137"),
  (4, "B", "19..20"),
  (4, "I", "none"),
  // case 5
  (5, "1", "13..14"),
  (5, "A", "20..21"),
  (5, "1", "13..14"),
  (5, "stylex.create({ root: { color: 'red' } })", "70..111"),
  (5, "stylex.create", "70..83"),
  (5, "stylex", "70..76"),
  (5, "{ root: { color: 'red' } }", "84..110"),
  (5, "{ color: 'red' }", "92..108"),
  (5, "'red'", "101..106"),
  // case 6
  (6, "x", "97..98"),
  (6, "y", "82..83"),
  (6, "z", "46..47"),
  (6, "w", "86..87"),
  (6, "super(x)", "91..99"),
  (6, "x", "97..98"),
  (6, "g(x, y)", "101..108"),
  (6, "g", "101..102"),
  (6, "x", "97..98"),
  (6, "y", "82..83"),
  (6, "Q", "16..17"),
  // case 7
  (7, "x", "38..39"),
  (7, "f(x)", "46..50"),
  (7, "f", "46..47"),
  (7, "x", "38..39"),
  // case 8
  (8, "v as const", "none"),
  (8, "v", "91..92"),
  // case 9
  (9, "obj?.a!.b?.(x as y)!", "none"),
  (9, "obj?.a!.b?.(x as y)", "none"),
  (9, "obj?.a!.b", "none"),
  (9, "obj?.a!", "none"),
  (9, "obj?.a", "8..14"),
  (9, "obj", "8..11"),
  (9, "x as y", "none"),
  (9, "x", "20..21"),
  (9, "`a${(b as c)}d`", "none"),
  (9, "(b as c)", "none"),
  (9, "b as c", "none"),
  (9, "b", "45..46"),
  (9, "(o as any).p = 1", "none"),
  (9, "(o as any)", "none"),
  (9, "o as any", "none"),
  (9, "o", "58..59"),
  (9, "1", "72..73"),
  (9, "(o!).q ??= 2", "none"),
  (9, "(o!)", "none"),
  (9, "o!", "none"),
  (9, "o", "58..59"),
  (9, "2", "86..87"),
  // case 10
  (10, "async <T,>(x: T): Promise<T> => x", "none"),
  (10, "x", "43..44"),
  (10, "new Map<string, number>()", "none"),
  (10, "Map", "60..63"),
  // case 11
  (11, "this.b", "24..30"),
  (11, "this", "dummy"),
  (11, "() => super(b)", "none"),
  (11, "super(b)", "75..83"),
  (11, "b", "81..82"),
  (11, "k()", "85..88"),
  (11, "k", "85..86"),
  (11, "T", "16..17"),
  // case 12
  (12, "x", "58..59"),
  (12, "x", "58..59"),
  (12, "super(x)", "63..71"),
  (12, "x", "58..59"),
  (12, "super()", "82..89"),
  (12, "V", "16..17"),
  // case 13
  (13, "x", "54..55"),
  (13, "'k'", "18..21"),
  (13, "y", "25..26"),
  (13, "z", "32..33"),
  (13, "g(x)", "62..66"),
  (13, "g", "62..63"),
  (13, "x", "54..55"),
  // case 14
  (14, "'a' + b + 'c'", "10..23"),
  (14, "'a' + b", "10..17"),
  (14, "'a'", "10..13"),
  (14, "b", "16..17"),
  (14, "'c'", "20..23"),
  (14, "`a${b}c`", "36..44"),
  (14, "b", "16..17"),
  (14, "`plain`", "none"),
  (14, "h(`x` + y)", "none"),
  (14, "h", "65..66"),
  (14, "`x` + y", "none"),
  (14, "`x`", "none"),
  (14, "y", "73..74"),
];

/// Expressions of SWC's AST with no expression of their own in oxc's. `I` is
/// `implements I` and `b` is the key of the type `{ b: string }`, which oxc
/// holds as a type name and a property key.
const NOT_EXPRESSIONS_IN_OXC: &[(usize, &str)] = &[(3, "b"), (4, "I")];

struct Exprs<'a> {
  allocator: &'a Allocator,
  found: Vec<Expression<'a>>,
}

impl<'a> Visit<'a> for Exprs<'a> {
  fn visit_expression(&mut self, expr: &Expression<'a>) {
    self.found.push(expr.clone_keep(self.allocator));
    walk::walk_expression(self, expr);
  }
}

fn find<'a>(
  allocator: &'a Allocator,
  module: &Program<'a>,
  target: &Expression<'a>,
) -> Option<Span> {
  let mut finder = ExpressionFinder::new(allocator, target);
  finder.visit_program(module);
  finder.get_span()
}

fn parse<'a>(allocator: &'a Allocator, filename: &str, source: &str) -> Option<Program<'a>> {
  let text = allocator.alloc_str(source);
  let parsed = Parser::new(allocator, text, source_type_for_file(Path::new(filename))).parse();
  (!parsed.fatal_error && !parsed.diagnostics.has_errors()).then_some(parsed.program)
}

fn stripped<'a>(allocator: &'a Allocator, filename: &str, source: &str) -> Option<Program<'a>> {
  let mut module = parse(allocator, filename, source)?;
  StripTypes::new(allocator).visit_program(&mut module);
  TplConverter::new(allocator).visit_program(&mut module);
  Some(module)
}

/// Every expression of `source` with what the stripped reparse answers for it.
fn lookups(filename: &str, source: &str) -> Option<Vec<(String, String)>> {
  let allocator = test_allocator();
  let original = parse(allocator, filename, source)?;
  let module = stripped(allocator, filename, source)?;

  let mut targets = Exprs {
    allocator,
    found: Vec::new(),
  };
  targets.visit_program(&original);

  Some(
    targets
      .found
      .iter()
      .map(|target| {
        let span = target.span();
        let text = source
          .get(span.start as usize..span.end as usize)
          .unwrap_or("?")
          .to_owned();
        let found = match find(allocator, &module, target) {
          Some(span) if span.start == 0 && span.end == 0 => "dummy".to_owned(),
          Some(span) => format!("{}..{}", span.start, span.end),
          None => "none".to_owned(),
        };
        (text, found)
      })
      .collect(),
  )
}

#[test]
fn strip_types_finds_what_swc_found() {
  let mut mismatches = Vec::new();
  let mut unchecked = Vec::new();

  for (index, (filename, source)) in CASES.iter().enumerate() {
    let Some(ours) = lookups(filename, source) else {
      panic!("{filename} does not parse: {source}");
    };

    // Texts SWC answered one way, mapped to that answer.
    let mut expected: HashMap<&str, Vec<&str>> = HashMap::new();
    for (_, text, found) in SWC_FOUND.iter().filter(|(case, ..)| *case == index) {
      expected.entry(text).or_default().push(found);
    }

    for (text, found) in &ours {
      let Some(answers) = expected.get(text.as_str()) else {
        continue;
      };
      if answers
        .iter()
        .all(|answer| answer == answers.first().unwrap_or(&""))
        && answers.first() != Some(&found.as_str())
      {
        mismatches.push(format!(
          "case {index}: `{text}` -> swc {:?}, ours {found}",
          answers.first()
        ));
      }
    }

    for text in expected.keys() {
      let looked_up = ours.iter().any(|(ours, _)| ours == text);
      if !looked_up && !NOT_EXPRESSIONS_IN_OXC.contains(&(index, text)) {
        unchecked.push(format!("case {index}: `{text}`"));
      }
    }
  }

  assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
  assert!(
    unchecked.is_empty(),
    "SWC expressions with no oxc expression of the same text:\n{}",
    unchecked.join("\n")
  );

  if let Ok(list) = std::env::var("STYLEX_STRIP_CORPUS") {
    let (mut files, mut skipped) = (0, 0);
    for path in std::fs::read_to_string(list)
      .unwrap_or_default()
      .lines()
      .filter(|line| !line.is_empty())
    {
      let Ok(source) = std::fs::read_to_string(path) else {
        continue;
      };
      match lookups(path, &source) {
        Some(_) => files += 1,
        None => skipped += 1,
      }
    }
    eprintln!("strip corpus: {files} files stripped and searched, {skipped} skipped");
  }
}

/// Parameter properties move into the constructor after every `super(...)`,
/// as SWC's `inject_after_super` did, and before the body when there is none.
#[test]
fn parameter_properties_are_assigned_after_super() {
  let allocator = test_allocator();
  let printed = |source: &str| -> String {
    let module = stripped(allocator, "a.ts", source).unwrap_or_else(|| panic!("{source}"));
    stylex_oxc_ast::codegen::Codegen::new().build(&module).code
  };

  let with_super = printed("class P extends Q { a = 1; constructor(private x: X) { super(x); } }");
  assert!(
    with_super.contains("super(x), this.x = x, this.a = 1"),
    "{with_super}"
  );

  let used =
    printed("class P extends Q { constructor(public x: X) { const k = () => super(x); } }");
  assert!(used.contains("[super(x), this.x = x][0]"), "{used}");

  let without_super = printed("class R { a = 1; constructor(readonly x: X) { f(x); } }");
  assert!(
    without_super.contains("this.x = x;\n") && without_super.contains("this.a = 1;\n"),
    "{without_super}"
  );
}

/// The visitor removes the type positions SWC's strip removed.
#[test]
fn type_positions_are_removed() {
  let allocator = test_allocator();
  let source = "abstract class K<T> extends B<T> implements I { declare d: number; abstract m(): void; [k: string]: unknown; f<U>(this: K<T>, a?: U, ...r: U[]): U { return a!; } } const v: number = (w as any) satisfies number; new M<T>(); g<T>(1); h<T>`x`; <C<T> />;";
  let module = stripped(allocator, "a.tsx", source).unwrap_or_else(|| panic!("{source}"));
  let printed = stylex_oxc_ast::codegen::Codegen::new().build(&module).code;

  for gone in [
    "abstract",
    "<T>",
    "<U>",
    "implements",
    "declare",
    "this:",
    "?:",
    ": U",
    "as any",
    "satisfies",
    "number",
    "!",
    "[k: string]",
  ] {
    assert!(!printed.contains(gone), "`{gone}` survived in:\n{printed}");
  }
}
