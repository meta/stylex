//! `sx` runtime-binding answers no fixture reaches: a generated call with no position, and a
//! transform with no import source (fixtures are parsed and always seed the two defaults).

use stylex_oxc_ast::{
  ast::{ImportDeclarationSpecifier, Program, Statement},
  span::{SPAN, Span},
  visit::VisitMut,
};

use crate::transform::tests::prelude::{resolved_module, test_transform};

/// The `sx` prop and a rebinding of `stylex` sit in sibling functions; only positions show
/// the rebinding does not reach the prop.
const REBOUND_IN_A_SIBLING_FUNCTION: &str = r#"
  import * as stylex from '@stylexjs/stylex';

  export function Other(props) {
    const stylex = props.theme;
    return stylex;
  }

  export function Component(props) {
    return _jsx("div", { sx: props.style });
  }
"#;

/// Clears every position, as SWC's `DropSpan` did.
struct DropSpan;

impl<'a> VisitMut<'a> for DropSpan {
  fn visit_span(&mut self, span: &mut Span) {
    *span = SPAN;
  }
}

fn namespace_import_names(program: &Program<'_>) -> Vec<String> {
  program
    .body
    .iter()
    .filter_map(|item| match item {
      Statement::ImportDeclaration(import) => Some(import),
      _ => None,
    })
    .flat_map(|import| import.specifiers.iter().flatten())
    .filter_map(|specifier| match specifier {
      ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => {
        Some(namespace.local.name.to_string())
      },
      _ => None,
    })
    .collect()
}

/// Without a position the rebinding cannot be placed, so it over-injects rather than emit
/// `stylex.props(…)` against a possibly rebound binding.
#[test]
fn a_call_without_a_position_injects_a_uid_import_instead() {
  let mut transform = test_transform(|builder| builder.with_runtime_injection());
  let mut program = resolved_module(REBOUND_IN_A_SIBLING_FUNCTION);

  DropSpan.visit_program(&mut program);
  transform.transform_program(&mut program);

  assert_eq!(
    namespace_import_names(&program),
    vec!["_stylex".to_string(), "stylex".to_string()],
    "a uid namespace import was injected beside the one the module holds"
  );
}
