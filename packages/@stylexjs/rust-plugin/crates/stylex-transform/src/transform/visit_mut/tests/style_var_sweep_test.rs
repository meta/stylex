//! The finalize sweep, over a style variable's namespace map and each namespace's declarations.
//! Objects are built, not compiled: `convert_namespaces_to_ast` writes only named key-value props
//! (`writes_every_prop_as_a_key_value_under_a_name`), so no module reaches the other shapes.

use rustc_hash::FxHashSet;

use stylex_ast::ast::convertors::create_null_expr;
use stylex_ast::ast::factories::{
  create_ident, create_key_value_prop, create_object_expression, create_spread_prop,
  create_string_key_value_prop,
};
use stylex_ast::ast::views::as_key_value;
use stylex_enums::style_vars_to_keep::{NonNullProp, NonNullProps};
use stylex_oxc_ast::{
  AstBuilder, Atom, IdentLike,
  ast::{Expression as Expr, ObjectExpression, ObjectPropertyKind, PropertyKey},
  clone_keep,
  span::ContentEq,
  testing::parse_expr,
};
use stylex_state::state_manager::DeclId;
use stylex_structures::style_vars_to_keep::StyleVarsToKeep;

use super::retain_style_props;
use crate::tests::support::{allocator, builder};

#[test]
fn null_reset_pruning_reads_debug_string_and_numeric_property_keys() {
  let mut object = source_object(
    "{ 'paddingTop-kLKAdn': null, 'paddingBottom-kGO01o': null, color: null, 7: null }",
  );
  retain_style_props(
    &mut object,
    &[Atom::from("paddingTop-kLKAdn"), Atom::from("7")],
  );
  assert_eq!(
    object.properties.len(),
    2,
    "debug and numeric reset keys must be pruned by their string value"
  );
  assert!(matches!(
    as_key_value(&object.properties[0]).map(|kv| &kv.key),
    Some(PropertyKey::StringLiteral(key)) if key.value.as_str() == Some("paddingTop-kLKAdn")
  ));
}
use crate::transform::tests::prelude::test_transform;

/// The object literal `code` spells, owned so a sweep can rewrite it.
fn source_object(code: &str) -> ObjectExpression<'static> {
  match parse_expr(code) {
    Expr::ObjectExpression(object) => object.unbox(),
    other => panic!("the fixture is not an object: {other:?}"),
  }
}

fn object_of(
  b: &AstBuilder<'static>,
  props: Vec<ObjectPropertyKind<'static>>,
) -> ObjectExpression<'static> {
  match create_object_expression(b, props) {
    Expr::ObjectExpression(object) => object.unbox(),
    other => panic!("the factory answered something other than an object: {other:?}"),
  }
}

fn namespace_of(
  b: &AstBuilder<'static>,
  name: &str,
  null_declarations: &[&str],
) -> ObjectPropertyKind<'static> {
  let declarations = null_declarations
    .iter()
    .map(|declared| create_key_value_prop(b, declared, create_null_expr(b)))
    .collect();

  create_key_value_prop(b, name, create_object_expression(b, declarations))
}

fn transform() -> crate::StyleXTransform<'static> {
  test_transform(|builder| builder)
}

fn namespaces_to_keep(names: &[&str]) -> FxHashSet<Atom> {
  names.iter().map(|name| Atom::from(*name)).collect()
}

fn declaration_id() -> DeclId<'static> {
  create_ident(&builder(), "styles").to_id()
}

fn namespace_declarations(props: &[ObjectPropertyKind<'_>], index: usize) -> Vec<String> {
  match as_key_value(&props[index]).map(|key_value| &key_value.value) {
    Some(Expr::ObjectExpression(object)) => prop_names(&object.properties),
    _ => panic!("a namespace is a key-value prop holding an object"),
  }
}

/// A prop written as a bare name, which carries that name as its value.
fn shorthand_of(name: &str) -> ObjectPropertyKind<'static> {
  clone_keep(
    &source_object(&format!("{{ {name} }}")).properties[0],
    allocator(),
  )
}

fn identifier(b: &AstBuilder<'static>, name: &str) -> Expr<'static> {
  Expr::Identifier(stylex_ast::ast::factories::arena_box(
    b,
    create_ident(b, name),
  ))
}

fn prop_names(props: &[ObjectPropertyKind<'_>]) -> Vec<String> {
  props
    .iter()
    .filter_map(|prop| match &as_key_value(prop)?.key {
      PropertyKey::StaticIdentifier(key) => Some(key.name.to_string()),
      _ => None,
    })
    .collect()
}

/// Recorded nulls survive in a read namespace, a whole-kept one keeps all, an unread one goes.
#[test]
fn the_sweep_keeps_the_namespaces_and_nulls_still_read() {
  let b = builder();
  let mut transform = transform();
  let var_id = declaration_id();

  transform.state.style_vars_to_keep.insert(StyleVarsToKeep(
    var_id.clone(),
    NonNullProp::Atom(Atom::from("read")),
    NonNullProps::Vec(vec![Atom::from("color")]),
  ));
  transform.state.style_vars_to_keep.insert(StyleVarsToKeep(
    var_id.clone(),
    NonNullProp::Atom(Atom::from("whole")),
    NonNullProps::True,
  ));

  let mut object = object_of(
    &b,
    vec![
      namespace_of(&b, "read", &["color", "margin"]),
      namespace_of(&b, "whole", &["color", "margin"]),
      namespace_of(&b, "unread", &["color"]),
    ],
  );

  transform.retain_object_props(
    &mut object,
    &namespaces_to_keep(&["read", "whole"]),
    &var_id,
  );
  let swept = &object.properties;

  assert_eq!(
    prop_names(swept),
    vec!["read".to_string(), "whole".to_string()],
    "the namespace nothing reads is gone"
  );

  assert_eq!(
    namespace_declarations(swept, 0),
    vec!["color".to_string()],
    "the namespace read by name keeps the declaration named with it"
  );
  assert_eq!(
    namespace_declarations(swept, 1),
    vec!["color".to_string(), "margin".to_string()],
    "the namespace kept whole keeps every declaration"
  );
}

/// The names are gathered in one pass, so the result is the union, not the last list.
#[test]
fn two_entries_against_one_namespace_keep_both_names() {
  let b = builder();
  let mut transform = transform();
  let var_id = declaration_id();

  for name in ["color", "margin"] {
    transform.state.style_vars_to_keep.insert(StyleVarsToKeep(
      var_id.clone(),
      NonNullProp::Atom(Atom::from("base")),
      NonNullProps::Vec(vec![Atom::from(name)]),
    ));
  }

  let mut object = object_of(
    &b,
    vec![namespace_of(&b, "base", &["color", "margin", "padding"])],
  );

  transform.retain_object_props(&mut object, &namespaces_to_keep(&["base"]), &var_id);
  let swept = &object.properties;

  assert_eq!(
    namespace_declarations(swept, 0),
    vec!["color".to_string(), "margin".to_string()],
    "both readers' names are kept, and the name neither asked for goes"
  );
}

/// Readers are recorded independently; the whole-namespace answer must not be narrowed.
#[test]
fn a_namespace_recorded_whole_stays_whole_in_either_order() {
  for names_first in [true, false] {
    let b = builder();
    let mut transform = transform();
    let var_id = declaration_id();

    let named = StyleVarsToKeep(
      var_id.clone(),
      NonNullProp::Atom(Atom::from("base")),
      NonNullProps::Vec(vec![Atom::from("color")]),
    );
    let whole = StyleVarsToKeep(
      var_id.clone(),
      NonNullProp::Atom(Atom::from("base")),
      NonNullProps::True,
    );

    let recorded = if names_first {
      [named, whole]
    } else {
      [whole, named]
    };

    for entry in recorded {
      transform.state.style_vars_to_keep.insert(entry);
    }

    let mut object = object_of(&b, vec![namespace_of(&b, "base", &["color", "margin"])]);

    transform.retain_object_props(&mut object, &namespaces_to_keep(&["base"]), &var_id);
    let swept = &object.properties;

    assert_eq!(
      namespace_declarations(swept, 0),
      vec!["color".to_string(), "margin".to_string()],
      "the namespace is kept whole whether the names were recorded first or second"
    );
  }
}

/// The index's answer for a namespace with no entry; unlike a whole-kept namespace.
#[test]
fn a_kept_namespace_with_nothing_recorded_loses_every_null() {
  let b = builder();
  let transform = transform();
  let mut object = object_of(&b, vec![namespace_of(&b, "base", &["color", "margin"])]);

  transform.retain_object_props(
    &mut object,
    &namespaces_to_keep(&["base"]),
    &declaration_id(),
  );
  let swept = &object.properties;

  assert_eq!(
    prop_names(swept),
    vec!["base".to_string()],
    "the namespace the module reads is kept"
  );

  assert!(
    namespace_declarations(swept, 0).is_empty(),
    "nothing is recorded against the namespace, so every null goes"
  );
}

/// The sweep reads one declaration at a time from the module-wide list.
#[test]
fn an_entry_for_another_declaration_or_the_whole_variable_is_passed_over() {
  let b = builder();
  let mut transform = transform();
  let var_id = declaration_id();

  // The whole variable is read, which says nothing per namespace.
  transform.state.style_vars_to_keep.insert(StyleVarsToKeep(
    var_id.clone(),
    NonNullProp::True,
    NonNullProps::Vec(vec![Atom::from("color")]),
  ));

  transform.state.style_vars_to_keep.insert(StyleVarsToKeep(
    create_ident(&b, "other").to_id(),
    NonNullProp::Atom(Atom::from("base")),
    NonNullProps::Vec(vec![Atom::from("color")]),
  ));

  let mut object = object_of(&b, vec![namespace_of(&b, "base", &["color", "margin"])]);

  transform.retain_object_props(&mut object, &namespaces_to_keep(&["base"]), &var_id);
  let swept = &object.properties;

  assert!(
    namespace_declarations(swept, 0).is_empty(),
    "neither entry records a name against this namespace, so every null goes"
  );
}

/// Rather than dropping the nameable namespaces beside it.
#[test]
fn a_spread_leaves_the_namespace_map_alone() {
  let b = builder();
  let mut object = object_of(
    &b,
    vec![
      namespace_of(&b, "base", &["color"]),
      create_spread_prop(&b, identifier(&b, "other")),
    ],
  );
  let written = clone_keep(&object, allocator());

  transform().retain_object_props(
    &mut object,
    &namespaces_to_keep(&["base"]),
    &declaration_id(),
  );
  assert!(
    object.content_eq(&written),
    "the object the sweep cannot read is answered as it was written"
  );
}

/// Only an object of declarations has nulls to sweep.
#[test]
fn a_namespace_that_holds_no_object_is_kept_as_it_is() {
  let b = builder();
  let mut object = object_of(
    &b,
    vec![
      create_string_key_value_prop(&b, "base", "already a class name"),
      namespace_of(&b, "unread", &["color"]),
    ],
  );

  transform().retain_object_props(
    &mut object,
    &namespaces_to_keep(&["base"]),
    &declaration_id(),
  );
  let swept = &object.properties;

  assert_eq!(swept.len(), 1, "the namespace asked for is the one kept");
}

/// Everything that is not a `null` declaration under a read name stays: class names, `$$css`,
/// string keys, bare names, spreads.
#[test]
fn the_null_sweep_drops_only_the_nulls_nothing_reads() {
  let b = builder();
  let mut style_object = object_of(
    &b,
    vec![
      create_key_value_prop(&b, "color", create_null_expr(&b)),
      create_key_value_prop(&b, "margin", create_null_expr(&b)),
      create_key_value_prop(&b, "padding", identifier(&b, "className")),
      create_string_key_value_prop(&b, "$$css", "true"),
      // Debug keys are quoted but use the same recorded null-reset policy.
      create_key_value_prop(&b, "color-kMwMTN", create_null_expr(&b)),
      // A bare name carries that name as its value, so it is no `null` declaration.
      shorthand_of("inherited"),
      create_spread_prop(&b, identifier(&b, "other")),
    ],
  );

  retain_style_props(&mut style_object, &[Atom::from("color")]);

  assert_eq!(
    prop_names(&style_object.properties),
    vec![
      "color".to_string(),
      "padding".to_string(),
      "$$css".to_string(),
    ],
    "the null nothing reads went; the null still read and the values stayed"
  );
  assert_eq!(
    style_object.properties.len(),
    5,
    "the unread string-keyed null also goes; the bare name and spread stay"
  );
}
