use stylex_ast::ast::convertors::convert_atom_to_string;
use stylex_oxc_ast::{
  Atom, IdentLike,
  ast::{
    ImportDeclaration as ImportDecl, ImportDeclarationSpecifier as ImportSpecifier,
    ImportOrExportKind, ImportSpecifier as ImportNamedSpecifier, ModuleExportName,
  },
};

use crate::StyleXTransform;
use stylex_atoms::transform::ATOMS_SOURCE;
use stylex_enums::core::TransformationCycle;
use stylex_state::state_manager::ImportKind;
use stylex_structures::named_import_source::ImportSources;

/// The name a named specifier imports: SWC's `imported` (`None` when it equals the local).
fn imported_name(import_specifier: &ImportNamedSpecifier<'_>) -> String {
  match &import_specifier.imported {
    ModuleExportName::IdentifierName(ident) => ident.name.to_string(),
    ModuleExportName::IdentifierReference(ident) => ident.name.to_string(),
    ModuleExportName::StringLiteral(strng) => convert_atom_to_string(&strng.value),
  }
}

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_import_decl_impl(&mut self, import_decl: &mut ImportDecl<'a>) {
    if self.state.cycle == TransformationCycle::Discover {
      self.state.record_authored_import_span(import_decl.span);
      if import_decl.import_kind == ImportOrExportKind::Type {
        return;
      }

      self.state.push_top_import(import_decl);

      let source_path = convert_atom_to_string(&import_decl.source.value);
      let specifiers: &[_] = import_decl.specifiers.as_deref().map_or(&[], |list| list);

      // Record `@stylexjs/atoms` imports for the atoms pass; not a StyleX API import source.
      if source_path == ATOMS_SOURCE {
        for specifier in specifiers {
          match specifier {
            ImportSpecifier::ImportNamespaceSpecifier(import_specifier) => {
              self
                .state
                .atom_imports
                .insert(import_specifier.local.to_id(), "*".to_string());
            },
            ImportSpecifier::ImportDefaultSpecifier(import_specifier) => {
              self
                .state
                .atom_imports
                .insert(import_specifier.local.to_id(), "*".to_string());
            },
            ImportSpecifier::ImportSpecifier(import_specifier) => {
              if import_specifier.import_kind == ImportOrExportKind::Type {
                continue;
              }
              self.state.atom_imports.insert(
                import_specifier.local.to_id(),
                imported_name(import_specifier),
              );
            },
          }
        }

        return;
      }

      let is_import_source = self.state.is_import_source(&source_path);
      let has_named_import_source = self.state.import_as(&source_path).is_some();

      for specifier in specifiers {
        match &specifier {
          ImportSpecifier::ImportDefaultSpecifier(import_specifier) => {
            if is_import_source && !has_named_import_source {
              let local_name = import_specifier.local.name.to_string();

              self.state.insert_import_path(source_path.clone());

              self
                .state
                .insert_stylex_namespace_binding(import_specifier.local.to_id());
              self
                .state
                .insert_stylex_import(ImportSources::Regular(local_name));
            }
          },
          ImportSpecifier::ImportNamespaceSpecifier(import_specifier) => {
            if is_import_source && !has_named_import_source {
              let local_name = import_specifier.local.name.to_string();

              self.state.insert_import_path(source_path.clone());

              self
                .state
                .insert_stylex_namespace_binding(import_specifier.local.to_id());
              self
                .state
                .insert_stylex_import(ImportSources::Regular(local_name));
            }
          },
          ImportSpecifier::ImportSpecifier(import_specifier) => {
            if import_specifier.import_kind == ImportOrExportKind::Type {
              continue;
            }
            if is_import_source {
              let local_name = import_specifier.local.name.to_string();

              self.fill_stylex_create_import(
                &source_path,
                imported_name(import_specifier),
                &local_name,
                import_specifier,
              );
            }
          },
        };
      }
    }
  }

  fn fill_stylex_create_import(
    &mut self,
    source_path: &str,
    imported_name: String,
    local_name: &str,
    import_specifier: &ImportNamedSpecifier<'a>,
  ) {
    let import_alias = self.state.import_as(source_path);
    let has_import_alias = import_alias.is_some();
    let import_alias_matches = import_alias.is_some_and(|alias| alias.eq(&imported_name));

    if import_alias_matches {
      self
        .state
        .insert_stylex_namespace_binding(import_specifier.local.to_id());
      self.state.insert_import_path(source_path.to_owned());

      self
        .state
        .insert_stylex_import(ImportSources::Regular(local_name.to_string()));
    }

    if !has_import_alias {
      self.state.insert_import_path(source_path.to_string());

      let local_name_ident_atom = Atom::from(import_specifier.local.name.as_str());

      if let Some(kind) = ImportKind::from_import_name(imported_name.as_str()) {
        self
          .state
          .insert_stylex_api_binding(kind, import_specifier.local.to_id());
        self
          .state
          .insert_stylex_api_import(kind, local_name_ident_atom);
      }
    }
  }
}
