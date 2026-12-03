use crate::ast_ext::BuilderExt;
use stylex_ast::ast::convertors::convert_atom_to_string;
use stylex_oxc_ast::{
  DUMMY_SP,
  allocator::Vec as ArenaVec,
  ast::{BindingPattern, ImportDeclaration, ImportOrExportKind, ImportPhase, Statement},
  clone_keep,
  span::GetSpan,
  visit::VisitMut,
};
use stylex_state::state_writers::fill_state_declarations;

use crate::StyleXTransform;
use stylex_enums::core::TransformationCycle;
use stylex_regex::regex::STYLEX_CONSTS_IMPORT_REGEX;

impl<'a> StyleXTransform<'a> {
  /// SWC's `visit_mut_module_items`: the program body, and the body of a TypeScript module
  /// block (module items in SWC).
  pub(crate) fn visit_mut_module_items_impl(
    &mut self,
    module_items: &mut ArenaVec<'a, Statement<'a>>,
  ) {
    match self.state.cycle {
      TransformationCycle::Discover => {
        // Pre-fill `state.declarations` for top-level var decls so lookups during the descent find
        // them; `fill_state_declarations` is idempotent.
        module_items.iter().for_each(|module_item| {
          if let Statement::VariableDeclaration(var_decl) = module_item {
            var_decl.declarations.iter().for_each(|decl| {
              if let BindingPattern::BindingIdentifier(_) = &decl.id {
                fill_state_declarations(&mut self.state, decl);
              }
            });
          }
        });

        // Single descent: finds imports, rewrites compiled-JSX sx attributes, counts references.
        for item in module_items.iter_mut() {
          self.visit_statement(item);
        }

        if !self.state.has_import_paths() {
          return;
        }

        if self.state.options.inject_stylex_side_effects {
          let b = &self.ast();
          let allocator = self.state.allocator();
          let side_effect_imports: Vec<_> = module_items
            .iter()
            .filter_map(|module_item| {
              if let Statement::ImportDeclaration(import_decl) = module_item {
                let source_path = convert_atom_to_string(&import_decl.source.value);
                STYLEX_CONSTS_IMPORT_REGEX
                  .is_match(&source_path)
                  .unwrap_or(false)
                  .then(|| {
                    let mut source = clone_keep(&import_decl.source, allocator);
                    source.span = DUMMY_SP;
                    source.raw = None;
                    Statement::ImportDeclaration(b.alloc(ImportDeclaration::new(
                      DUMMY_SP,
                      // SWC's empty specifier list is a bare `import 'source'`.
                      None,
                      source,
                      None::<ImportPhase>,
                      None,
                      ImportOrExportKind::Value,
                      b,
                    )))
                  })
              } else {
                None
              }
            })
            .collect();

          module_items.extend(side_effect_imports);
        }
      },
      TransformationCycle::TransformProducers | TransformationCycle::TransformConsumers => {
        // Pending items are merged once by `flush_pending_insertions` after the consumer walk.
        let parent_anchor = self.state.current_statement_anchor();
        for item in module_items.iter_mut() {
          if parent_anchor.is_none() {
            self.state.replace_statement_anchor(Some(item.span()));
          }
          self.visit_statement(item);
        }
        self.state.replace_statement_anchor(parent_anchor);
      },
      TransformationCycle::Finalize => {
        // Second pass clears dead code left by declaration transforms.
        for item in module_items.iter_mut() {
          self.visit_statement(item);
        }

        // Remove empty statements to avoid stray `;` in output.
        let kept = &self.kept_empty_statements;
        let removed = |module_item: &Statement<'_>| {
          matches!(module_item, Statement::EmptyStatement(empty) if !kept.contains(&empty.span.start))
            || matches!(module_item, Statement::ExportDeclaration(export) if matches!(&export.declaration, stylex_oxc_ast::ast::Declaration::VariableDeclaration(var) if var.declarations.is_empty()))
        };
        // The emitter removes them from the authored text (a namespace's body
        // is such a list too).
        for module_item in module_items.iter() {
          if removed(module_item) {
            self.emit_log.removed_statement(module_item.span());
          }
        }
        module_items.retain(|module_item| !removed(module_item));
      },
    }
  }
}
