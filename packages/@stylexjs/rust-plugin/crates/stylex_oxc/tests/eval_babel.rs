//! Replays the evaluator cases in tests/eval/expected.json (recorded from the Babel plugin by
//! tests/eval/record.cjs) through oxs. Each case must give the same metadata, or the same error
//! message at the same line and column. Cases listed in tests/eval/known-diffs.txt may differ.

use serde_json::Value;

fn norm(v: &Value) -> Value {
  match v {
    Value::Number(n) => serde_json::json!(n.as_f64()),
    Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
    Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), norm(v))).collect()),
    v => v.clone(),
  }
}

fn line_col(code: &str, loc: &str) -> (u64, u64) {
  let _ = code;
  let mut it = loc.split(':').map(|x| x.parse::<u64>().unwrap_or(0));
  (it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// Whether the options name a file in a directory below its rootDir.
fn hashes_a_relative_path(options: &Value) -> bool {
  let root = options["unstable_moduleResolution"]["rootDir"].as_str();
  let file = options["filename"].as_str();
  match (root, file) {
    (Some(root), Some(file)) => file
      .strip_prefix(root)
      .is_some_and(|rest| rest.trim_start_matches(['/', '\\']).contains(['/', '\\'])),
    _ => false,
  }
}

#[test]
fn evaluator_matches_babel() {
  let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/eval");
  let text = std::fs::read_to_string(dir.join("expected.json")).unwrap();
  // The directory goes inside JSON strings: escape it (a Windows path has backslashes).
  let dir_json = serde_json::to_string(&dir.to_string_lossy()).unwrap();
  let dir_json = &dir_json[1..dir_json.len() - 1];
  let cases: Vec<Value> = serde_json::from_str(&text.replace("{{DIR}}", dir_json)).unwrap();
  let known: Vec<String> = std::fs::read_to_string(dir.join("known-diffs.txt"))
    .unwrap_or_default()
    .lines()
    .map(|l| l.split('#').next().unwrap().trim().to_string())
    .filter(|l| !l.is_empty())
    .collect();
  let mut failed = vec![];
  let mut fixed = vec![];
  let mut checked = 0;
  for c in &cases {
    if c["jsOnly"].as_bool() == Some(true) {
      continue;
    }
    // Babel hashes vars and consts by `path.relative(rootDir, file)`, which has `\` on
    // Windows, so for a file below its rootDir the hashes recorded on Linux are not Babel's
    // there. Every case has such a file, so Windows replays the error cases only (no hashes).
    if cfg!(windows)
      && c["expected"].get("error").is_none()
      && hashes_a_relative_path(&c["options"])
    {
      continue;
    }
    checked += 1;
    let id = c["id"].as_str().unwrap();
    let code = c["code"].as_str().unwrap();
    let want = &c["expected"];
    let got = stylex_oxc::transform_json(code, &c["options"]);
    let problem = match (want.get("error").and_then(Value::as_str), &got) {
      (Some(msg), Err(e)) => {
        let (m, loc) = match e.split_once('\u{0}') {
          Some((m, l)) => (m, Some(line_col(code, l))),
          None => (e.as_str(), None),
        };
        let want_loc = want["loc"].get("column").map(|_| {
          (
            want["loc"]["line"].as_u64().unwrap(),
            want["loc"]["column"].as_u64().unwrap(),
          )
        });
        if let Some(full) = want.get("full").and_then(Value::as_str) {
          // The location is in the message and its code frame.
          (place(m) != place(full)).then(|| format!("error {m:?}, Babel says {full:?}"))
        } else if place(m) != place(msg) {
          Some(format!("error {m:?}, Babel says {msg:?}"))
        } else if want_loc.is_some() && loc != want_loc {
          Some(format!("error at {loc:?}, Babel points at {want_loc:?}"))
        } else {
          None
        }
      },
      (Some(msg), Ok(_)) => Some(format!("compiled, Babel throws {msg:?}")),
      (None, Err(e)) => Some(format!("throws {e:?}, Babel compiles")),
      (None, Ok(out)) => {
        let a = norm(&out["metadata"]["stylex"]);
        let b = norm(&want["metadata"]);
        (a != b).then(|| format!("metadata {a}, Babel {b}"))
      },
    };
    let is_known = known.iter().any(|k| k == id);
    match (problem, is_known) {
      (Some(p), false) => failed.push(format!("{id}: {p}")),
      (None, true) => fixed.push(id.to_string()),
      _ => {},
    }
  }
  // A known difference that matches again leaves the list, so the list cannot hide new ones.
  assert!(
    fixed.is_empty(),
    "now matching Babel, remove from known-diffs.txt: {fixed:?}"
  );
  // 128 cases, 32 of them errors (all that Windows replays): fewer means cases went missing.
  let min_cases = if cfg!(windows) { 32 } else { 128 };
  assert!(
    checked >= min_cases,
    "only {checked} of {} cases ran",
    cases.len()
  );
  assert!(
    failed.is_empty(),
    "{} cases differ from Babel:\n{}",
    failed.len(),
    failed.join("\n")
  );
}

/// A parse error's words are the parser's, not StyleX's: two match when they point at the same
/// place. Keeps the `unknown: ` prefix, the `(line:column)` and the code frame (tests/syntax-error.cjs).
fn place(m: &str) -> String {
  let (first, rest) = m.split_once('\n').map_or((m, None), |(f, r)| (f, Some(r)));
  let Some((head, pos)) = first.rsplit_once(" (") else {
    return m.to_string();
  };
  let numbers = pos.strip_suffix(')').is_some_and(|p| {
    p.split(':').count() == 2
      && p
        .split(':')
        .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
  });
  if !numbers {
    return m.to_string();
  }
  let prefix = if head.starts_with("unknown: ") {
    "unknown: "
  } else {
    ""
  };
  format!(
    "{prefix}({pos}{}",
    rest.map(|r| format!("\n{r}")).unwrap_or_default()
  )
}
