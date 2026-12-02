use rustc_hash::FxHashMap;
use stylex_oxc_ast::{
  AstBuilder, Ctxt, Id,
  ast::{
    CallExpression as CallExpr, ClassElement, Expression as Expr, MemberExpression, Statement,
  },
  clone_keep,
  str::Ident,
  testing::{es_jsx, parse_expr, parse_program, test_allocator},
  visit::VisitMut,
};

use stylex_ast::ast::{
  convertors::create_ident_expr,
  factories::create_object_expression,
  views::{MemberProp, member_prop},
};

use crate::transform::{
  AtomCompileResult, AtomFlatValue, Compile, DynamicStyle, InjectedAtomStyle,
  compile_dynamic_style, create_utility_styles_visitor, get_dynamic_style_from_path,
  get_static_style_from_path,
};

fn builder() -> &'static AstBuilder<'static> {
  Box::leak(Box::new(AstBuilder::new(test_allocator())))
}

fn atom_id(name: &'static str) -> Id<'static> {
  (Ident::from(name), Ctxt::EMPTY)
}

/// The expression `source` spells, leaked. SWC's tests built these nodes by hand.
fn expr(source: &str) -> &'static Expr<'static> {
  Box::leak(Box::new(parse_expr(source)))
}

/// An owned copy of the expression `source` spells.
fn owned(source: &str) -> Expr<'static> {
  clone_keep(expr(source), test_allocator())
}

fn member(source: &str) -> &'static MemberExpression<'static> {
  expr(source).as_member_expression().unwrap()
}

fn call(source: &str) -> &'static CallExpr<'static> {
  match expr(source) {
    Expr::CallExpression(call) => call,
    other => panic!("`{source}` is not a call: {other:?}"),
  }
}

fn default_imports() -> FxHashMap<Id<'static>, String> {
  let mut map = FxHashMap::default();
  map.insert(atom_id("css"), "*".to_string());
  map
}

/// The flat namespace shape the mock returns, covering each branch of the prop-hash search.
#[derive(Clone, Copy)]
enum FlatShape {
  /// `[prop-hash, $$css]` — a normal compiled namespace.
  Normal,
  /// `[$$css, devClass(key == value), prop-hash]` — both must be skipped.
  DevClassLead,
  /// The style is not statically evaluable; `style_x_create_set` returns `None`.
  NonEvaluable,
}

struct MockCompiler {
  builder: &'static AstBuilder<'static>,
  imports: FxHashMap<Id<'static>, String>,
  registered: Vec<Vec<InjectedAtomStyle>>,
  hoist_count: usize,
  shape: FlatShape,
}

impl MockCompiler {
  fn new(imports: FxHashMap<Id<'static>, String>) -> Self {
    Self::with_shape(imports, FlatShape::Normal)
  }

  fn with_shape(imports: FxHashMap<Id<'static>, String>, shape: FlatShape) -> Self {
    Self {
      builder: builder(),
      imports,
      registered: vec![],
      hoist_count: 0,
      shape,
    }
  }
}

impl Compile<'static> for MockCompiler {
  fn builder(&self) -> &AstBuilder<'static> {
    self.builder
  }

  fn atom_imports(&self) -> &FxHashMap<Id<'static>, String> {
    &self.imports
  }

  fn style_x_create_set(
    &mut self,
    property: &str,
    _value: &str,
  ) -> Option<AtomCompileResult<'static>> {
    if matches!(self.shape, FlatShape::NonEvaluable) {
      return None;
    }

    let class_name = format!("x{}", property);
    let prop_hash = (
      format!("k{}", property),
      AtomFlatValue::String(class_name.clone()),
    );
    let marker = ("$$css".to_string(), AtomFlatValue::Bool(true));
    let dev_class = (
      "devClass".to_string(),
      AtomFlatValue::String("devClass".to_string()),
    );
    let compiled_flat = match self.shape {
      FlatShape::Normal => vec![prop_hash, marker],
      FlatShape::DevClassLead => vec![marker, dev_class, prop_hash],
      FlatShape::NonEvaluable => unreachable!("handled above"),
    };
    Some(AtomCompileResult {
      compiled_ast: create_object_expression(self.builder, vec![]),
      compiled_flat,
      injected: vec![InjectedAtomStyle {
        class_name,
        priority: 3000.0,
        ltr: format!(".x{}{{{}:value}}", property, property),
        rtl: None,
      }],
    })
  }

  fn register_styles(&mut self, injected: &[InjectedAtomStyle]) {
    self.registered.push(injected.to_vec());
  }

  fn hoist_expression(&mut self, _expr: Expr<'static>) -> Expr<'static> {
    self.hoist_count += 1;
    create_ident_expr(self.builder, "_temp")
  }
}

#[test]
fn get_static_style_ignores_non_atom_identifier() {
  let imports = default_imports();
  assert_eq!(
    get_static_style_from_path(member("styles.display.flex"), &imports),
    None
  );
}

#[test]
fn get_static_style_reads_atoms() {
  let imports = default_imports();
  let style = get_static_style_from_path(member("css.display.flex"), &imports).unwrap();
  assert_eq!(
    (style.property.as_str(), style.value.as_str()),
    ("display", "flex")
  );
  let style = get_static_style_from_path(member("css.zIndex._1"), &imports).unwrap();
  assert_eq!(style.value, "1");
}

#[test]
fn a_shadowing_binding_is_not_an_atom() {
  let imports = default_imports();
  let program = parse_program("function f(css) { css.display.flex; }", es_jsx());
  let program: &'static _ = Box::leak(Box::new(program));
  stylex_oxc_ast::testing::bind(program);
  let Statement::FunctionDeclaration(function) = &program.body[0] else {
    panic!("not a function")
  };
  let Statement::ExpressionStatement(statement) = &function.body.as_ref().unwrap().statements[0]
  else {
    panic!("not an expression")
  };
  let member = statement.expression.as_member_expression().unwrap();
  assert_eq!(get_static_style_from_path(member, &imports), None);
}

#[test]
fn get_static_style_non_member_non_ident_object_returns_none() {
  // `"literal".flex` — the object is neither a member nor an identifier.
  let imports = default_imports();
  assert_eq!(
    get_static_style_from_path(member("'literal'.flex"), &imports),
    None
  );
}

#[test]
fn get_dynamic_style_returns_none_for_spread_arg() {
  // `css.color(...value)` — a spread argument is not a single value.
  let imports = default_imports();
  assert!(
    get_dynamic_style_from_path(test_allocator(), call("css.color(...value)"), &imports).is_none()
  );
}

#[test]
fn get_dynamic_style_two_level_member() {
  // `css.padding.top(value)` — the property is the inner member key.
  let imports = default_imports();
  let dynamic =
    get_dynamic_style_from_path(test_allocator(), call("css.padding.top(value)"), &imports);
  assert!(matches!(dynamic, Some(DynamicStyle { ref property, .. }) if property == "padding"));
}

#[test]
fn get_dynamic_style_two_level_non_atom_returns_none() {
  let imports = default_imports();
  assert!(
    get_dynamic_style_from_path(
      test_allocator(),
      call("styles.padding.top(value)"),
      &imports
    )
    .is_none()
  );
}

#[test]
fn compile_dynamic_style_skips_marker_and_dev_class_keys() {
  // `$$css` and a dev class lead the namespace and must be skipped.
  let mut compiler = MockCompiler::with_shape(default_imports(), FlatShape::DevClassLead);
  let result = compile_dynamic_style(&mut compiler, call("css.color(value)"));
  assert!(matches!(result, Some(Expr::CallExpression(_))));
  assert_eq!(compiler.hoist_count, 1);
}

#[test]
fn visitor_leaves_non_expression_callee_untouched() {
  let mut compiler = MockCompiler::new(default_imports());
  // SWC's `Callee::Super`: a `super()` call, which only parses in a constructor.
  let program = parse_program("class A extends B { constructor() { super(); } }", es_jsx());
  let program: &'static mut _ = Box::leak(Box::new(program));
  let Statement::ClassDeclaration(class) = &mut program.body[0] else {
    panic!("not a class")
  };
  let ClassElement::MethodDefinition(constructor) = &mut class.body.body[0] else {
    panic!("not a constructor")
  };
  let Statement::ExpressionStatement(statement) =
    &mut constructor.value.body.as_mut().unwrap().statements[0]
  else {
    panic!("not an expression")
  };

  let mut visitor = create_utility_styles_visitor(&mut compiler);
  visitor.visit_expression(&mut statement.expression);

  let call = match &statement.expression {
    Expr::CallExpression(call) => call,
    other => panic!("expected call expression, got {:?}", other),
  };
  assert!(matches!(&call.callee, Expr::Super(_)));
  assert_eq!(compiler.registered.len(), 0);
  assert_eq!(compiler.hoist_count, 0);
}

#[test]
fn visitor_leaves_bad_arity_two_level_atom_callee_untouched() {
  let mut compiler = MockCompiler::new(default_imports());
  let mut expr = owned("css.display.flex(first, second)");

  let mut visitor = create_utility_styles_visitor(&mut compiler);
  visitor.visit_expression(&mut expr);

  let call = match &expr {
    Expr::CallExpression(call) => call,
    other => panic!("expected call expression, got {:?}", other),
  };

  let member = call
    .callee
    .as_member_expression()
    .expect("expected member callee");
  let parent = member
    .object()
    .as_member_expression()
    .expect("expected nested member object");
  assert!(matches!(parent.object(), Expr::Identifier(id) if id.name == "css"));
  assert!(matches!(member_prop(parent), MemberProp::Ident(id) if id.name == "display"));
  assert!(matches!(member_prop(member), MemberProp::Ident(id) if id.name == "flex"));
  assert_eq!(compiler.registered.len(), 0);
  assert_eq!(compiler.hoist_count, 0);
}

#[test]
fn visitor_compiles_atoms_nested_in_computed_callee_keys() {
  let mut compiler = MockCompiler::new(default_imports());
  let mut expr = owned("handlers[css.display.flex]()");

  let mut visitor = create_utility_styles_visitor(&mut compiler);
  visitor.visit_expression(&mut expr);

  let call = match &expr {
    Expr::CallExpression(call) => call,
    other => panic!("expected call expression, got {:?}", other),
  };
  let member = call
    .callee
    .as_member_expression()
    .expect("expected member callee");
  match member_prop(member) {
    MemberProp::Computed(computed) => assert!(matches!(computed, Expr::ObjectExpression(_))),
    other => panic!("expected computed property, got {:?}", other),
  }
  assert_eq!(compiler.registered.len(), 1);
}

#[test]
fn visitor_leaves_non_evaluable_atom_untouched() {
  // A non-evaluable static atom is left as written for the runtime.
  let mut compiler = MockCompiler::with_shape(default_imports(), FlatShape::NonEvaluable);
  let mut expr = owned("css.display.flex");
  let mut visitor = create_utility_styles_visitor(&mut compiler);
  visitor.visit_expression(&mut expr);

  assert!(expr.is_member_expression());
  assert_eq!(compiler.registered.len(), 0);
}

#[test]
fn compile_dynamic_style_uses_verbatim_custom_property_name() {
  let mut compiler = MockCompiler::new(default_imports());
  let result = compile_dynamic_style(&mut compiler, call("css['accent-color'](value)"));
  assert!(matches!(result, Some(Expr::CallExpression(_))));

  let injected = &compiler.registered[0];
  let custom_property_name = "--x-accent-color";
  let property_rule = injected
    .iter()
    .find(|style| style.class_name == custom_property_name)
    .expect("missing @property rule");
  assert!(
    property_rule
      .ltr
      .contains(&format!("@property {custom_property_name}"))
  );

  let call_expr = match result {
    Some(Expr::CallExpression(call)) => call,
    other => panic!("expected call expression, got {:?}", other),
  };
  let member = call_expr
    .callee
    .as_member_expression()
    .expect("expected member callee");
  assert!(matches!(member_prop(member), MemberProp::Computed(_)));
}

#[test]
fn compile_dynamic_style_rejects_unsafe_computed_property_name() {
  let mut compiler = MockCompiler::new(default_imports());

  assert!(compile_dynamic_style(&mut compiler, call("css['color; } body {'](value)")).is_none());
  assert!(compiler.registered.is_empty());
  assert_eq!(compiler.hoist_count, 0);
}
