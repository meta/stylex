//! Shared helpers: parse with SWC and with the oxc front end and compare the
//! IR dump (Debug with spans, raw text and contexts) plus the comment table.

#![allow(dead_code)]

use std::fmt::Write;

use stylex_frontend_oxc::{Dialect, SourceType};
use swc_core::common::{
  FileName, SourceFile, SourceMap,
  comments::{Comments, SingleThreadedComments},
  sync::Lrc,
};
use swc_ecma_parser::{EsSyntax, Parser, StringInput, Syntax, TsSyntax};

pub fn syntax(dialect: Dialect) -> Syntax {
  match dialect {
    Dialect::JavaScript | Dialect::Flow => Syntax::Es(EsSyntax {
      jsx: true,
      decorators: true,
      decorators_before_export: true,
      explicit_resource_management: true,
      ..Default::default()
    }),
    Dialect::TypeScript => Syntax::Typescript(TsSyntax {
      decorators: true,
      ..Default::default()
    }),
    Dialect::Tsx => Syntax::Typescript(TsSyntax {
      tsx: true,
      decorators: true,
      ..Default::default()
    }),
  }
}

fn file(src: &str) -> (Lrc<SourceMap>, Lrc<SourceFile>) {
  let cm: Lrc<SourceMap> = Lrc::default();
  let file = cm.new_source_file(FileName::Anon.into(), src.to_owned());
  (cm, file)
}

pub fn dump_comments(comments: &SingleThreadedComments) -> String {
  let mut out = String::new();
  let (leading, trailing) = comments.borrow_all();
  for (name, table) in [("leading", &*leading), ("trailing", &*trailing)] {
    let mut keys: Vec<_> = table.keys().copied().collect();
    keys.sort();
    for key in keys {
      for comment in &table[&key] {
        let _ = writeln!(
          out,
          "{name} @{} {:?} {:?} {:?}",
          key.0, comment.kind, comment.span, comment.text
        );
      }
    }
  }
  out
}

pub fn swc_module(src: &str, dialect: Dialect) -> Result<String, String> {
  let (_cm, file) = file(src);
  let comments = SingleThreadedComments::default();
  let mut parser = Parser::new(
    syntax(dialect),
    StringInput::from(&*file),
    Some(&comments as &dyn Comments),
  );
  let module = parser
    .parse_module()
    .map_err(|e| format!("{:?}", e.kind()))?;
  if let Some(error) = parser.take_errors().first() {
    return Err(format!("{:?}", error.kind()));
  }
  Ok(format!("{module:#?}\n{}", dump_comments(&comments)))
}

pub fn oxc_module(src: &str, dialect: Dialect) -> Result<String, String> {
  oxc_program(src, dialect, SourceType::Module).map(|(dump, _)| dump)
}

/// Parses with the oxc front end in `source_type` mode. Returns the dump and
/// the resolved source type.
pub fn oxc_program(
  src: &str,
  dialect: Dialect,
  source_type: SourceType,
) -> Result<(String, SourceType), String> {
  let (_cm, file) = file(src);
  let comments = SingleThreadedComments::default();
  let (module, resolved, _) =
    stylex_frontend_oxc::parse_module(&file, &comments, dialect, source_type, None)
      .map_err(|e| e.message)?;
  Ok((
    format!("{module:#?}\n{}", dump_comments(&comments)),
    resolved,
  ))
}

/// Parses with SWC as a module, a script or either (unambiguous), as the
/// root parser does, and returns the dump of the equivalent module.
pub fn swc_program(
  src: &str,
  dialect: Dialect,
  source_type: SourceType,
) -> Result<(String, SourceType), String> {
  use swc_core::ecma::ast::{Module, ModuleItem, Program};
  let (_cm, file) = file(src);
  let comments = SingleThreadedComments::default();
  let mut parser = Parser::new(
    syntax(dialect),
    StringInput::from(&*file),
    Some(&comments as &dyn Comments),
  );
  let program = match source_type {
    SourceType::Module => parser.parse_module().map(Program::Module),
    SourceType::Script => parser.parse_script().map(Program::Script),
    SourceType::Unambiguous => parser.parse_program(),
  }
  .map_err(|e| format!("{:?}", e.kind()))?;
  if let Some(error) = parser.take_errors().first() {
    return Err(format!("{:?}", error.kind()));
  }
  let (module, resolved) = match program {
    Program::Module(module) => (module, SourceType::Module),
    Program::Script(script) => (
      Module {
        span: script.span,
        body: script.body.into_iter().map(ModuleItem::Stmt).collect(),
        shebang: script.shebang,
      },
      SourceType::Script,
    ),
  };
  Ok((
    format!("{module:#?}\n{}", dump_comments(&comments)),
    resolved,
  ))
}

pub fn swc_expr(src: &str, dialect: Dialect) -> Result<String, String> {
  let (_cm, file) = file(src);
  let comments = SingleThreadedComments::default();
  let mut parser = Parser::new(
    syntax(dialect),
    StringInput::from(&*file),
    Some(&comments as &dyn Comments),
  );
  let expr = parser.parse_expr().map_err(|e| format!("{:?}", e.kind()))?;
  Ok(format!("{expr:#?}\n{}", dump_comments(&comments)))
}

pub fn oxc_expr(src: &str, dialect: Dialect) -> Result<String, String> {
  let (_cm, file) = file(src);
  let comments = SingleThreadedComments::default();
  let expr = stylex_frontend_oxc::parse_expr(&file, &comments, dialect).map_err(|e| e.message)?;
  Ok(format!("{expr:#?}\n{}", dump_comments(&comments)))
}

/// The first differing lines of two dumps, with context.
fn first_difference(a: &str, b: &str) -> String {
  let (a, b): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
  let first = a
    .iter()
    .zip(&b)
    .position(|(x, y)| x != y)
    .unwrap_or(a.len().min(b.len()));
  let mut out = String::new();
  for (name, lines) in [("swc", &a), ("oxc", &b)] {
    for line in lines.iter().skip(first.saturating_sub(8)).take(11) {
      let _ = writeln!(out, "  {name}| {line}");
    }
  }
  out
}

/// Reports a mismatch. With `OXC_DIFF_SOFT` set, prints it and goes on
/// (handy when fixing many cases at once).
#[track_caller]
fn fail(message: String) {
  if std::env::var_os("OXC_DIFF_SOFT").is_some() {
    eprintln!("MISMATCH {message}");
  } else {
    panic!("{message}");
  }
}

/// Asserts that both front ends give the same IR and comments for `src`.
#[track_caller]
pub fn same(dialect: Dialect, src: &str) {
  let swc = match swc_module(src, dialect) {
    Ok(dump) => dump,
    Err(e) => return fail(format!("SWC rejects {src:?}: {e}")),
  };
  let oxc = match oxc_module(src, dialect) {
    Ok(dump) => dump,
    Err(e) => return fail(format!("oxc rejects {src:?}: {e}")),
  };
  if swc != oxc {
    fail(format!(
      "IR differs for {src:?}\n{}",
      first_difference(&swc, &oxc)
    ));
  }
}

#[track_caller]
pub fn same_ts(src: &str) {
  same(Dialect::TypeScript, src);
}

#[track_caller]
pub fn same_tsx(src: &str) {
  same(Dialect::Tsx, src);
}

#[track_caller]
pub fn same_js(src: &str) {
  same(Dialect::JavaScript, src);
}

/// Asserts that both front ends give the same expression IR for `src`.
#[track_caller]
pub fn same_expr(dialect: Dialect, src: &str) {
  let swc = match swc_expr(src, dialect) {
    Ok(dump) => dump,
    Err(e) => return fail(format!("SWC rejects {src:?}: {e}")),
  };
  let oxc = match oxc_expr(src, dialect) {
    Ok(dump) => dump,
    Err(e) => return fail(format!("oxc rejects {src:?}: {e}")),
  };
  if swc != oxc {
    fail(format!(
      "IR differs for {src:?}\n{}",
      first_difference(&swc, &oxc)
    ));
  }
}

/// Both IR modules for `src`, for structural comparison without a dump
/// (dumps of deep trees are quadratic in size).
pub fn modules(
  src: &str,
  dialect: Dialect,
) -> (swc_core::ecma::ast::Module, swc_core::ecma::ast::Module) {
  let (_cm, file) = file(src);
  let comments = SingleThreadedComments::default();
  let mut parser = Parser::new(
    syntax(dialect),
    StringInput::from(&*file),
    Some(&comments as &dyn Comments),
  );
  let swc = parser.parse_module().expect("SWC parses");
  let oxc_comments = SingleThreadedComments::default();
  let (oxc, _, _) =
    stylex_frontend_oxc::parse_module(&file, &oxc_comments, dialect, SourceType::Module, None)
      .expect("oxc parses");
  (swc, oxc)
}

/// Whether the oxc front end lowers `src` (no dump).
pub fn oxc_module_ok(src: &str, dialect: Dialect) -> bool {
  oxc_module_check(src, dialect).is_ok()
}

/// Parses with the oxc front end without dumping the IR.
pub fn oxc_module_check(
  src: &str,
  dialect: Dialect,
) -> Result<(), stylex_frontend_oxc::ParseError> {
  let (_cm, file) = file(src);
  let comments = SingleThreadedComments::default();
  stylex_frontend_oxc::parse_module(&file, &comments, dialect, SourceType::Module, None).map(|_| ())
}
