use std::rc::Rc;

use stylex_macros::stylex_panic;
use stylex_types::structures::style_key::RuleKey;
use stylex_utils::collections::{FxIndexMap as IndexMap, FxIndexSet as IndexSet};

use crate::shared::{
  structures::pre_rule::{CompiledResult, ComputedStyle, PreRule, PreRules},
  style_host::StyleHost,
  utils::{
    core::flatten_raw_style_object::flatten_raw_style_object, style_validators::validate_namespace,
    values::node_to_str,
  },
};
use stylex_constants::constants::{common::COMPILED_KEY, messages::EXPRESSION_IS_NOT_A_STRING};
use stylex_state::{
  flat_compiled_styles_value::FlatCompiledStylesValue,
  types::{
    ClassPathsInNamespace, ClassPathsMap, FlatCompiledStyles, InjectableStylesMap, StylesObjectMap,
  },
};
use stylex_types::enums::data_structures::injectable_style::InjectableStyleKind;
use stylex_utils::hash::create_short_hash;
use stylex_values::{KeyValue, Node};

/// One namespace of a `stylex.create` argument: the key it was written under
/// and its style properties, in order.
pub(crate) type CreateNamespace = (Node, Vec<KeyValue>);

pub(crate) fn stylex_create_set(
  namespaces: Vec<CreateNamespace>,
  host: &mut dyn StyleHost,
) -> (StylesObjectMap, InjectableStylesMap, ClassPathsMap) {
  let mut resolved_namespaces =
    IndexMap::with_capacity_and_hasher(namespaces.len(), Default::default());
  let mut injected_styles_map = IndexMap::default();
  let mut namespace_to_class_paths =
    IndexMap::with_capacity_and_hasher(namespaces.len(), Default::default());

  for (namespace_name, namespace) in namespaces {
    validate_namespace(&namespace.iter().collect::<Vec<_>>(), &[], host);

    // Flattened map: a repeated property keeps its first position.
    let mut flattened_namespace = flatten_raw_style_object(namespace, host);
    let traversal_state = host.state();

    let compiled_namespace_tuples = flattened_namespace
      .iter_mut()
      .map(|(key, value)| {
        let key = if traversal_state.options().enable_minified_keys && !key.starts_with("--") {
          let mut hash_input = String::with_capacity(2 + key.len());
          hash_input.push_str("<>");
          hash_input.push_str(key);
          let hashed_key = create_short_hash(&hash_input);
          let debug = traversal_state.options().debug;
          let mut minified =
            String::with_capacity(if debug { key.len() + 2 } else { 1 } + hashed_key.len());
          if debug {
            minified.push_str(key);
            minified.push_str("-k");
          } else {
            minified.push('k');
          }
          minified.push_str(&hashed_key);
          minified
        } else {
          key.clone()
        };

        let compiled_value = match value {
          PreRules::PreRuleSet(rule_set) => rule_set.compiled(traversal_state),
          PreRules::StylesPreRule(styles_pre_rule) => styles_pre_rule.compiled(traversal_state),
          PreRules::NullPreRule(rule_set) => rule_set.compiled(traversal_state),
        };
        (key, compiled_value)
      })
      .collect::<Vec<(String, CompiledResult)>>();

    let mut namespace_obj: FlatCompiledStyles =
      IndexMap::with_capacity_and_hasher(compiled_namespace_tuples.len() + 1, Default::default());
    let mut class_paths_in_namespace: ClassPathsInNamespace =
      IndexMap::with_capacity_and_hasher(compiled_namespace_tuples.len(), Default::default());
    injected_styles_map.reserve(compiled_namespace_tuples.len());

    for (key, value) in compiled_namespace_tuples {
      match value {
        CompiledResult::ComputedStyles(class_name_tuples) => {
          // One rule (the usual case) is its own class name list.
          let class_name = match class_name_tuples.as_slice() {
            [ComputedStyle(only, _, _)] => only.as_str().to_owned(),
            _ => {
              let mut unique_class_names = IndexSet::default();

              for ComputedStyle(class_name, _, _) in class_name_tuples.iter() {
                unique_class_names.insert(class_name.as_str());
              }

              unique_class_names
                .iter()
                .copied()
                .collect::<Vec<&str>>()
                .join(" ")
            },
          };

          namespace_obj.insert(
            key,
            if !class_name.is_empty() {
              Rc::new(FlatCompiledStylesValue::String(class_name))
            } else {
              Rc::new(FlatCompiledStylesValue::Null)
            },
          );

          for ComputedStyle(class_name, injectable_styles, classes_to_original_path) in
            class_name_tuples.into_iter()
          {
            class_paths_in_namespace.extend(
              classes_to_original_path
                .into_iter()
                .map(|(class_name, original_path)| (class_name.into_string(), original_path)),
            );
            injected_styles_map
              .entry(RuleKey::from(class_name.into_string()))
              .or_insert_with(move || Rc::new(InjectableStyleKind::Regular(injectable_styles)));
          }
        },
        _ => {
          namespace_obj.insert(key, Rc::new(FlatCompiledStylesValue::Null));
        },
      }
    }

    let resolved_namespace_name = match node_to_str(&namespace_name, host) {
      Some(s) => s,
      None => stylex_panic!("{}", EXPRESSION_IS_NOT_A_STRING),
    };

    namespace_obj.insert(
      COMPILED_KEY.to_owned(),
      Rc::new(FlatCompiledStylesValue::Bool(true)),
    );

    resolved_namespaces.insert(resolved_namespace_name.clone(), Rc::new(namespace_obj));

    namespace_to_class_paths.insert(resolved_namespace_name, Rc::new(class_paths_in_namespace));
  }

  (
    resolved_namespaces,
    injected_styles_map,
    namespace_to_class_paths,
  )
}
