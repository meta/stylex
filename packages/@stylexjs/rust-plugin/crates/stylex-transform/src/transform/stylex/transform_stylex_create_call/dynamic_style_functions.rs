use super::*;
use crate::shared::utils::core::js_to_ast::{
  CompiledNamespaces, CompiledValues, NamedProp, named_props_to_object, namespaces_to_object,
};
use std::borrow::Cow;
use stylex_css::utils::pseudo::is_pseudo_selector;
use stylex_oxc_ast::{
  AstBuilder,
  ast::{
    ArrayExpressionElement, ArrowFunctionExpression as ArrowExpr, BinaryOperator, LogicalOperator,
  },
  clone_keep,
};
use stylex_state::types::{ClassPathsInNamespace, ClassPathsMap, DynamicFns, TInlineStyles};

/// Class-name expression one compiled property contributes, and whether it stayed static.
struct PropClassNames<'a> {
  /// The concatenation the property's value becomes.
  joined: Expr<'a>,
  /// False once any class name became conditional; picks the static or conditional object.
  is_static: bool,
  /// Last unsafe value; a single-class property is guarded against undefined separately.
  controlling_expr: Option<&'a Expr<'a>>,
}

/// Assemble one compiled property's class names into the expression it emits.
fn class_names_for_prop<'a>(
  b: &AstBuilder<'a>,
  class_list: &[String],
  dynamic_styles: &[DynamicStyle<'a>],
  orig_class_paths: &IndexMap<&str, String>,
  nullish_var_expressions: &FxHashMap<String, &'a Expr<'a>>,
  injected_styles: &InjectableStylesMap,
) -> PropClassNames<'a> {
  let mut is_static = true;
  let mut controlling_expr = None;
  let mut expr_list = Vec::with_capacity(class_list.len());

  for (index, cls) in class_list.iter().enumerate() {
    let class_path = orig_class_paths.get(cls.as_str());

    let expr = dynamic_styles
      .iter()
      .find(|dynamic_style| class_path == Some(&dynamic_style.path))
      .map(|dynamic_style| dynamic_style.expression);

    let expr = if expr.is_none() && !nullish_var_expressions.is_empty() {
      injected_styles
        .get(cls.as_str())
        .and_then(|style| extract_expr_from_rule(style.rule_text(), nullish_var_expressions))
    } else {
      expr
    };

    // The last class needs no trailing separator.
    let cls_with_space: Cow<'_, str> = if index + 1 == class_list.len() {
      Cow::Borrowed(cls.as_str())
    } else {
      Cow::Owned(format!("{cls} "))
    };

    if let Some(expr) = expr.filter(|e| !is_safe_to_skip_null_check(e)) {
      is_static = false;
      controlling_expr = Some(expr);
      expr_list.push(create_cond_expr(
        b,
        create_bin_expr(
          b,
          BinaryOperator::Inequality,
          clone_keep(expr, b.arena()),
          create_null_expr(b),
        ),
        create_string_expr(b, &cls_with_space),
        create_string_expr(b, ""),
      ));
    } else {
      expr_list.push(create_string_expr(b, &cls_with_space));
    }
  }

  let joined = expr_list
    .into_iter()
    .reduce(|acc, curr| create_bin_expr(b, BinaryOperator::Addition, acc, curr))
    .unwrap_or_else(|| create_string_expr(b, ""));

  PropClassNames {
    joined,
    is_static,
    controlling_expr,
  }
}

/// The dynamic styles one namespace declares, keyed by the path each claims.
/// Each `key` is a non-empty prefix of its path ending at a property; the shorthand rewrite
/// in `helpers.rs` relies on both.
fn dynamic_styles_of_namespace<'a>(
  inline_styles: &TInlineStyles<'a>,
  style_resolution: &StyleResolution,
) -> Vec<DynamicStyle<'a>> {
  let dynamic_styles: Vec<DynamicStyle<'a>> = inline_styles
    .iter()
    .map(|(var_name, style)| {
      let steps = style
        .path
        .iter()
        .position(|step| !is_pseudo_selector(step) && !step.starts_with('@'))
        .map_or(0, |index| index + 1);

      let key = style.path[..steps].join("_");

      DynamicStyle {
        expression: style.original_expression,
        key,
        path: style.path.join("_"),
        var_name: var_name.clone(),
      }
    })
    .collect();

  if *style_resolution == StyleResolution::LegacyExpandShorthands {
    legacy_expand_shorthands(dynamic_styles)
  } else {
    dynamic_styles
  }
}

/// One namespace's class paths, each joined into the path dynamic styles are keyed by.
/// A missing or class-less namespace yields an empty map.
fn joined_class_paths(namespace: Option<&Rc<ClassPathsInNamespace>>) -> IndexMap<&str, String> {
  namespace
    .into_iter()
    .flat_map(|paths| paths.iter())
    .map(|(class_name, class_paths)| (class_name.as_str(), class_paths.join("_")))
    .collect()
}

/// The arrow function a dynamic namespace becomes; argument-independent class names are
/// hoisted to a module constant.
fn dynamic_namespace_fn<'a>(
  state: &mut StateManager<'a>,
  original: &ArrowExpr<'a>,
  inline_styles: &TInlineStyles<'a>,
  values: CompiledValues<'_, 'a>,
  orig_class_paths: &IndexMap<&str, String>,
  injected_styles: &InjectableStylesMap,
) -> Expr<'a> {
  let b = &AstBuilder::new(state.allocator());
  let dynamic_styles = dynamic_styles_of_namespace(inline_styles, &state.options.style_resolution);

  let nullish_var_expressions: FxHashMap<String, &'a Expr<'a>> = dynamic_styles
    .iter()
    .filter(|dynamic_style| has_explicit_nullish_fallback(dynamic_style.expression))
    .map(|dynamic_style| (dynamic_style.var_name.clone(), dynamic_style.expression))
    .collect();

  let mut css_tag_value = Expr::new_boolean_literal(DUMMY_SP, true, b);

  let mut static_props = Vec::with_capacity(values.len());
  let mut conditional_props = Vec::with_capacity(values.len());
  let mut guarded_props = Vec::new();

  for NamedProp { key, value } in values {
    if key == COMPILED_KEY {
      css_tag_value = value;
      continue;
    }

    // A shorthand's longhand reset stays `null`, as in static styles (upstream #2055).
    if matches!(value, Expr::NullLiteral(_)) {
      static_props.push(create_key_value_prop(b, key, value));
      continue;
    }

    let class_list = convert_lit_to_string(&value)
      .map(|classes| {
        classes
          .split_whitespace()
          .map(str::to_owned)
          .collect::<Vec<String>>()
      })
      .unwrap_or_default();

    // No guard on an empty class list: a property with no class name (an unset) must keep its
    // key, spelled `""`, to unset earlier declarations when styles merge.
    let PropClassNames {
      joined,
      is_static,
      controlling_expr,
    } = class_names_for_prop(
      b,
      &class_list,
      &dynamic_styles,
      orig_class_paths,
      &nullish_var_expressions,
      injected_styles,
    );

    let prop = create_key_value_prop(b, key, joined);

    if is_static {
      static_props.push(prop);
    } else if class_list.len() == 1 {
      guarded_props.push((
        prop,
        controlling_expr.expect("an unsafe class owns its controlling expression"),
      ));
    } else {
      conditional_props.push(prop);
    }
  }

  // The custom properties carrying the authored values.
  let mut fn_value = create_object_expression(
    b,
    inline_styles
      .iter()
      .map(|(key, style)| {
        create_key_value_prop(b, key.as_str(), clone_keep(style.expression, b.arena()))
      })
      .collect(),
  );

  let mut array_elements = Vec::new();

  if !static_props.is_empty() {
    static_props.push(stylex_ast::ast::factories::create_str_key_value_prop(
      b,
      COMPILED_KEY,
      clone_keep(&css_tag_value, b.arena()),
    ));

    let hoisted = hoist_expression(create_object_expression(b, static_props), state);

    state.push_declaration(&create_string_var_declarator(
      b,
      stylex_oxc_ast::binding_from(b, &hoisted),
      "hoisted variable",
    ));

    array_elements.push(ArrayExpressionElement::from(Expr::Identifier(
      b.alloc(hoisted),
    )));
  }

  for (prop, expression) in guarded_props {
    let object = create_object_expression(
      b,
      vec![
        prop,
        create_key_value_prop(b, COMPILED_KEY, clone_keep(&css_tag_value, b.arena())),
      ],
    );
    let guard = stylex_ast::ast::factories::create_logical_expr(
      b,
      LogicalOperator::And,
      create_bin_expr(
        b,
        BinaryOperator::StrictInequality,
        clone_keep(expression, b.arena()),
        stylex_ast::ast::convertors::create_ident_expr(b, "undefined"),
      ),
      object,
    );
    array_elements.push(ArrayExpressionElement::from(guard));
  }

  if !conditional_props.is_empty() {
    conditional_props.push(create_key_value_prop(b, COMPILED_KEY, css_tag_value));

    array_elements.push(ArrayExpressionElement::from(create_object_expression(
      b,
      conditional_props,
    )));
  }

  if !array_elements.is_empty() {
    array_elements.push(ArrayExpressionElement::from(fn_value));

    fn_value = create_array_expression(b, array_elements);
  }

  // The authored return type typed the style object, not the compiled value: it goes, as in
  // Babel's new arrow. The type parameters stay so the parameters' types stay bound (Babel
  // drops them too, leaving those names unbound).
  let mut function = clone_keep(original, b.arena());
  function.return_type = None;
  function.body = stylex_oxc_ast::ast::ArrowFunctionBody::from(fn_value);
  Expr::ArrowFunctionExpression(b.alloc(function))
}

/// The compiled style object, with each dynamic namespace rewritten as its function.
pub(super) fn apply_dynamic_style_functions<'a>(
  state: &mut StateManager<'a>,
  namespaces: CompiledNamespaces<'_, 'a>,
  fns: Option<DynamicFns<'a>>,
  class_paths_per_namespace: &ClassPathsMap,
  injected_styles: &InjectableStylesMap,
) -> Expr<'a> {
  let b = &AstBuilder::new(state.allocator());
  let Some(fns) = fns else {
    return namespaces_to_object(b, namespaces);
  };

  let props: Vec<PropOrSpread<'a>> = namespaces
    .into_iter()
    .map(|NamedProp { key, value }| {
      let Some(function) = fns.get(key) else {
        return create_key_value_prop(b, key, named_props_to_object(b, value));
      };

      let orig_class_paths = joined_class_paths(class_paths_per_namespace.get(key));

      let function = dynamic_namespace_fn(
        state,
        function.original,
        &function.inline_styles,
        value,
        &orig_class_paths,
        injected_styles,
      );

      create_key_value_prop(b, key, function)
    })
    .collect();

  create_object_expression(b, props)
}
