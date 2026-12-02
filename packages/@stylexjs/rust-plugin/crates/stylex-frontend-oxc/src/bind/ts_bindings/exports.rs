//! Namespace export specifiers (`ts_bindings/exports.rs`).

use oxc_ast::ast::{ModuleDeclaration, Statement, TSNamespaceDeclarationBody};

use super::*;

/// `has_export_specifiers`: the body (or its innermost dotted body) has
/// `export {..}`, `export * ...`, `export default expr` or `export =`.
pub(super) fn has_export_specifiers(body: &TSNamespaceDeclarationBody<'_>) -> bool {
  match body {
    TSNamespaceDeclarationBody::TSModuleBlock(block) => block.body.iter().any(|item| {
      let Some(decl) = item.as_module_declaration() else {
        return false;
      };
      match decl {
        ModuleDeclaration::ExportNamedDeclaration(_)
        | ModuleDeclaration::ExportFromDeclaration(_)
        | ModuleDeclaration::ExportAllDeclaration(_)
        | ModuleDeclaration::TSExportAssignment(_) => true,
        ModuleDeclaration::ExportDefaultDeclaration(d) => d.declaration.is_expression(),
        _ => false,
      }
    }),
    TSNamespaceDeclarationBody::TSNamespaceDeclaration(decl) => has_export_specifiers(&decl.body),
  }
}

#[allow(dead_code)]
fn _statement_marker(_: &Statement<'_>) {}

impl TsBindings {
  pub(super) fn add_namespace_export(&mut self, export: NamespaceExport) {
    let Some(source) = self.declaration_id(&export.source) else {
      return;
    };
    let source_facts = &self.declarations[source.index()];
    if source_facts.owner != Some(export.body) {
      return;
    }
    let value = source_facts.value_space && !export.type_only;
    let ty = source_facts.type_space;
    let type_candidate = ty
      || export.type_only
      || source_facts.container.is_some()
      || self.declaration_alias(source).is_some();
    let ambient = source_facts.ambient;
    let id = (export.name.clone(), export.source.1);
    let renamed = id != export.source;
    if renamed && self.declaration_id(&id).is_some() {
      return;
    }
    let carrier = if renamed {
      self.register(id, Some(export.body))
    } else {
      source
    };
    let owner = self.bodies[export.body.index()].container;
    let member = self.add_member(owner, export.name);
    let facts = &mut self.members[member.index()];
    if value && facts.value.is_none() {
      facts.value = Some(carrier);
    }
    if type_candidate && facts.erased.is_none() {
      facts.erased = Some(carrier);
    }
    let facts = &mut self.declarations[carrier.index()];
    facts.ambient = ambient;
    facts.member = Some(member);
    facts.value_space |= value;
    facts.type_space |= ty;
    if renamed {
      facts.export_target = Some(source);
    }
  }
}
