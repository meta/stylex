use std::{cmp::Ordering, rc::Rc};

use indexmap::IndexMap;
use stylex_macros::stylex_panic;
use stylex_structures::base_css_type::get_css_value;

use crate::{
  ast_ext::ExprExt,
  shared::{
    enums::data_structures::theme_vars::ThemeVars,
    utils::{
      core::define_vars_utils::{
        collect_vars_by_at_rules, theme_override_priority, wrap_with_at_rules,
      },
      validators::validate_theme_variables,
    },
  },
};
use stylex_ast::ast::convertors::{
  convert_key_value_to_str, get_key_values_from_object, key_value_name,
};
use stylex_constants::constants::{
  common::COMPILED_KEY,
  messages::{EXPECTED_CSS_VAR, EXPRESSION_IS_NOT_A_STRING, THEME_VARS_MUST_BE_OBJECT},
};
use stylex_state::resolution::convertors::convert_expr_to_str;
use stylex_state::{
  evaluate_result_value::EvaluateResultValue,
  flat_compiled_styles_value::FlatCompiledStylesValue,
  functions::FunctionMap,
  state_manager::StateManager,
  types::{FlatCompiledStyles, InjectableStylesMap},
};
use stylex_types::structures::injectable_style::InjectableStyle;
use stylex_utils::{collection::find_and_swap_remove, hash::create_hash};

pub(crate) fn stylex_create_theme<'a>(
  theme_vars: &EvaluateResultValue<'a>,
  variables: &EvaluateResultValue<'a>,
  state: &mut StateManager<'a>,
  typed_variables: &mut InjectableStylesMap,
) -> (FlatCompiledStyles<'a>, InjectableStylesMap) {
  // Reads the group name and variable-name source; refuses non-groups.
  let theme_group = validate_theme_variables(theme_vars, state);

  stylex_create_theme_from_group(theme_group, variables, state, typed_variables)
}

/// [`stylex_create_theme`] for a caller that has already read the variable group.
pub(crate) fn stylex_create_theme_from_group<'a>(
  theme_group: (String, ThemeVars<'a>),
  variables: &EvaluateResultValue<'a>,
  state: &mut StateManager<'a>,
  typed_variables: &mut InjectableStylesMap,
) -> (FlatCompiledStyles<'a>, InjectableStylesMap) {
  let (var_group_hash, mut theme_vars) = theme_group;
  let b = &stylex_oxc_ast::AstBuilder::new(state.allocator());

  let mut rules_by_at_rule = IndexMap::new();

  let variables_obj = match variables.as_expr().and_then(|expr| expr.as_object()) {
    Some(obj) => obj,
    None => stylex_panic!("{}", THEME_VARS_MUST_BE_OBJECT),
  };
  let mut variables_key_values = get_key_values_from_object(b, variables_obj);

  // Sort by the authored key name, borrowed.
  variables_key_values.sort_unstable_by(|left, right| {
    let (left, right) = (key_value_name(left), key_value_name(right));
    // UTF-16 order equals byte order for ASCII.
    if left.is_ascii() && right.is_ascii() {
      left.as_bytes().cmp(right.as_bytes())
    } else {
      left.encode_utf16().cmp(right.encode_utf16())
    }
  });

  for key_value in variables_key_values.into_iter() {
    let key = convert_key_value_to_str(key_value);

    let theme_vars_str_value = match &mut theme_vars {
      ThemeVars::Object(theme_vars_key_values) => {
        let theme_vars_item = match find_and_swap_remove(theme_vars_key_values, |key_value| {
          key_value_name(key_value) == key
        }) {
          Some(item) => item,
          None => stylex_panic!(
            "The referenced theme variable was not found. Ensure it was declared in defineVars()."
          ),
        };

        match convert_expr_to_str(&theme_vars_item.value, state, &FunctionMap::default()) {
          Some(s) => s,
          None => stylex_panic!("{}", EXPRESSION_IS_NOT_A_STRING),
        }
      },
      ThemeVars::Group(theme_ref) => match theme_ref.get(key.as_str()).as_css_var() {
        Some(v) => v.to_string(),
        None => stylex_panic!("{}", EXPECTED_CSS_VAR),
      },
    };

    let name_hash = theme_vars_str_value[6..theme_vars_str_value.len() - 1].to_string();

    let css_value = get_css_value(b, key_value);
    let css_expr: &'a stylex_oxc_ast::ast::Expression<'a> = state.allocator().alloc(css_value.0);

    let value = FlatCompiledStylesValue::Tuple(name_hash, css_expr, css_value.1);

    collect_vars_by_at_rules(b, &key, &value, &mut rules_by_at_rule, &[], typed_variables);
  }

  // Sort @-rules for a stable hash, with "default" first.
  rules_by_at_rule.sort_unstable_by(|left, _, right, _| {
    if left.as_str() == "default" {
      Ordering::Less
    } else if right.as_str() == "default" {
      Ordering::Greater
    } else {
      left.cmp(right)
    }
  });

  let declarations_by_at_rule = rules_by_at_rule
    .iter()
    .map(|(at_rule, rules)| (at_rule.as_str(), rules.join("")))
    .collect::<Vec<(&str, String)>>();

  let at_rules_string_for_hash = declarations_by_at_rule
    .iter()
    .map(|(at_rule, declarations)| wrap_with_at_rules(declarations, at_rule))
    .collect::<String>();

  let override_class_name = format!(
    "{}{}",
    state.options.class_name_prefix,
    create_hash(at_rules_string_for_hash.as_str())
  );

  let mut resolved_theme_vars = IndexMap::new();
  let mut styles_to_inject = IndexMap::new();

  for (at_rule, declarations) in declarations_by_at_rule.iter() {
    let rule = format!(".{override_class_name}, .{override_class_name}:root{{{declarations}}}");

    let priority = theme_override_priority(at_rule);

    let (suffix, ltr) = if *at_rule == "default" {
      (String::new(), rule)
    } else {
      (
        format!("-{}", create_hash(at_rule)),
        wrap_with_at_rules(&rule, at_rule),
      )
    };

    styles_to_inject.insert(
      format!("{}{}", override_class_name, suffix).into(),
      InjectableStyle::regular(ltr, Some(priority)),
    );
  }

  let theme_class = format!("{override_class_name} {var_group_hash}");

  resolved_theme_vars.insert(
    var_group_hash,
    Rc::new(FlatCompiledStylesValue::String(theme_class)),
  );

  resolved_theme_vars.insert(
    COMPILED_KEY.to_string(),
    Rc::new(FlatCompiledStylesValue::Bool(true)),
  );

  (resolved_theme_vars, styles_to_inject)
}
