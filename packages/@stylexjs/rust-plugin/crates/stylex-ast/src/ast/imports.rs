//! Reading what an import specifier brings into scope.

use stylex_oxc_ast::ast::{BindingIdentifier, ImportDeclarationSpecifier};

/// The name a specifier binds locally, whichever import form it takes.
pub fn local_binding_of<'b, 'a>(
  specifier: &'b ImportDeclarationSpecifier<'a>,
) -> &'b BindingIdentifier<'a> {
  match specifier {
    ImportDeclarationSpecifier::ImportSpecifier(named) => &named.local,
    ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => &default.local,
    ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => &namespace.local,
  }
}
