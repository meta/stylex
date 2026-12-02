//! `StripTypes` finds the same expressions SWC's `strip` does: every
//! expression of a module is looked up in both normalizations and must land
//! on the same span (or be missing from both).
//!
//! `STYLEX_STRIP_CORPUS` names a file listing more sources (one path per
//! line) to check the same way.

use std::sync::Arc;

use swc_compiler_base::parse_js;
use swc_config::is_module::IsModule;
use swc_core::{
  common::{
    FileName, GLOBALS, Globals, Mark, SourceMap, Span,
    errors::{ColorConfig, Handler},
  },
  ecma::{
    ast::*,
    transforms::typescript::strip,
    visit::{Visit, VisitMutWith, VisitWith},
  },
};

use super::StripTypes;
use crate::code_frame::{ExpressionFinder, TplConverter};
use stylex_utils::swc::syntax_for_file;

struct Exprs(Vec<Expr>);

impl Visit for Exprs {
  fn visit_expr(&mut self, expr: &Expr) {
    self.0.push(expr.clone());
    expr.visit_children_with(self);
  }
}

fn find(module: &Module, target: &Expr) -> Option<Span> {
  let mut finder = ExpressionFinder::new(target);
  module.visit_with(&mut finder);
  finder.get_span()
}

/// Mismatches between the two normalizations of `source`, or `None` when it
/// does not parse.
fn mismatches(filename: &str, source: &str) -> Option<Vec<String>> {
  GLOBALS.set(&Globals::new(), || {
    let source_map = Arc::new(SourceMap::default());
    let handler = Handler::with_tty_emitter(ColorConfig::Never, true, false, None);
    let file = source_map.new_source_file(
      Arc::new(FileName::Custom(filename.into())),
      source.to_owned(),
    );
    let program = parse_js(
      source_map.clone(),
      file,
      &handler,
      EsVersion::EsNext,
      syntax_for_file(std::path::Path::new(filename)),
      IsModule::Bool(true),
      None,
    )
    .ok()?;
    let Program::Module(original) = program else {
      return None;
    };

    let mut swc = Program::Module(original.clone()).apply(strip(Mark::new(), Mark::new()));
    swc.visit_mut_with(&mut TplConverter {});
    let Program::Module(swc) = swc else {
      return None;
    };

    let mut ours = original.clone();
    ours.visit_mut_with(&mut StripTypes::default());
    ours.visit_mut_with(&mut TplConverter {});

    let mut targets = Exprs(Vec::new());
    original.visit_with(&mut targets);
    let mut out = Vec::new();
    for target in &targets.0 {
      let (a, b) = (find(&swc, target), find(&ours, target));
      if a != b {
        let span = target.span();
        let text = source
          .get(span.lo.0 as usize - 1..span.hi.0 as usize - 1)
          .unwrap_or("?");
        out.push(format!("{filename}: `{text}` -> swc {a:?}, ours {b:?}"));
      }
    }
    Some(out)
  })
}

use swc_core::common::Spanned;

#[test]
fn strip_types_finds_what_swc_strip_finds() {
  let cases = [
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
  ];
  let mut all = Vec::new();
  for (filename, source) in cases {
    match mismatches(filename, source) {
      Some(found) => all.extend(found),
      None => panic!("{filename} does not parse: {source}"),
    }
  }
  if let Ok(list) = std::env::var("STYLEX_STRIP_CORPUS") {
    let (mut files, mut skipped) = (0, 0);
    for path in std::fs::read_to_string(list)
      .unwrap()
      .lines()
      .filter(|l| !l.is_empty())
    {
      let Ok(source) = std::fs::read_to_string(path) else {
        continue;
      };
      match mismatches(path, &source) {
        Some(found) => {
          files += 1;
          all.extend(found);
        },
        None => skipped += 1,
      }
    }
    eprintln!(
      "strip corpus: {files} files compared, {skipped} skipped, {} mismatches",
      all.len()
    );
  }
  assert!(all.is_empty(), "{}", all.join("\n"));
}
