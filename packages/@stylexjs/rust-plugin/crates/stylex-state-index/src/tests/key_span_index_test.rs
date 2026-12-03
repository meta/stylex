#[cfg(test)]
mod key_span_index {

  use rustc_hash::FxHashSet;
  use stylex_oxc_ast::{
    Atom,
    ast::Program,
    span::Span,
    testing::{parse_program, tsx},
  };

  use crate::key_span_index::{FileOffset, KeySpanIndex, NamespaceKeyQuery};

  fn parse(source: &str) -> Program<'static> {
    parse_program(source, tsx())
  }

  fn keys(names: &[&str]) -> FxHashSet<Atom> {
    names.iter().map(|name| Atom::from(*name)).collect()
  }

  /// Builds a query with explicit ranking signals.
  fn query<'a>(
    key: &'a str,
    siblings: &[&str],
    value_keys: &[&str],
    target_offset: Option<u32>,
  ) -> NamespaceKeyQuery<'a> {
    // oxc offsets are file offsets, so target text indices are file offsets.
    NamespaceKeyQuery {
      namespace_key: key,
      sibling_keys: std::rc::Rc::new(keys(siblings)),
      namespace_value_keys: keys(value_keys),
      target_offset: target_offset.map(FileOffset::at),
      callee: None,
    }
  }

  /// Returns the 1-based line containing `needle`.
  fn line_of(source: &str, needle: &str) -> usize {
    let offset = match source.find(needle) {
      Some(offset) => offset,
      None => panic!("the fixture does not contain {needle}"),
    };

    source[..offset].matches('\n').count() + 1
  }

  /// Returns the 1-based span line.
  fn line_at(source: &str, span: Span) -> usize {
    assert!(
      !stylex_oxc_ast::ctxt::is_dummy(span),
      "the lookup resolved no position"
    );

    let offset = span.start as usize;

    source[..offset].matches('\n').count() + 1
  }

  fn resolved_line(source: &str, key: &str, siblings: &[&str], value_keys: &[&str]) -> usize {
    let module = parse(source);
    let span = KeySpanIndex::build(&module).resolve(&query(key, siblings, value_keys, None));

    line_at(source, span)
  }

  #[test]
  fn an_object_that_names_nothing_is_not_a_candidate() {
    let source = "\
const spread = stylex.create({
  ...base,
});
const styles = stylex.create({
  root: { color: 'red' },
});
";

    assert_eq!(
      resolved_line(source, "root", &["root"], &["color"]),
      line_of(source, "root: { color: 'red' }")
    );
  }
}
