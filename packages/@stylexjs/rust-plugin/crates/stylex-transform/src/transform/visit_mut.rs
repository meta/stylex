mod visit_mut_decl;
mod visit_mut_export_decl;
mod visit_mut_export_default_expr;
mod visit_mut_expr;
mod visit_mut_import_decl;
mod visit_mut_jsx_attr_or_spread;
mod visit_mut_jsx_opening_element;
mod visit_mut_module;
mod visit_mut_module_items;
mod visit_mut_named_export;
mod visit_mut_stmt;
mod visit_mut_stmts;
mod visit_mut_var_declarator;
mod visit_mut_var_declarators;

use super::StyleXTransform;
use stylex_oxc_ast::{
  allocator::Vec as ArenaVec,
  ast::{
    Declaration, ExportDeclaration, ExportDefaultDeclaration, ExportFromDeclaration,
    ExportNamedDeclaration, Expression, ImportDeclaration, JSXAttributeItem, JSXOpeningElement,
    Program, Statement, TSClassImplements, TSIndexSignature, TSInterfaceDeclaration,
    TSInterfaceHeritage, TSModuleBlock, TSType, TSTypeAliasDeclaration, TSTypeAnnotation,
    TSTypeParameter, TSTypeParameterDeclaration, TSTypeParameterInstantiation, TSTypePredicate,
    VariableDeclarator,
  },
  visit::VisitMut,
};

/// The StyleX pass as an oxc visitor. It follows the hooks SWC's `VisitMut` gave the pass:
///
/// - SWC visited a module's items (`visit_mut_module_items`) apart from nested statement lists
///   (`visit_mut_stmts`). oxc has one statement list type, so the program body and TypeScript
///   module blocks (whose bodies were module items in SWC) take the module-items hook, and
///   every other list the statements hook.
/// - SWC's `export const …` (`ExportDecl`) and `export { … }` (`NamedExport`) are one oxc node,
///   told apart by whether it has a declaration; `export { … } from` is its own node.
/// - The pass skipped TypeScript types (`noop_visit_mut_type!`), so the type nodes SWC skipped
///   are skipped here.
/// - SWC's `visit_mut_prop_name` and `visit_mut_member_prop` skipped identifier names in
///   `Discover`; oxc never visits an identifier name as an expression, so they have no
///   counterpart.
impl<'a> VisitMut<'a> for StyleXTransform<'a> {
  fn visit_program(&mut self, program: &mut Program<'a>) {
    self.visit_mut_program_impl(program);
  }

  fn visit_ts_module_block(&mut self, block: &mut TSModuleBlock<'a>) {
    self.visit_mut_module_items_impl(&mut block.body);
  }

  fn visit_import_declaration(&mut self, import_decl: &mut ImportDeclaration<'a>) {
    self.visit_mut_import_decl_impl(import_decl);
  }

  fn visit_variable_declarators(
    &mut self,
    var_declarators: &mut ArenaVec<'a, VariableDeclarator<'a>>,
  ) {
    self.visit_mut_var_declarators_impl(var_declarators);
  }

  fn visit_variable_declarator(&mut self, var_declarator: &mut VariableDeclarator<'a>) {
    self.visit_mut_var_declarator_impl(var_declarator);
  }

  fn visit_export_declaration(&mut self, export: &mut ExportDeclaration<'a>) {
    self.visit_mut_export_decl_impl(export);
  }

  fn visit_export_named_declaration(&mut self, export: &mut ExportNamedDeclaration<'a>) {
    self.visit_mut_named_export_impl(export);
  }

  fn visit_export_from_declaration(&mut self, export: &mut ExportFromDeclaration<'a>) {
    self.visit_mut_export_from_impl(export);
  }

  fn visit_statements(&mut self, stmts: &mut ArenaVec<'a, Statement<'a>>) {
    self.visit_mut_stmts_impl(stmts);
  }

  fn visit_statement(&mut self, stmt: &mut Statement<'a>) {
    self.visit_mut_stmt_impl(stmt);
  }

  fn visit_expression(&mut self, expr: &mut Expression<'a>) {
    self.visit_mut_expr_impl(expr);
  }

  fn visit_export_default_declaration(&mut self, export: &mut ExportDefaultDeclaration<'a>) {
    self.visit_mut_export_default_expr_impl(export);
  }

  fn visit_declaration(&mut self, decl: &mut Declaration<'a>) {
    self.visit_mut_decl_impl(decl);
  }

  fn visit_jsx_opening_element(&mut self, jsx_opening_element: &mut JSXOpeningElement<'a>) {
    self.visit_mut_jsx_opening_element_impl(jsx_opening_element);
  }

  fn visit_jsx_attribute_items(&mut self, jsx_attrs: &mut ArenaVec<'a, JSXAttributeItem<'a>>) {
    self.visit_mut_jsx_attr_or_spreads_impl(jsx_attrs);
  }

  // SWC's `noop_visit_mut_type!`.
  fn visit_ts_type(&mut self, _: &mut TSType<'a>) {}
  fn visit_ts_type_annotation(&mut self, _: &mut TSTypeAnnotation<'a>) {}
  fn visit_ts_type_parameter(&mut self, _: &mut TSTypeParameter<'a>) {}
  fn visit_ts_type_parameter_declaration(&mut self, _: &mut TSTypeParameterDeclaration<'a>) {}
  fn visit_ts_type_parameter_instantiation(&mut self, _: &mut TSTypeParameterInstantiation<'a>) {}
  fn visit_ts_type_predicate(&mut self, _: &mut TSTypePredicate<'a>) {}
  fn visit_ts_interface_declaration(&mut self, _: &mut TSInterfaceDeclaration<'a>) {}
  fn visit_ts_type_alias_declaration(&mut self, _: &mut TSTypeAliasDeclaration<'a>) {}
  fn visit_ts_index_signature(&mut self, _: &mut TSIndexSignature<'a>) {}
  fn visit_ts_class_implements(&mut self, _: &mut TSClassImplements<'a>) {}
  fn visit_ts_interface_heritage(&mut self, _: &mut TSInterfaceHeritage<'a>) {}
}
