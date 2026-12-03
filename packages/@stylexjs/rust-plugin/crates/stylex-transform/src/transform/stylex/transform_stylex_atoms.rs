use std::rc::Rc;

use rustc_hash::FxHashMap;
use stylex_oxc_ast::{
  AstBuilder, Id,
  allocator::Box as ArenaBox,
  ast::{Expression as Expr, Program},
  span::GetSpan,
  visit::VisitMut,
};
use stylex_utils::collections::FxIndexMap as IndexMap;

use crate::{
  StyleXTransform,
  shared::{
    transformers::stylex_create::stylex_create_set,
    utils::core::{
      dev_class_name::inject_dev_class_names,
      evaluate_stylex_create_arg::{PlainNamespaces, evaluate_stylex_create_arg},
      js_to_ast::convert_values_to_ast,
    },
  },
  transform::value_host::{AstHost, create_namespaces},
};
use stylex_ast::ast::factories::{
  create_key_value_prop, create_object_expression, create_string_key_value_prop,
};
use stylex_atoms::transform::{
  AtomCompileResult, AtomFlatValue, Compile, InjectedAtomStyle, create_utility_styles_visitor,
};
use stylex_macros::stylex_panic;
use stylex_state::{
  flat_compiled_styles_value::FlatCompiledStylesValue,
  types::{FlatCompiledStyles, InjectableStylesMap},
};
use stylex_types::structures::{injectable_style::InjectableStyle, style_key::RuleKey};

use super::transform_stylex_create_call::{build_runtime_function_map, hoist_expression};

/// Namespace an atom is compiled under; the write and the read back must agree.
pub(crate) const INLINE_NAMESPACE: &str = "__inline__";

/// The compiled namespace an atom was written into.
/// Excluded from coverage: only picks between precomputed answers (`guidelines/stack/RUST.md`).
#[cfg_attr(coverage_nightly, coverage(off))]
fn or_refuse_missing_atom_namespace(
  namespace: Option<&Rc<FlatCompiledStyles>>,
) -> &FlatCompiledStyles {
  match namespace {
    Some(namespace) => namespace,
    None => stylex_panic!("An inline style compiled to no namespace."),
  }
}

impl<'a> StyleXTransform<'a> {
  /// Rewrites inline atoms (`css.display.flex`, `css.color(value)`) into compiled styles.
  /// Runs between the `stylex.create` and `stylex.props` passes.
  pub(crate) fn transform_atoms(&mut self, module: &mut Program<'a>) {
    if self.state.atom_imports.is_empty() {
      return;
    }

    for item in module.body.iter_mut() {
      let span = item.span();
      let anchor = self.state.replace_statement_anchor(Some(span));
      let mut visitor = create_utility_styles_visitor(self);
      visitor.visit_statement(item);
      self.state.replace_statement_anchor(anchor);
    }
  }
}

impl<'a> Compile<'a> for StyleXTransform<'a> {
  fn builder(&self) -> &AstBuilder<'a> {
    self.state.builder()
  }

  fn atom_imports(&self) -> &FxHashMap<Id<'a>, String> {
    &self.state.atom_imports
  }

  fn style_x_create_set(&mut self, property: &str, value: &str) -> Option<AtomCompileResult<'a>> {
    let b = &self.ast();
    // Compile `{ __inline__: { [property]: value } }` exactly as `stylex.create`
    // would, reusing the full create pipeline.
    let inner = create_object_expression(b, vec![create_string_key_value_prop(b, property, value)]);
    let first_arg =
      create_object_expression(b, vec![create_key_value_prop(b, INLINE_NAMESPACE, inner)]);

    let function_map = build_runtime_function_map(self);

    // Save/restore rather than force `false`, in case a caller is already mid-create.
    let prev_in_stylex_create = self.state.in_stylex_create;
    self.state.in_stylex_create = true;
    let mut plain_namespaces = PlainNamespaces::default();
    let evaluated = evaluate_stylex_create_arg(
      &first_arg,
      &mut self.state,
      &function_map,
      &mut plain_namespaces,
    );

    // Leave the atom for the runtime when the fold fails (e.g. `maxEvaluationDepth` of one).
    let Some(value_result) = evaluated.value else {
      self.state.in_stylex_create = prev_in_stylex_create;
      return None;
    };

    let (mut compiled, injected, _class_paths) = {
      let mut host = AstHost::new(&mut self.state, &function_map);
      let namespaces = create_namespaces(&value_result, &plain_namespaces, &mut host);
      stylex_create_set(namespaces, &mut host)
    };

    if self.state.is_dev() && self.state.options.enable_dev_class_names {
      compiled = inject_dev_class_names(compiled, &None, &self.state);
    }
    self.state.in_stylex_create = prev_in_stylex_create;

    let namespace = or_refuse_missing_atom_namespace(compiled.get(INLINE_NAMESPACE));

    let compiled_ast = convert_values_to_ast(b, namespace);

    let compiled_flat = namespace
      .iter()
      .map(|(key, value)| {
        let flat_value = match value.as_ref() {
          FlatCompiledStylesValue::String(string) => AtomFlatValue::String(string.clone()),
          FlatCompiledStylesValue::Bool(bool_value) => AtomFlatValue::Bool(*bool_value),
          _ => AtomFlatValue::Null,
        };
        (key.clone(), flat_value)
      })
      .collect();

    let injected = injected
      .iter()
      .map(|(rule_key, kind)| {
        let (ltr, rtl) = kind.directional_rules();

        InjectedAtomStyle {
          class_name: rule_key.as_str().to_string(),
          priority: kind.priority(),
          ltr: ltr.to_string(),
          rtl: rtl.map(str::to_string),
        }
      })
      .collect();

    Some(AtomCompileResult {
      compiled_ast,
      compiled_flat,
      injected,
    })
  }

  fn register_styles(&mut self, injected: &[InjectedAtomStyle]) {
    if injected.is_empty() {
      return;
    }

    let mut style_map: InjectableStylesMap = IndexMap::default();

    for style in injected {
      let kind = match &style.rtl {
        Some(rtl) => {
          InjectableStyle::with_rtl(style.ltr.clone(), rtl.clone(), Some(style.priority))
        },
        None => InjectableStyle::regular(style.ltr.clone(), Some(style.priority)),
      };

      style_map.insert(RuleKey::from(style.class_name.clone()), kind);
    }

    self.state.register_atom_styles(&style_map);
  }

  fn replaced(&mut self, span: stylex_oxc_ast::span::Span, _new: &Expr<'a>) {
    self.emit_log.unlogged(span);
  }

  fn hoist_expression(&mut self, expr: Expr<'a>) -> Expr<'a> {
    let ident = hoist_expression(expr, &mut self.state);
    Expr::Identifier(ArenaBox::new_in(ident, &self.state.allocator()))
  }
}
