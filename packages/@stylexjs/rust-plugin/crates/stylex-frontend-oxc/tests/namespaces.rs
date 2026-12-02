//! TypeScript namespace shapes (`tests/namespaces/*`): the binder, with its
//! namespace pass, must give SWC's resolver's context partition. Also checks
//! that the corpus needs the pass: without it, files that merge, alias or
//! export by specifier bind differently from SWC.

#[path = "support/binder_diff.rs"]
mod binder_diff;

use binder_diff::{Options, Outcome, compare, swc_syntax};

fn corpus() -> Vec<(String, String)> {
  let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/namespaces");
  let mut files: Vec<_> = std::fs::read_dir(&dir)
    .expect("tests/namespaces")
    .map(|entry| entry.expect("entry").path())
    .collect();
  files.sort();
  files
    .into_iter()
    .map(|path| {
      let src = std::fs::read_to_string(&path).expect("read");
      (
        path.file_name().unwrap().to_string_lossy().into_owned(),
        src,
      )
    })
    .collect()
}

#[test]
fn namespace_shapes_bind_like_swc() {
  let corpus = corpus();
  assert!(corpus.len() >= 25, "{} files", corpus.len());
  let (mut lookups, mut items, mut needed) = (0, 0, Vec::new());
  for (name, src) in &corpus {
    let c = match compare(name, src, swc_syntax(name), Options::default()) {
      Outcome::Compared(c) => c,
      other => panic!("{name}: not compared: {other:?}"),
    };
    assert!(
      c.mismatches.is_empty() && c.unmatched.is_empty(),
      "{name}: binder differs from SWC\n{src}\nmismatches: {:#?}\nunmatched: {:#?}",
      c.mismatches,
      c.unmatched
    );
    assert!(c.items > 0, "{name}: nothing compared");
    items += c.items;
    if c.namespace_lookup {
      lookups += 1;
      let skipped = Options {
        skip_namespace_lookup: true,
        ..Options::default()
      };
      if let Outcome::Compared(without) = compare(name, src, swc_syntax(name), skipped)
        && !without.mismatches.is_empty()
      {
        needed.push(name.as_str());
      }
    }
  }
  println!(
    "{} files, {items} items, namespace pass in {lookups}, changes the partition in {}: {needed:?}",
    corpus.len(),
    needed.len()
  );
  assert!(lookups >= 20, "namespace pass ran in {lookups} files");
  assert!(needed.len() >= 10, "the pass mattered in {needed:?}");
}
