//! The oxc front end's answer to the style transformers: it converts the
//! evaluator's values into [`stylex_values`] nodes and answers for those
//! nodes (error frames, bindings, templates, binary expressions) through
//! [`ValueHost`].

use std::{
  num::NonZeroU64,
  sync::atomic::{AtomicU64, Ordering::Relaxed},
};

use stylex_ast::ast::{
  convertors::get_expr_from_var_decl,
  values::{Finder, Numbering, node_to_expr},
};
use stylex_diagnostics::code_frame::build_code_frame_error_and_panic_at;
use stylex_evaluator::{
  convertors::{expr_tpl_to_string, transform_bin_expr_to_number},
  state::EvaluationState,
};
use stylex_macros::{stylex_panic, stylex_unreachable};
use stylex_oxc_ast::{
  AstBuilder,
  ast::{Expression as Expr, ObjectProperty as KeyValueProp, TemplateLiteral as Tpl},
};
use stylex_state::{
  functions::FunctionMap,
  resolution::{convertors::handle_tpl_to_expression, lookup::get_var_decl_by_ident},
  state_manager::StateManager,
};
use stylex_values::{KeyValue, Node, Origin, ValueHost};

use std::cell::OnceCell;
use stylex_ast::ast::{plain::PlainObject, views::as_key_value};

use crate::shared::{
  style_host::{StyleHost, StyleState},
  transformers::stylex_create::CreateNamespace,
  utils::core::evaluate_stylex_create_arg::{PlainNamespaces, plain_namespace_id},
  utils::style_validators::ThemeVarsInput,
};
use stylex_constants::constants::messages::VALUES_MUST_BE_OBJECT;
use stylex_evaluator::evaluate::materialize_result;
use stylex_state::evaluate_result_value::EvaluateResultValue;

/// An expression a conversion read, kept so its nodes can be found again. Every
/// evaluated value is an arena node owned by no tree, so roots are arena references.
enum Root<'h, 'a> {
  Expr(&'a Expr<'a>),
  KeyValues(Vec<&'a KeyValueProp<'a>>),
  /// Plain data read without folding: the properties of the object the evaluator would
  /// have folded it to are built when a node must be found.
  Plain(&'h PlainObject<'h, 'a>, OnceCell<Vec<&'a KeyValueProp<'a>>>),
}

/// The function map the host resolves identifiers against.
enum Functions<'h, 'a> {
  Borrowed(&'h FunctionMap<'a>),
  Default(FunctionMap<'a>),
}

impl<'a> Functions<'_, 'a> {
  fn get(&self) -> &FunctionMap<'a> {
    match self {
      Functions::Borrowed(functions) => functions,
      Functions::Default(functions) => functions,
    }
  }
}

/// Converts the values of one transformer call and answers for them.
///
/// A host answers only for the nodes it converted. Each host numbers its nodes
/// under a source no other host in the process has, and refuses a node from
/// any other source rather than answer from an unrelated expression.
pub(crate) struct AstHost<'h, 'a> {
  state: &'h mut StateManager<'a>,
  functions: Functions<'h, 'a>,
  evaluation: EvaluationState<'a>,
  numbering: Numbering,
  /// Each conversion's first index, ascending, and what it read.
  roots: Vec<(u32, Root<'h, 'a>)>,
}

/// The next host source. Source 1 is left to numberings no host answers for.
static NEXT_SOURCE: AtomicU64 = AtomicU64::new(2);

/// A source no other host in this process has had or will have.
fn next_source() -> NonZeroU64 {
  let mut current = NEXT_SOURCE.load(Relaxed);
  loop {
    let (Some(source), Some(next)) = (NonZeroU64::new(current), current.checked_add(1)) else {
      stylex_panic!("The compiler has numbered more values than it can tell apart.");
    };
    match NEXT_SOURCE.compare_exchange_weak(current, next, Relaxed, Relaxed) {
      Ok(_) => return source,
      Err(actual) => current = actual,
    }
  }
}

impl<'h, 'a> AstHost<'h, 'a> {
  /// A host that resolves identifiers against `functions`.
  pub(crate) fn new(state: &'h mut StateManager<'a>, functions: &'h FunctionMap<'a>) -> Self {
    Self::with_functions(state, Functions::Borrowed(functions))
  }

  /// A host that resolves identifiers against an empty function map.
  pub(crate) fn without_functions(state: &'h mut StateManager<'a>) -> Self {
    Self::with_functions(state, Functions::Default(FunctionMap::default()))
  }

  fn with_functions(state: &'h mut StateManager<'a>, functions: Functions<'h, 'a>) -> Self {
    let evaluation = EvaluationState::new(state.allocator());
    Self {
      state,
      functions,
      evaluation,
      numbering: Numbering::new(next_source()),
      roots: Vec::new(),
    }
  }

  /// The compiler state the host answers from.
  pub(crate) fn state(&mut self) -> &mut StateManager<'a> {
    self.state
  }

  /// The node an evaluated expression stands for.
  pub(crate) fn node(&mut self, expr: &'a Expr<'a>) -> Node {
    self
      .roots
      .push((self.numbering.next_index(), Root::Expr(expr)));
    self.numbering.node(expr)
  }

  /// The properties a list of evaluated properties stands for.
  pub(crate) fn key_values(&mut self, key_values: &[&'a KeyValueProp<'a>]) -> Vec<KeyValue> {
    self.roots.push((
      self.numbering.next_index(),
      Root::KeyValues(key_values.to_vec()),
    ));
    key_values
      .iter()
      .map(|key_value| self.numbering.key_value(key_value))
      .collect()
  }

  /// The properties plain data stands for, numbered as the properties of the object it
  /// folds to would be.
  pub(crate) fn plain_key_values(&mut self, object: &'h PlainObject<'h, 'a>) -> Vec<KeyValue> {
    self.roots.push((
      self.numbering.next_index(),
      Root::Plain(object, OnceCell::new()),
    ));
    self.numbering.plain_key_values(object)
  }

  /// The node an expression the host was handed stands for (SWC's owned expressions; here an
  /// arena node).
  pub(crate) fn owned_node(&mut self, expr: &'a Expr<'a>) -> Node {
    self.node(expr)
  }

  /// Whether this host converted the node `origin` names.
  fn issued(&self, origin: Origin) -> bool {
    origin.source() == Some(self.numbering.source())
      && origin
        .index()
        .is_some_and(|index| index < self.numbering.next_index())
  }

  /// The expression `node` was made from; a node the compiler made is rebuilt.
  fn expr_of(&self, node: &Node) -> &'a Expr<'a> {
    let Some(index) = node.origin.index() else {
      let allocator = self.state.allocator();
      return allocator.alloc(node_to_expr(&AstBuilder::new(allocator), node));
    };

    if !self.issued(node.origin) {
      stylex_unreachable!("A value's origin names no expression this host converted.");
    }

    let roots = &self.roots;
    let at = roots.partition_point(|(start, _)| *start <= index);
    let found = at.checked_sub(1).and_then(|at| {
      let (start, root) = &roots[at];
      let mut finder = Finder::new(*start, index);
      match root {
        Root::Expr(expr) => finder.expr(expr),
        Root::KeyValues(key_values) => finder.key_values(key_values),
        Root::Plain(object, built) => finder.key_values(built.get_or_init(|| {
          let allocator = self.state.allocator();
          let folded: &'a Expr<'a> = allocator.alloc(object.rebuild(&AstBuilder::new(allocator)));
          match folded {
            Expr::ObjectExpression(folded) => {
              folded.properties.iter().filter_map(as_key_value).collect()
            },
            _ => Vec::new(),
          }
        })),
      }
    });

    match found {
      Some(expr) => expr,
      None => stylex_unreachable!("A value's origin names no expression this host converted."),
    }
  }
}

impl ValueHost for AstHost<'_, '_> {
  fn fail_at(&mut self, node: &Node, message: &str) -> ! {
    let expr = self.expr_of(node);
    build_code_frame_error_and_panic_at(expr, message, self.state)
  }

  fn resolve_ident(&mut self, node: &Node) -> Option<Node> {
    let ident = match self.expr_of(node) {
      Expr::Identifier(ident) => &**ident,
      _ => stylex_unreachable!("Only an identifier has a binding to resolve."),
    };

    let var_decl = get_var_decl_by_ident(ident, self.state, self.functions.get())?;
    let init = get_expr_from_var_decl(var_decl);

    Some(self.owned_node(init))
  }

  fn template_text(&mut self, node: &Node) -> String {
    let tpl = match self.expr_of(node) {
      Expr::TemplateLiteral(tpl) => &**tpl,
      _ => stylex_unreachable!("Only a template literal folds to its text."),
    };

    let functions = self.functions.get();
    let handled = handle_tpl_to_expression(tpl, self.state, functions);
    let handled = match &handled {
      Expr::TemplateLiteral(tpl) => Some(&**tpl),
      _ => None,
    };

    expr_tpl_to_string(
      or_refuse_handled_template(handled),
      &mut self.evaluation,
      self.state,
      functions,
    )
  }

  fn binary_number(&mut self, node: &Node) -> f64 {
    let bin = match self.expr_of(node) {
      Expr::BinaryExpression(bin) => &**bin,
      _ => stylex_unreachable!("Only a binary expression folds to a number."),
    };

    transform_bin_expr_to_number(bin, &mut self.evaluation, self.state, self.functions.get())
  }
}

impl StyleHost for AstHost<'_, '_> {
  fn state(&mut self) -> &mut dyn StyleState {
    AstHost::state(self)
  }
}

/// The namespaces of an evaluated `stylex.create` argument; anything but the
/// namespace map `evaluate_stylex_create_arg` folds to is refused.
pub(crate) fn create_namespaces<'h, 'a>(
  value: &EvaluateResultValue<'a>,
  plain: &'h PlainNamespaces<'h, 'a>,
  host: &mut AstHost<'h, 'a>,
) -> Vec<CreateNamespace> {
  let Some(namespaces) = value.as_map() else {
    stylex_panic!("{}", VALUES_MUST_BE_OBJECT)
  };

  namespaces
    .iter()
    .map(|(name, style)| {
      let name_node = host.node(name.expr);
      let properties = match plain.get(&plain_namespace_id(name)) {
        Some(object) => host.plain_key_values(object),
        None => host.key_values(style),
      };
      (name_node, properties)
    })
    .collect()
}

/// The folded object a producer's argument evaluated to, as
/// `folded_style_object` leaves it; any other value is refused as the
/// transformers refuse a non-object.
pub(crate) fn folded_object<'a>(
  value: &EvaluateResultValue<'a>,
  host: &mut AstHost<'_, 'a>,
) -> Node {
  match value.as_expr() {
    Some(expr) => host.node(expr),
    None => stylex_panic!("{}", VALUES_MUST_BE_OBJECT),
  }
}

/// The first argument of `createTheme`, read as its validator reads it: a
/// variable group, or the data the value materializes to.
pub(crate) fn theme_vars_input<'a>(
  variables: &EvaluateResultValue<'a>,
  host: &mut AstHost<'_, 'a>,
) -> ThemeVarsInput {
  if let Some(theme_ref) = variables.as_theme_ref() {
    return ThemeVarsInput::Group(theme_ref.clone());
  }

  ThemeVarsInput::Value(materialized_node(variables, host))
}

/// The data an evaluated value materializes to, or `None` for a value with no
/// data form; a host failure is terminal.
pub(crate) fn materialized_node<'a>(
  value: &EvaluateResultValue<'a>,
  host: &mut AstHost<'_, 'a>,
) -> Option<Node> {
  let expr = match materialize_result(value, host.state) {
    Ok(expr) => expr,
    Err(error) => stylex_panic!("{}", error),
  };

  let allocator = host.state.allocator();
  expr.map(|expr| host.owned_node(allocator.alloc(expr)))
}

/// The first argument of `createThemeNested`, already a variable group or the
/// data it materialized to.
pub(crate) fn nested_theme_vars_input<'a>(
  variables: &EvaluateResultValue<'a>,
  host: &mut AstHost<'_, 'a>,
) -> ThemeVarsInput {
  match variables {
    EvaluateResultValue::ThemeRef(theme_ref) => ThemeVarsInput::Group(theme_ref.clone()),
    variables => ThemeVarsInput::Value(variables.as_expr().map(|expr| host.node(expr))),
  }
}

/// `tpl`, or the refusal for a handled non-template (unreachable; excluded from coverage).
#[cfg_attr(coverage_nightly, coverage(off))]
fn or_refuse_handled_template<'b, 'a>(tpl: Option<&'b Tpl<'a>>) -> &'b Tpl<'a> {
  match tpl {
    Some(tpl) => tpl,
    None => stylex_panic!("Expected a template literal expression."),
  }
}

/// Test entry points that run the plain transformers on AST-built values, the
/// way the transform calls them.
#[cfg(test)]
pub(crate) mod testing {
  use stylex_state::{
    evaluate_result_value::EvaluateResultValue,
    functions::FunctionMap,
    state_manager::StateManager,
    types::{ClassPathsMap, InjectableStylesMap, StylesObjectMap},
  };

  use stylex_oxc_ast::ast::ObjectProperty as KeyValueProp;
  use stylex_utils::collections::FxIndexMap as IndexMap;

  use super::{AstHost, create_namespaces};
  use crate::shared::{
    structures::pre_rule::PreRules, transformers::stylex_create::stylex_create_set,
    utils::core::flatten_raw_style_object::flatten_raw_style_object,
  };

  /// `flatten_raw_style_object` on evaluated properties.
  pub(crate) fn flatten<'a>(
    style: &[&'a KeyValueProp<'a>],
    state: &mut StateManager<'a>,
    functions: &FunctionMap<'a>,
  ) -> IndexMap<String, PreRules> {
    let mut host = AstHost::new(state, functions);
    let style = host.key_values(style);
    flatten_raw_style_object(style, &mut host)
  }

  /// `stylex_create_set` on an evaluated namespace map.
  pub(crate) fn create_set<'a>(
    value: &EvaluateResultValue<'a>,
    state: &mut StateManager<'a>,
    functions: &FunctionMap<'a>,
  ) -> (StylesObjectMap, InjectableStylesMap, ClassPathsMap) {
    let plain = Default::default();
    let mut host = AstHost::new(state, functions);
    let namespaces = create_namespaces(value, &plain, &mut host);
    stylex_create_set(namespaces, &mut host)
  }
}

#[cfg(test)]
#[path = "tests/value_host_tests.rs"]
mod tests;
