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
  let (_cm, file) = file(src);
  let comments = SingleThreadedComments::default();
  let (module, _) =
    stylex_frontend_oxc::parse_module(&file, &comments, dialect, SourceType::Module)
      .map_err(|e| e.message)?;
  Ok(format!("{module:#?}\n{}", dump_comments(&comments)))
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
