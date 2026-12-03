use std::collections::hash_map::Entry;

use rustc_hash::{FxHashMap, FxHashSet};
use stylex_oxc_ast::{
  Atom, Id, IdentLike,
  allocator::Vec as ArenaVec,
  ast::{
    BindingPattern, BindingProperty, CallExpression as CallExpr, Expression as Expr,
    ObjectExpression, ObjectPropertyKind, PropertyKey, VariableDeclarator as VarDeclarator,
  },
  visit::walk_mut,
};
use stylex_state::state_writers::fill_unvisited_state_declarations;

use stylex_ast::ast::convertors::{convert_str_lit_to_string, init_call, normalize_expr};
use stylex_ast::ast::views::{as_key_value, prop_name, prop_name_of};
use stylex_enums::{
  style_vars_to_keep::{NonNullProp, NonNullProps},
  top_level_expression::TopLevelExpressionKind,
};
use stylex_structures::{
  style_vars_to_keep::StyleVarsToKeep, top_level_expression::TopLevelExpression,
};

use crate::StyleXTransform;
use stylex_ast::ast::keys::namespace_name_from_prop_key;
use stylex_atoms::transform::ATOMS_SOURCE;
use stylex_enums::core::TransformationCycle;
use stylex_state::state_manager::{DeclId, ImportKind};
use stylex_structures::named_import_source::ImportSources;

impl<'a> StyleXTransform<'a> {
  pub(crate) fn visit_mut_var_declarator_impl(&mut self, var_declarator: &mut VarDeclarator<'a>) {
    match self.state.cycle {
      TransformationCycle::Discover => {
        fill_unvisited_state_declarations(&mut self.state, var_declarator);
        self.discover_commonjs_stylex_require(var_declarator);
        self.discover_commonjs_atoms_require(var_declarator);

        walk_mut::walk_variable_declarator(self, var_declarator);
      },
      TransformationCycle::Finalize => {
        let mut vars_to_keep: FxHashMap<DeclId<'a>, NonNullProps> = FxHashMap::default();

        for StyleVarsToKeep(var_id, namespace_name, _) in self.state.style_vars_to_keep.iter() {
          match vars_to_keep.entry(*var_id) {
            Entry::Occupied(mut entry) => {
              let entry_value = entry.get_mut();

              if let NonNullProps::Vec(vec) = entry_value {
                match namespace_name {
                  NonNullProp::Atom(id) => {
                    vec.push(id.clone());
                  },
                  _ => {
                    *entry_value = NonNullProps::True;
                  },
                }
              }
            },
            Entry::Vacant(entry) => {
              let value = match namespace_name {
                NonNullProp::Atom(namespace_name) => {
                  NonNullProps::Vec(vec![namespace_name.clone()])
                },
                NonNullProp::True => NonNullProps::True,
              };

              entry.insert(value);
            },
          }
        }

        // Look up the style variable and its top-level expression by binding name.
        if let Some((binding, init)) = self.state.matching_style_var(var_declarator) {
          let declared_as_a_statement = matches!(
            self
              .state
              .find_top_level_expr_named(&Atom::from(binding.name.as_str()), init),
            Some(TopLevelExpression(TopLevelExpressionKind::Stmt, _, _))
          );

          let var_id = binding.to_id();

          if declared_as_a_statement
            && let Some(Expr::ObjectExpression(object)) = var_declarator.init.as_mut()
          {
            // A set: the sweep below queries it once per prop.
            let namespaces_to_keep: FxHashSet<Atom> = match vars_to_keep.get(&var_id) {
              Some(NonNullProps::Vec(vec)) => vec.iter().cloned().collect(),
              _ => FxHashSet::default(),
            };

            if !namespaces_to_keep.is_empty() {
              self.retain_object_props(object, &namespaces_to_keep, &var_id);
            }
          }
        }
      },
      _ => walk_mut::walk_variable_declarator(self, var_declarator),
    }
  }

  fn discover_commonjs_stylex_require(&mut self, var_declarator: &VarDeclarator<'a>) {
    let Some(call) = init_call(var_declarator) else {
      return;
    };

    let Some(source_path) = get_stylex_require_source(call, &self.state) else {
      return;
    };

    let has_named_import_source = self.state.import_as(&source_path).is_some();

    let import_alias = self.state.import_as(&source_path).map(str::to_string);

    match &var_declarator.id {
      BindingPattern::BindingIdentifier(local) if !has_named_import_source => {
        self.state.insert_stylex_namespace_binding(local.to_id());
        self.state.insert_import_path(source_path);
        self
          .state
          .insert_stylex_import(ImportSources::Regular(local.name.to_string()));
      },
      BindingPattern::BindingIdentifier(_) => {},
      BindingPattern::ObjectPattern(object) => {
        // Mirror ES named imports: with an `import_sources: [{ from, as }]` alias, only a
        // destructured prop matching the alias registers as the namespace; otherwise track
        // every prop that maps to a known `ImportKind`.
        self.state.insert_import_path(source_path);

        for prop in &object.properties {
          let Some((imported_name, local_name, local_id)) = destructured_require_prop(prop) else {
            continue;
          };

          match &import_alias {
            Some(alias) => {
              if imported_name == *alias {
                self.state.insert_stylex_namespace_binding(local_id);
                self
                  .state
                  .insert_stylex_import(ImportSources::Regular(local_name.to_string()));
              }
            },
            None => {
              if let Some(kind) = ImportKind::from_import_name(imported_name.as_str()) {
                self.state.insert_stylex_api_binding(kind, local_id);
                self.state.insert_stylex_api_import(kind, local_name);
              }
            },
          }
        }
      },
      _ => {},
    }
  }

  /// Records `@stylexjs/atoms` imports introduced via CommonJS `require`.
  ///
  /// - `const css = require('@stylexjs/atoms')` → `css` maps to `"*"`
  /// - `const { color, padding: p } = require('@stylexjs/atoms')` → `color`
  ///   maps to `"color"` and `p` maps to `"padding"`
  fn discover_commonjs_atoms_require(&mut self, var_declarator: &VarDeclarator<'a>) {
    let Some(call) = init_call(var_declarator) else {
      return;
    };

    if !is_atoms_require(call, &self.state) {
      return;
    }

    match &var_declarator.id {
      BindingPattern::BindingIdentifier(local) => {
        self
          .state
          .atom_imports
          .insert(local.to_id(), "*".to_string());
      },
      BindingPattern::ObjectPattern(object) => {
        for prop in &object.properties {
          if let Some((imported_name, _local_name, local_id)) = destructured_require_prop(prop) {
            self.state.atom_imports.insert(local_id, imported_name);
          }
        }
      },
      _ => {},
    }
  }

  /// Sweeps the props of a compiled style object down to the namespaces the module still reads.
  /// Leaves the object unchanged if any prop is not a named key-value.
  fn retain_object_props(
    &self,
    object: &mut ObjectExpression<'a>,
    namespaces_to_keep: &FxHashSet<Atom>,
    var_id: &DeclId<'a>,
  ) {
    // A `None` namespace leaves the whole object unswept.
    let mut namespace_names = Vec::with_capacity(object.properties.len());

    for object_prop in object.properties.iter() {
      match as_key_value(object_prop)
        .and_then(|key_value| namespace_name_from_prop_key(prop_name(key_value)))
      {
        Some(namespace_name) => namespace_names.push(namespace_name),
        None => return,
      }
    }

    // What each namespace keeps of its null declarations, gathered in one pass; `None` keeps the
    // namespace whole.
    let mut nulls_by_namespace: FxHashMap<&Atom, Option<Vec<Atom>>> = FxHashMap::default();

    for StyleVarsToKeep(var, recorded_name, prop) in self.state.style_vars_to_keep.iter() {
      // `True` means the whole style variable is read, not one namespace.
      let NonNullProp::Atom(recorded_name) = recorded_name else {
        continue;
      };

      if var != var_id {
        continue;
      }

      let nulls = nulls_by_namespace
        .entry(recorded_name)
        .or_insert_with(|| Some(Vec::new()));

      match prop {
        // An entry keeping the namespace whole overrides any names lists.
        NonNullProps::Vec(vec) => {
          if let Some(nulls) = nulls {
            nulls.extend(vec.iter().cloned());
          }
        },
        NonNullProps::True => *nulls = None,
      }
    }

    let allocator = self.state.allocator();
    let old = std::mem::replace(&mut object.properties, ArenaVec::new_in(&allocator));
    let mut props: ArenaVec<'a, ObjectPropertyKind<'a>> =
      ArenaVec::with_capacity_in(old.len(), &allocator);

    for (mut object_prop, namespace_name) in old.into_iter().zip(namespace_names) {
      if !namespaces_to_keep.contains(&namespace_name) {
        continue;
      }

      let nulls_to_keep: Option<&[Atom]> = match nulls_by_namespace.get(&namespace_name) {
        // One entry keeps this namespace whole, so nothing is swept out of it.
        Some(None) => None,
        Some(Some(nulls)) => Some(nulls),
        // Nothing recorded for the namespace: drop every null declaration.
        None => Some(&[]),
      };

      if let Some(nulls_to_keep) = nulls_to_keep
        && let ObjectPropertyKind::ObjectProperty(key_value) = &mut object_prop
        && let Expr::ObjectExpression(style_object) = &mut key_value.value
      {
        retain_style_props(style_object, nulls_to_keep);
      }

      props.push(object_prop)
    }

    object.properties = props;
  }
}

/// The module a `require` call names, ignoring parentheses around the callee and argument.
/// Shared by the StyleX and atoms sources so both read spellings the same way.
fn required_module<'a>(
  call: &CallExpr<'a>,
  state: &stylex_state::state_manager::StateManager<'a>,
) -> Option<String> {
  let is_require_call = matches!(
    normalize_expr(&call.callee),
    Expr::Identifier(ident) if ident.name == "require" && !state.declares_binding(&**ident)
  );

  if !is_require_call {
    return None;
  }

  let first_arg = call.arguments.first()?.as_expression()?;

  match normalize_expr(first_arg) {
    Expr::StringLiteral(strng) => Some(convert_str_lit_to_string(strng)),
    _ => None,
  }
}

fn get_stylex_require_source<'a>(
  call: &CallExpr<'a>,
  state: &stylex_state::state_manager::StateManager<'a>,
) -> Option<String> {
  let source_path = required_module(call, state)?;

  state.is_import_source(&source_path).then_some(source_path)
}

/// Whether a call expression is `require('@stylexjs/atoms')`.
fn is_atoms_require<'a>(
  call: &CallExpr<'a>,
  state: &stylex_state::state_manager::StateManager<'a>,
) -> bool {
  required_module(call, state).is_some_and(|source_path| source_path == ATOMS_SOURCE)
}

/// A destructured `require` property: SWC's `ObjectPatProp::Assign` (shorthand, with or without
/// a default) or `ObjectPatProp::KeyValue`.
fn destructured_require_prop<'a>(prop: &BindingProperty<'a>) -> Option<(String, Atom, Id<'a>)> {
  if prop.shorthand {
    let (name, id) = local_binding_from_pat(&prop.value)?;
    return Some((name.to_string(), name, id));
  }
  let imported_name = namespace_name_from_prop_key(prop_name_of(&prop.key, prop.computed))?;
  let (local_name, local_id) = local_binding_from_pat(&prop.value)?;

  Some((imported_name.to_string(), local_name, local_id))
}

fn local_binding_from_pat<'a>(pat: &BindingPattern<'a>) -> Option<(Atom, Id<'a>)> {
  match pat {
    BindingPattern::BindingIdentifier(local) => {
      Some((Atom::from(local.name.as_str()), local.to_id()))
    },
    BindingPattern::AssignmentPattern(assign) => local_binding_from_pat(&assign.left),
    _ => None,
  }
}

fn retain_style_props(style_object: &mut ObjectExpression<'_>, nulls_to_keep: &[Atom]) {
  style_object.properties.retain(|prop| match prop {
    // Only a key-value can hold `null`; shorthands are matched without expanding them.
    ObjectPropertyKind::ObjectProperty(property) => match as_key_value(prop) {
      Some(key_value) if matches!(key_value.value, Expr::NullLiteral(_)) => {
        // Matches Babel's Program.exit sweep: Identifier, StringLiteral and numeric keys are
        // read before pruning a null reset (2d42d72 src/index.js:267-289).
        match (&property.key, property.computed) {
          (PropertyKey::StaticIdentifier(_), false)
          | (PropertyKey::StringLiteral(_), false)
          | (PropertyKey::NumericLiteral(_), false) => {
            namespace_name_from_prop_key(prop_name(key_value))
              .is_none_or(|key| nulls_to_keep.contains(&key))
          },
          _ => true,
        }
      },
      _ => true,
    },
    ObjectPropertyKind::SpreadProperty(_) => true,
  });
}

#[cfg(test)]
#[path = "tests/style_var_sweep_test.rs"]
mod tests;
