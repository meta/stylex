//! Readers of folded values that need the front end: identifiers resolve
//! through the [`ValueHost`].

use stylex_structures::value_read::literal_text;
use stylex_values::{Node, OpaqueKind, Value, ValueHost};

/// The string a value spells: a literal's text, or the text of the literal an
/// identifier's binding is initialised with; `None` for anything else.
pub(crate) fn node_to_str(node: &Node, host: &mut dyn ValueHost) -> Option<String> {
  match &node.value {
    Value::Opaque(opaque) if matches!(opaque.kind, OpaqueKind::Ident(_)) => {
      ident_to_string(node, host)
    },
    value if value.is_literal() => literal_text(value),
    _ => None,
  }
}

/// The string the binding behind an identifier spells, through chains of identifiers.
fn ident_to_string(node: &Node, host: &mut dyn ValueHost) -> Option<String> {
  let initializer = host.resolve_ident(node)?;

  match &initializer.value {
    value if value.is_literal() => literal_text(value),
    Value::Opaque(opaque) if matches!(opaque.kind, OpaqueKind::Ident(_)) => {
      ident_to_string(&initializer, host)
    },
    _ => None,
  }
}
