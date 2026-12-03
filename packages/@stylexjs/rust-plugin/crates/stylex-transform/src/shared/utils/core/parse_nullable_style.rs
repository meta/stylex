use std::borrow::Cow;
use std::rc::Rc;

use stylex_ast::ast::convertors::{convert_lit_to_string, is_js_undefined, normalize_expr};
use stylex_ast::ast::values::Numbering;
use stylex_ast::ast::views::{MemberProp, member_prop};
use stylex_macros::stylex_unimplemented;
use stylex_oxc_ast::ast::Expression as Expr;
use stylex_utils::collections::FxIndexMap as IndexMap;
use stylex_values::{Element, Node, Object, Value};

use stylex_evaluator::evaluate::evaluate_with_functions;

use stylex_state::folded_value::read_declarations;
use stylex_state::{
  evaluate_result_value::EvaluateResultValue,
  flat_compiled_styles_value::FlatCompiledStylesValue,
  functions::FunctionMap,
  state_manager::StateManager,
  types::{FlatCompiledStyles, StylesObjectMap},
};

/// What one `stylex.props`-family argument was read as: a compiled style, an authored null, or
/// something left to the runtime.
#[derive(Debug, PartialEq, Clone)]
pub(crate) enum StyleObject {
  /// A compiled style, shared with the state or owned by this merge.
  Style(Rc<FlatCompiledStyles>),
  Nullable,
  Other,
}

impl StyleObject {
  /// Wraps a state-held or freshly built style.
  #[inline]
  pub(crate) fn style(style: impl Into<Rc<FlatCompiledStyles>>) -> Self {
    StyleObject::Style(style.into())
  }
}

/// The test of a conditional style is an arena node owned by no tree; it compares as SWC's
/// derived `PartialEq` did (spans and contexts included).
#[derive(Debug, Clone)]
pub(crate) enum ResolvedArg<'a> {
  StyleObject(StyleObject),
  ConditionalStyle(&'a Expr<'a>, Option<StyleObject>, Option<StyleObject>),
}

impl PartialEq for ResolvedArg<'_> {
  fn eq(&self, other: &Self) -> bool {
    match (self, other) {
      (ResolvedArg::StyleObject(left), ResolvedArg::StyleObject(right)) => left == right,
      (
        ResolvedArg::ConditionalStyle(left, left_primary, left_fallback),
        ResolvedArg::ConditionalStyle(right, right_primary, right_fallback),
      ) => {
        stylex_utils::hash::expr_eq(left, right)
          && left_primary == right_primary
          && left_fallback == right_fallback
      },
      _ => false,
    }
  }
}

impl<'a> ResolvedArg<'a> {
  /// Creates a `ResolvedArg::StyleObject`.
  ///
  /// # Example
  /// ```ignore
  /// let arg = ResolvedArg::style_object(StyleObject::style(...));
  /// ```
  #[inline]
  pub(crate) fn style_object(style_obj: StyleObject) -> Self {
    ResolvedArg::StyleObject(style_obj)
  }

  /// Creates a `ResolvedArg::ConditionalStyle`.
  ///
  /// # Example
  /// ```ignore
  /// let arg = ResolvedArg::conditional(test, Some(primary), Some(fallback));
  /// ```
  #[inline]
  pub(crate) fn conditional(
    test: &'a Expr<'a>,
    primary: Option<StyleObject>,
    fallback: Option<StyleObject>,
  ) -> Self {
    ResolvedArg::ConditionalStyle(test, primary, fallback)
  }
}

pub(crate) fn parse_nullable_style<'a>(
  path: &Expr<'a>,
  state: &mut StateManager<'a>,
  evaluate_path_fn_config: &Rc<FunctionMap<'a>>,
) -> StyleObject {
  // Read through parentheses: `stylex.props((styles.root))`.
  let path = normalize_expr(path);

  // Calls (`_temp.color(c)`, `styles.opacity(1)`) always bail out to the runtime.
  if matches!(path, Expr::CallExpression(_)) {
    return StyleObject::Other;
  }

  let result = match path {
    Expr::NullLiteral(_) => StyleObject::Nullable,
    Expr::Identifier(ident) => {
      if is_js_undefined(ident) {
        StyleObject::Nullable
      } else {
        StyleObject::Other
      }
    },
    Expr::StaticMemberExpression(_)
    | Expr::ComputedMemberExpression(_)
    | Expr::PrivateFieldExpression(_)
      if !matches!(
        path.as_member_expression().map(|member| member.object()),
        Some(Expr::Super(_))
      ) =>
    {
      let member = path.as_member_expression().expect("a member expression");
      let mut namespaces: Option<&StylesObjectMap> = None;
      let mut obj_name: Option<&str> = None;
      let mut prop_name: Option<Cow<'_, str>> = None;

      if let Expr::Identifier(obj_ident) = normalize_expr(member.object())
        && let Some(style_var_namespaces) = state.style_var_namespaces(&**obj_ident)
      {
        match member_prop(member) {
          MemberProp::Ident(prop_ident) => {
            namespaces = Some(style_var_namespaces);
            obj_name = Some(obj_ident.name.as_str());
            prop_name = Some(Cow::Borrowed(prop_ident.name.as_str()));
          },
          MemberProp::Computed(computed) => {
            let lit = normalize_expr(computed);
            if is_lit(lit) {
              namespaces = Some(style_var_namespaces);
              obj_name = Some(obj_ident.name.as_str());
              prop_name = convert_lit_to_string(lit).map(Cow::Owned);
            }
          },
          MemberProp::PrivateName(_) => {},
        }
      }

      if let Some(namespaces) = namespaces
        && let Some(obj_name) = obj_name
        && let Some(prop_name) = prop_name
      {
        // Dynamic style functions bail out to the runtime.
        if state
          .dynamic_style_namespaces
          .get(obj_name)
          .is_some_and(|namespaces| namespaces.contains(prop_name.as_ref()))
        {
          return StyleObject::Other;
        }

        if let Some(style_value) = namespaces.get(prop_name.as_ref()) {
          return StyleObject::style(Rc::clone(style_value));
        }
        // A known generated style object with an unknown namespace stays a runtime call.
        return StyleObject::Other;
      }

      StyleObject::Other
    },
    _ => StyleObject::Other,
  };

  if result == StyleObject::Other {
    let parsed_obj = evaluate_with_functions(path, state, Rc::clone(evaluate_path_fn_config));

    if parsed_obj.confident
      && let Some(result) = parsed_obj.value.as_ref()
    {
      let mut compiled_styles: IndexMap<String, Rc<FlatCompiledStylesValue>> = IndexMap::default();

      if let Some(value) = parse_compiled_styles(&mut compiled_styles, result, state) {
        return value;
      }
    }
  }

  result
}

fn parse_compiled_styles<'a>(
  compiled_styles: &mut IndexMap<String, Rc<FlatCompiledStylesValue>>,
  result: &EvaluateResultValue<'a>,
  state: &StateManager<'a>,
) -> Option<StyleObject> {
  if matches!(result, EvaluateResultValue::ThemeRef(_)) {
    return Some(StyleObject::Other);
  }
  let value = match stylex_evaluator::evaluate::materialize_result(result, state) {
    Ok(Some(value)) => value,
    Ok(None)
      if matches!(
        result,
        EvaluateResultValue::Vec(_)
          | EvaluateResultValue::SharedArray(_)
          | EvaluateResultValue::NativeArray(_)
      ) =>
    {
      stylex_unimplemented!("Encountered an element of a style list the compiler cannot read.")
    },
    Ok(None) => stylex_unimplemented!("Encountered a style argument the compiler cannot read."),
    Err(error) => stylex_macros::stylex_panic!("{}", error.message),
  };
  // The data is read as plain values from here on.
  read_compiled_styles(compiled_styles, &Numbering::default().node(&value))
}

/// The compiled style one materialized style argument holds: an object of
/// declarations, or a list of them; `None` for anything else.
fn read_compiled_styles(
  compiled_styles: &mut IndexMap<String, Rc<FlatCompiledStylesValue>>,
  value: &Node,
) -> Option<StyleObject> {
  match &value.unparenthesized().value {
    Value::Object(_) => {
      parse_nullable_object(compiled_styles, value);
      Some(StyleObject::style(std::mem::take(compiled_styles)))
    },
    Value::Array(items) => {
      read_array(compiled_styles, items);
      if compiled_styles.is_empty() {
        Some(StyleObject::Other)
      } else {
        Some(StyleObject::style(std::mem::take(compiled_styles)))
      }
    },
    _ => None,
  }
}

/// Flattens materialized data once in authored order; null slots stay nullable.
fn read_array(
  compiled_styles: &mut IndexMap<String, Rc<FlatCompiledStylesValue>>,
  items: &[Option<Element>],
) {
  for element in items {
    let Some(element) = element else {
      continue;
    };
    match &element.node.unparenthesized().value {
      Value::Object(_) => parse_nullable_object(compiled_styles, &element.node),
      Value::Array(items) => read_array(compiled_styles, items),
      Value::Null | Value::Undefined => {},
      value if value.as_ident() == Some("undefined") => {},
      _ => {
        stylex_unimplemented!("Encountered an element of a style list the compiler cannot read.")
      },
    }
  }
}

fn parse_nullable_object(
  compiled_styles: &mut IndexMap<String, Rc<FlatCompiledStylesValue>>,
  value: &Node,
) {
  match &value.value {
    Value::Object(object) => {
      for (key, value) in declarations_of(object) {
        compiled_styles.insert(key, value);
      }
    },
    _ => {
      stylex_unimplemented!("Encountered a style argument that is not an object.");
    },
  }
}

/// Every declaration one style argument makes: own names (last write wins), then inherited
/// prototype names it doesn't shadow.
fn declarations_of(object: &Object) -> IndexMap<String, Rc<FlatCompiledStylesValue>> {
  let mut declarations: IndexMap<String, Rc<FlatCompiledStylesValue>> =
    IndexMap::with_capacity_and_hasher(object.props.len(), Default::default());
  let mut prototype = read_declarations(&mut declarations, object);

  while let Some(object) = prototype {
    let mut inherited: IndexMap<String, Rc<FlatCompiledStylesValue>> =
      IndexMap::with_capacity_and_hasher(object.props.len(), Default::default());

    prototype = read_declarations(&mut inherited, object);

    for (key, value) in inherited {
      declarations.entry(key).or_insert(value);
    }
  }

  declarations
}

/// SWC's `Expr::Lit`.
fn is_lit(expr: &Expr<'_>) -> bool {
  matches!(
    expr,
    Expr::StringLiteral(_)
      | Expr::NumericLiteral(_)
      | Expr::BigIntLiteral(_)
      | Expr::BooleanLiteral(_)
      | Expr::NullLiteral(_)
      | Expr::RegExpLiteral(_)
  )
}

#[cfg(test)]
#[path = "tests/parse_nullable_style_tests.rs"]
mod tests;
