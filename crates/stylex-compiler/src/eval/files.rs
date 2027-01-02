//! Evaluate imported files and cache their exports for one file version.

use super::*;

#[derive(Clone)]
pub(super) enum FileExport {
  Value(Val),
  Deopt(String),
  Error(String),
}

struct FileEntry {
  stamp: crate::fscache::Stamp,
  // The text it was parsed from. Windows stamps miss same-size edits that keep the mtime.
  source: String,
  key: String,
  exports: HashMap<String, FileExport>,
  parse_error: Option<String>,
}

/// Babel's `evaluateImportedFile` deopts on every file that parses. Flip once it evaluates them.
pub(super) const CROSS_FILE_EVALUATES: bool = false;

thread_local! {
  static FILE_CACHE: RefCell<HashMap<PathBuf, FileEntry>> = RefCell::new(HashMap::default());
  static FILES_IN_PROGRESS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

/// Keeps a file on `FILES_IN_PROGRESS` until dropped, so a panic in its parse cleans up.
pub(super) struct InProgress;

impl InProgress {
  /// `None` when the file is already in progress (an import cycle).
  pub(super) fn enter(path: &PathBuf) -> Option<InProgress> {
    FILES_IN_PROGRESS.with(|f| {
      let mut f = f.borrow_mut();
      if f.contains(path) {
        return None;
      }
      f.push(path.clone());
      Some(InProgress)
    })
  }
}

impl Drop for InProgress {
  fn drop(&mut self) {
    FILES_IN_PROGRESS.with(|f| f.borrow_mut().pop());
  }
}

/// A value holding a host ref, which is only valid for one transform, so it is never cached.
fn contains_host_ref(v: &Val) -> bool {
  match v {
    Val::JsObj(..) | Val::JsFn(_) => true,
    Val::Arr(a) => a.values().any(contains_host_ref),
    Val::Obj(o) => o.values().any(contains_host_ref),
    _ => false,
  }
}

fn contains_closure(v: &Val) -> bool {
  match v {
    Val::Closure(..) => true,
    Val::Arr(a) => a.values().any(contains_closure),
    Val::Obj(o) => o.values().any(contains_closure),
    _ => false,
  }
}

/// Parses `path` and evaluates its `export const` declarations, once per file version.
pub(super) fn file_exports(
  path: &PathBuf,
  opts: &Opts,
) -> Result<HashMap<String, FileExport>, String> {
  // Size, change times and inode, taken before the read (fscache).
  let stamp = crate::fscache::probe(path, crate::fscache::Mode::Content);
  let key = format!(
    "{}|{:?}|{}",
    opts.css.class_name_prefix,
    opts
      .module_resolution
      .as_ref()
      .map(|m| (&m.kind, &m.root_dir, &m.theme_file_extension)),
    opts.env.to_bridge_json()
  );
  let code = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
  let hit = FILE_CACHE.with(|c| {
    c.borrow().get(path).and_then(|e| {
      (e.stamp == stamp && e.source == code && e.key == key).then(|| match &e.parse_error {
        Some(m) => Err(m.clone()),
        None => Ok(e.exports.clone()),
      })
    })
  });
  if let Some(h) = hit {
    return h;
  }
  let mut file_opts = opts.clone();
  file_opts.filename = Some(path.to_string_lossy().into_owned());
  file_opts.host_parsed = false;
  let allocator = oxc_allocator::Allocator::default();
  let mut exports = HashMap::default();
  let parse_error = match crate::parse::parse(&allocator, &code, &file_opts) {
    Err(e) => Some(babel_parse_error(&code, &e, path)),
    // Babel deopts first, so evaluating would call env functions Babel never calls.
    Ok(_) if !CROSS_FILE_EVALUATES => None,
    Ok(ret) => {
      let program = &ret.ret.program;
      let scope = crate::imports::build_scope(program, &file_opts);
      for stmt in &program.body {
        let Statement::ExportDeclaration(e) = stmt else {
          continue;
        };
        let Declaration::VariableDeclaration(d) = &e.declaration else {
          continue;
        };
        for v in &d.declarations {
          let (BindingPattern::BindingIdentifier(id), Some(init)) = (&v.id, &v.init) else {
            continue;
          };
          let mut ev = Eval::new(&scope, &file_opts);
          let r = match ev.eval(init) {
            Ok(Some(v)) if !contains_closure(&v) && !contains_host_ref(&v) => FileExport::Value(v),
            Ok(Some(_)) => FileExport::Deopt(IMPORT_FILE_EVAL_ERROR.into()),
            Ok(None) => FileExport::Deopt(
              ev.deopt
                .map(|d| d.reason)
                .unwrap_or(IMPORT_FILE_EVAL_ERROR.into()),
            ),
            Err(e) => FileExport::Error(e.msg),
          };
          exports.insert(id.name.to_string(), r);
        }
      }
      None
    },
  };
  // A file changed within the timestamp resolution can change again and keep its stamp.
  if !stamp.is_racy() {
    FILE_CACHE.with(|c| {
      c.borrow_mut().insert(
        path.clone(),
        FileEntry {
          stamp,
          source: code,
          key,
          exports: exports.clone(),
          parse_error: parse_error.clone(),
        },
      )
    });
  }
  match parse_error {
    Some(m) => Err(m),
    None => Ok(exports),
  }
}

/// The error Babel's `parseSync` throws for a file that does not parse, with its code frame.
fn babel_parse_error(code: &str, e: &StxErr, path: &std::path::Path) -> String {
  // The offset of the first error: the Flow front end reports one, otherwise ask oxc.
  let mut offset = e.span.map(|s| s.0);
  let mut msg = e
    .msg
    .split('\n')
    .next()
    .unwrap_or("")
    .trim_start_matches("oxc parse error: ")
    .to_string();
  // Early errors already end in Babel's ` (line:column)`; it is added again below.
  if e.span.is_some()
    && let Some((m, pos)) = msg.rsplit_once(" (")
    && pos.strip_suffix(')').is_some_and(|p| {
      p.split(':')
        .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
  {
    msg = m.to_string();
  }
  if offset.is_none() {
    let allocator = oxc_allocator::Allocator::default();
    let st = oxc_span::SourceType::from_path(path).unwrap_or_else(|_| oxc_span::SourceType::jsx());
    let ret = oxc_parser::Parser::new(&allocator, code, st).parse();
    if let Some(d) = ret.diagnostics.errors().next() {
      if let Some(e) = crate::early::from_parse_error(d, code) {
        offset = Some(e.at);
        msg = e.msg;
      } else {
        offset = d.labels.first().map(|l| l.offset());
        msg = d.message.to_string();
      }
    }
  }
  let Some(off) = offset else {
    return format!("unknown: {msg}");
  };
  let (line, col) = crate::code_frame::line_col(code, off as usize);
  let index = stylex_css::utils::lone::units(&code[..(off as usize).min(code.len())]).count();
  // After NUL, the position in the imported file, which js/main.js makes the error's `loc`.
  format!(
    "unknown: {msg} ({line}:{col})\n\n{}\u{0}parse:{line}:{col}:{index}",
    crate::code_frame::code_frame(code, line, col)
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_panic_during_an_imported_file_leaves_it_not_in_progress() {
    let path = PathBuf::from("/app/src/a.stylex.js");
    let r = std::panic::catch_unwind(|| {
      let _g = InProgress::enter(&path).unwrap();
      panic!("parse");
    });
    assert!(r.is_err());
    assert!(FILES_IN_PROGRESS.with(|f| f.borrow().is_empty()));
    let g = InProgress::enter(&path);
    assert!(g.is_some());
    assert!(InProgress::enter(&path).is_none());
  }
}
