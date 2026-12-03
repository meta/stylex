//! Record module declarations and call positions for later compiler phases.

use stylex_oxc_ast::{
  alloc_keep,
  ast::{
    ArrowFunctionExpression, BindingPattern, CallExpression as CallExpr, Declaration,
    Expression as Expr, ForInStatement, ForOfStatement, ForStatementInit, ForStatementLeft,
    Function, ObjectPropertyKind, Program, PropertyKey, PropertyKind, Statement, TSAsExpression,
    TSModuleBlock, TSSatisfiesExpression, TSTypeAssertion, VariableDeclarator as VarDeclarator,
  },
  syntax::scope::ScopeFlags,
  visit::{Visit, walk},
};

use stylex_ast::ast::convertors::normalize_expr;
use stylex_enums::top_level_expression::TopLevelExpressionKind;
use stylex_structures::top_level_expression::TopLevelExpression;

use crate::{
  call_positions::{CallPositions, Position},
  state_manager::StateManager,
};

/// Records every top-level expression the module declares, so a later phase can find a call by the name it was bound to instead of walking the module again.
/// The recorded expressions are arena clones (contexts kept), so a later rewrite of the program
/// never reaches them.
pub fn fill_top_level_expressions<'a>(module: &Program<'a>, state: &mut StateManager<'a>) {
  module.body.iter().for_each(|item| match item {
    Statement::ExportDeclaration(export_decl) => {
      if let Declaration::VariableDeclaration(decl_var) = &export_decl.declaration {
        for decl in &decl_var.declarations {
          record_top_level_declarator(state, TopLevelExpressionKind::NamedExport, decl);
        }
      }
    },
    Statement::ExportDefaultDeclaration(export_decl) => {
      // SWC's `ExportDefaultExpr`: an expression, not a function or class declaration.
      let Some(expr) = export_decl.declaration.as_expression() else {
        return;
      };
      if is_unmatchable_literal(expr) {
        return;
      }
      let recorded = match expr {
        Expr::ParenthesizedExpression(paren) => &paren.expression,
        expr => expr,
      };
      state.push_top_level_expression(TopLevelExpression(
        TopLevelExpressionKind::DefaultExport,
        alloc_keep(recorded, state.allocator()),
        None,
      ));
    },
    Statement::VariableDeclaration(var) => {
      for decl in &var.declarations {
        record_top_level_declarator(state, TopLevelExpressionKind::Stmt, decl);
      }
    },
    _ => {},
  });
}

/// Record one declarator of a top-level variable declaration, `kind` telling an exported one from a plain statement.
fn record_top_level_declarator<'a>(
  state: &mut StateManager<'a>,
  kind: TopLevelExpressionKind,
  decl: &VarDeclarator<'a>,
) {
  let Some(decl_init) = decl.init.as_ref() else {
    return;
  };

  let BindingPattern::BindingIdentifier(ident) = &decl.id else {
    return;
  };

  if !is_unmatchable_literal(decl_init) {
    // The copy of the declarator recorded before the discovery walk holds the same initializer
    // when the walk left it unchanged; recorded nodes are never changed in place.
    let recorded = match state
      .unchanged_declaration_copy(decl)
      .and_then(|copy| copy.init.as_ref())
    {
      Some(init) => init,
      None => alloc_keep(decl_init, state.allocator()),
    };
    state.push_top_level_expression(TopLevelExpression(
      kind,
      recorded,
      Some(ident.name.as_str().into()),
    ));
  }

  fill_state_declarations(state, decl);
}

/// Whether a top-level expression is a literal no reader of the recorded expressions can ask for.
fn is_unmatchable_literal(expr: &Expr<'_>) -> bool {
  match expr {
    Expr::ObjectExpression(object) => {
      !object.properties.is_empty()
        && object.properties.iter().all(|prop| match prop {
          ObjectPropertyKind::SpreadProperty(_) => false,
          ObjectPropertyKind::ObjectProperty(prop) => match prop.kind {
            PropertyKind::Get | PropertyKind::Set => false,
            PropertyKind::Init if prop.method => false,
            PropertyKind::Init if prop.shorthand => true,
            PropertyKind::Init => !could_be_compiled_namespace(&prop.value),
          },
        })
    },
    _ => matches!(normalize_expr(expr), Expr::ArrayExpression(_)),
  }
}

/// Whether a property value has a shape a compiled namespace has: a function, or an object literal holding a `$$css` key.
fn could_be_compiled_namespace(value: &Expr<'_>) -> bool {
  match value {
    // SWC's `Lit` covers JSX text too, which is never an expression here.
    lit if lit.is_literal() => false,
    Expr::Identifier(_) | Expr::TemplateLiteral(_) | Expr::ArrayExpression(_) => false,
    member if member.is_member_expression() => false,
    Expr::ObjectExpression(object) => object.properties.iter().any(|prop| match prop {
      ObjectPropertyKind::SpreadProperty(_) => true,
      ObjectPropertyKind::ObjectProperty(prop) => match prop.kind {
        PropertyKind::Init if prop.shorthand => match &prop.key {
          PropertyKey::StaticIdentifier(ident) => ident.name == "$$css",
          _ => true,
        },
        PropertyKind::Init if !prop.method => match &prop.key {
          _ if prop.computed => true,
          PropertyKey::StaticIdentifier(ident) => ident.name == "$$css",
          PropertyKey::StringLiteral(text) => text.value.as_str() == Some("$$css"),
          _ => true,
        },
        _ => true,
      },
    }),
    _ => true,
  }
}

/// Records one declarator, unless the state already holds it.
pub fn fill_state_declarations<'a>(state: &mut StateManager<'a>, decl: &VarDeclarator<'a>) {
  if !state.holds_declaration(decl) {
    state.push_declaration(decl);
  }
}

/// [`fill_state_declarations`] for a declarator the discovery walk is about to enter: nothing
/// has changed it since an earlier call recorded it.
pub fn fill_unvisited_state_declarations<'a>(
  state: &mut StateManager<'a>,
  decl: &VarDeclarator<'a>,
) {
  if !state.holds_unvisited_declaration(decl) {
    state.push_declaration(decl);
  }
}

/// Records where every call in the module is written, so a later phase can ask the position of a call without walking the module again.
/// A pass that transforms `stylex.create` must call this.
pub fn fill_call_positions<'a>(module: &Program<'a>, state: &mut StateManager<'a>) {
  fill_call_positions_skipping(module, state, |_| false, |_| false);
}

/// [`fill_call_positions`] for a module whose calls are asked about only where
/// `skips_statement` and `skips_expression` do not skip: the calls the skipped
/// statements and expressions hold are not recorded.
pub fn fill_call_positions_skipping<'a>(
  module: &Program<'a>,
  state: &mut StateManager<'a>,
  skips_statement: impl Fn(&Statement<'a>) -> bool,
  skips_expression: impl Fn(&Expr<'a>) -> bool,
) {
  let mut walk = CallPositionWalk {
    positions: CallPositions::default(),
    statement_depth: 0,
    below_program_level: false,
    under_type_assertion: false,
    skips_statement,
    skips_expression,
  };

  walk.visit_program(module);

  state.record_call_positions(walk.positions);
}

/// The walk behind [`fill_call_positions`].
struct CallPositionWalk<S, E> {
  positions: CallPositions,
  /// How many statements enclose the node the walk is at.
  statement_depth: u32,
  /// Whether a function or a namespace encloses the node.
  below_program_level: bool,
  /// Whether a type assertion encloses the node, which only the call directly under one is read for.
  under_type_assertion: bool,
  /// The statements and expressions whose calls nobody asks about.
  skips_statement: S,
  skips_expression: E,
}

impl<S, E> CallPositionWalk<S, E> {
  /// The deepest a call can be and still stand at program level.
  const PROGRAM_LEVEL_DEPTH: u32 = 1;

  fn at_program_level(&self) -> bool {
    self.statement_depth <= Self::PROGRAM_LEVEL_DEPTH && !self.below_program_level
  }

  /// Walks what a function or a namespace holds, with everything in it read as below program level.
  fn enclosed(&mut self, walk: impl FnOnce(&mut Self)) {
    let enclosing = std::mem::replace(&mut self.below_program_level, true);

    walk(self);

    self.below_program_level = enclosing;
  }

  /// Walks one more statement deep.
  fn deeper(&mut self, walk: impl FnOnce(&mut Self)) {
    self.statement_depth += 1;

    walk(self);

    self.statement_depth -= 1;
  }

  /// Walks what a type assertion holds.
  fn asserted(&mut self, walk: impl FnOnce(&mut Self)) {
    let enclosing = std::mem::replace(&mut self.under_type_assertion, true);

    walk(self);

    self.under_type_assertion = enclosing;
  }
}

impl<'a, S: Fn(&Statement<'a>) -> bool, E: Fn(&Expr<'a>) -> bool> Visit<'a>
  for CallPositionWalk<S, E>
{
  fn visit_expression(&mut self, expr: &Expr<'a>) {
    if (self.skips_expression)(expr) {
      return;
    }
    walk::walk_expression(self, expr);
  }

  fn visit_statement(&mut self, stmt: &Statement<'a>) {
    if (self.skips_statement)(stmt) {
      return;
    }
    if let Statement::ExpressionStatement(statement) = stmt
      && let Expr::CallExpression(call) = normalize_expr(&statement.expression)
    {
      self.positions.record(call.span, Position::BareStatement);
    }

    // SWC kept module declarations (imports and exports) apart from statements, so they add
    // no depth; the declaration an export holds is not a statement there either.
    if stmt.is_module_declaration() {
      walk::walk_statement(self, stmt);
      return;
    }

    self.deeper(|walk| walk::walk_statement(walk, stmt));
  }

  /// The initializer of a `for` head is a declaration of its own below the loop, and a declaration is a statement.
  fn visit_for_statement_init(&mut self, init: &ForStatementInit<'a>) {
    match init {
      ForStatementInit::VariableDeclaration(var_decl) => {
        self.deeper(|walk| walk.visit_variable_declaration(var_decl));
      },
      init => walk::walk_for_statement_init(self, init),
    }
  }

  fn visit_for_in_statement(&mut self, stmt: &ForInStatement<'a>) {
    self.for_head(&stmt.left);
    self.visit_expression(&stmt.right);
    self.visit_statement(&stmt.body);
  }

  fn visit_for_of_statement(&mut self, stmt: &ForOfStatement<'a>) {
    self.for_head(&stmt.left);
    self.visit_expression(&stmt.right);
    self.visit_statement(&stmt.body);
  }

  fn visit_call_expression(&mut self, call: &CallExpr<'a>) {
    if self.at_program_level() {
      self.positions.record(call.span, Position::ProgramLevel);
    }

    if self.under_type_assertion {
      self.positions.record(call.span, Position::TypeAsserted);
    }

    let enclosing = std::mem::replace(&mut self.under_type_assertion, false);

    walk::walk_call_expression(self, call);

    self.under_type_assertion = enclosing;
  }

  fn visit_ts_as_expression(&mut self, assertion: &TSAsExpression<'a>) {
    self.asserted(|walk| walk.visit_expression(&assertion.expression));
  }

  fn visit_ts_satisfies_expression(&mut self, assertion: &TSSatisfiesExpression<'a>) {
    self.asserted(|walk| walk.visit_expression(&assertion.expression));
  }

  fn visit_ts_type_assertion(&mut self, assertion: &TSTypeAssertion<'a>) {
    self.asserted(|walk| walk.visit_expression(&assertion.expression));
  }

  /// A namespace holds module items, so its statements would read as the statements of the module itself and its exports would read as the module's own.
  fn visit_ts_module_block(&mut self, block: &TSModuleBlock<'a>) {
    self.enclosed(|walk| walk::walk_ts_module_block(walk, block));
  }

  /// Functions, methods, constructors, getters and setters are all `Function`s in oxc.
  fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
    self.enclosed(|walk| walk::walk_function(walk, function, flags));
  }

  fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
    self.enclosed(|walk| walk::walk_arrow_function_expression(walk, arrow));
  }
}

impl<'a, S: Fn(&Statement<'a>) -> bool, E: Fn(&Expr<'a>) -> bool> CallPositionWalk<S, E> {
  /// SWC's `visit_for_head`: a declaration head is one statement deeper, a pattern is not.
  fn for_head(&mut self, head: &ForStatementLeft<'a>) {
    match head {
      ForStatementLeft::VariableDeclaration(_) => {
        self.deeper(|walk| walk::walk_for_statement_left(walk, head));
      },
      head => walk::walk_for_statement_left(self, head),
    }
  }
}
