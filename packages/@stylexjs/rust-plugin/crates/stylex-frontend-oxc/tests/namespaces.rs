//! TypeScript namespace shapes (`tests/namespaces/*`): the binder, with its
//! namespace pass, must give each file's golden partition (SWC's resolver's
//! when written). Also checks that the corpus needs the pass: without it,
//! files that merge, alias or export by specifier bind differently.

#[path = "support/binder_golden.rs"]
mod binder_golden;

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
fn namespace_shapes_bind_like_their_goldens() {
  use oxc_allocator::Allocator;
  use stylex_frontend_oxc::bind::Bindings;
  use stylex_frontend_oxc::{Dialect, SourceType, parse_program};
  let corpus = corpus();
  assert!(corpus.len() >= 25, "{} files", corpus.len());
  let (mut lookups, mut needed) = (0, Vec::new());
  for (name, src) in &corpus {
    binder_golden::check(name, src);
    let dialect = if name.ends_with(".tsx") {
      Dialect::Tsx
    } else {
      Dialect::TypeScript
    };
    let allocator = Allocator::default();
    let program = parse_program(&allocator, src, dialect, SourceType::Module)
      .expect("parses")
      .program;
    let with = Bindings::new(&program, true);
    if with.namespace_pass() {
      lookups += 1;
      let without = Bindings::without_namespace_pass(&program, true);
      let partition = |b: &Bindings| {
        let mut idents: Vec<_> = b.idents().collect();
        idents.sort_by_key(|(offset, _)| *offset);
        let mut names = std::collections::HashMap::new();
        idents
          .into_iter()
          .map(|(offset, ctxt)| {
            let next = names.len();
            (offset, *names.entry(ctxt.as_u32()).or_insert(next))
          })
          .collect::<Vec<_>>()
      };
      if partition(&with) != partition(&without) {
        needed.push(name.as_str());
      }
    }
  }
  assert!(lookups >= 20, "namespace pass ran in {lookups} files");
  assert!(needed.len() >= 10, "the pass mattered in {needed:?}");
}
