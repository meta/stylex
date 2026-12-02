//! Flow differential support (`examples/flow_diff.rs`): strips the type
//! syntax the SWC Flow parser keeps in the IR, so its IR can be compared with
//! the oxc front end's, which parses Flow with its type syntax blanked
//! (`stylex_frontend_oxc::flow`). Not part of the API.
//!
//! Stripped: annotations, type parameters and arguments, `implements`, type
//! casts (`(x: T)`, `as`, `as const`, `satisfies`), optional markers on
//! bindings and properties, `declare` members and declarations, type aliases,
//! interfaces, `declare module` and type-only exports. Kept: imports (the oxc
//! front end marks Flow's type-only imports in the IR) and enums.

use swc_core::ecma::ast::*;
use swc_core::ecma::visit::{VisitMut, VisitMutWith};

pub(crate) struct StripFlowTypes;

fn is_type_decl(decl: &Decl) -> bool {
    match decl {
        Decl::TsTypeAlias(_) | Decl::TsInterface(_) | Decl::TsModule(_) => true,
        Decl::Fn(f) => f.declare,
        Decl::Class(c) => c.declare,
        Decl::Var(v) => v.declare,
        Decl::TsEnum(e) => e.declare,
        _ => false,
    }
}

fn is_type_stmt(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Decl(decl) if is_type_decl(decl))
}

fn is_type_item(item: &ModuleItem) -> bool {
    match item {
        ModuleItem::Stmt(stmt) => is_type_stmt(stmt),
        ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(export)) => is_type_decl(&export.decl),
        ModuleItem::ModuleDecl(ModuleDecl::ExportNamed(export)) => export.type_only,
        ModuleItem::ModuleDecl(ModuleDecl::ExportAll(export)) => export.type_only,
        ModuleItem::ModuleDecl(
            ModuleDecl::TsExportAssignment(_)
            | ModuleDecl::TsNamespaceExport(_)
            | ModuleDecl::TsImportEquals(_),
        ) => true,
        _ => false,
    }
}

impl VisitMut for StripFlowTypes {
    fn visit_mut_module_items(&mut self, items: &mut Vec<ModuleItem>) {
        items.retain(|item| !is_type_item(item));
        items.visit_mut_children_with(self);
    }

    fn visit_mut_stmts(&mut self, stmts: &mut Vec<Stmt>) {
        stmts.retain(|stmt| !is_type_stmt(stmt));
        stmts.visit_mut_children_with(self);
    }

    fn visit_mut_class_members(&mut self, members: &mut Vec<ClassMember>) {
        members.retain(|member| match member {
            ClassMember::ClassProp(prop) => !prop.declare,
            ClassMember::PrivateProp(_) => true,
            ClassMember::TsIndexSignature(_) => false,
            ClassMember::Method(method) => method.function.body.is_some(),
            _ => true,
        });
        members.visit_mut_children_with(self);
    }

    fn visit_mut_expr(&mut self, expr: &mut Expr) {
        loop {
            let taken = std::mem::replace(
                expr,
                Expr::Invalid(Invalid {
                    span: swc_core::common::DUMMY_SP,
                }),
            );
            *expr = match taken {
                Expr::TsAs(e) => *e.expr,
                Expr::TsTypeAssertion(e) => *e.expr,
                Expr::TsConstAssertion(e) => *e.expr,
                Expr::TsSatisfies(e) => *e.expr,
                Expr::TsNonNull(e) => *e.expr,
                Expr::TsInstantiation(e) => *e.expr,
                other => {
                    *expr = other;
                    break;
                }
            };
        }
        expr.visit_mut_children_with(self);
    }

    fn visit_mut_binding_ident(&mut self, ident: &mut BindingIdent) {
        ident.type_ann = None;
        ident.id.optional = false;
    }

    fn visit_mut_array_pat(&mut self, pat: &mut ArrayPat) {
        pat.type_ann = None;
        pat.optional = false;
        pat.visit_mut_children_with(self);
    }

    fn visit_mut_object_pat(&mut self, pat: &mut ObjectPat) {
        pat.type_ann = None;
        pat.optional = false;
        pat.visit_mut_children_with(self);
    }

    fn visit_mut_rest_pat(&mut self, pat: &mut RestPat) {
        pat.type_ann = None;
        pat.visit_mut_children_with(self);
    }

    fn visit_mut_assign_pat(&mut self, pat: &mut AssignPat) {
        pat.visit_mut_children_with(self);
    }

    fn visit_mut_function(&mut self, function: &mut Function) {
        function.type_params = None;
        function.return_type = None;
        function.this_param = None;
        function.params.retain(|param| {
            !matches!(&param.pat, Pat::Ident(ident) if ident.id.sym == "this" && ident.type_ann.is_some())
        });
        function.visit_mut_children_with(self);
    }

    fn visit_mut_arrow_expr(&mut self, arrow: &mut ArrowExpr) {
        arrow.type_params = None;
        arrow.return_type = None;
        arrow.visit_mut_children_with(self);
    }

    fn visit_mut_class(&mut self, class: &mut Class) {
        class.type_params = None;
        class.super_type_params = None;
        class.implements.clear();
        class.visit_mut_children_with(self);
    }

    fn visit_mut_class_prop(&mut self, prop: &mut ClassProp) {
        prop.type_ann = None;
        prop.is_optional = false;
        prop.readonly = false;
        prop.definite = false;
        prop.visit_mut_children_with(self);
    }

    fn visit_mut_private_prop(&mut self, prop: &mut PrivateProp) {
        prop.type_ann = None;
        prop.is_optional = false;
        prop.readonly = false;
        prop.definite = false;
        prop.visit_mut_children_with(self);
    }

    fn visit_mut_class_method(&mut self, method: &mut ClassMethod) {
        method.is_optional = false;
        method.visit_mut_children_with(self);
    }

    fn visit_mut_call_expr(&mut self, call: &mut CallExpr) {
        call.type_args = None;
        call.visit_mut_children_with(self);
    }

    fn visit_mut_new_expr(&mut self, new: &mut NewExpr) {
        new.type_args = None;
        new.visit_mut_children_with(self);
    }

    fn visit_mut_opt_call(&mut self, call: &mut OptCall) {
        call.type_args = None;
        call.visit_mut_children_with(self);
    }

    fn visit_mut_tagged_tpl(&mut self, tpl: &mut TaggedTpl) {
        tpl.type_params = None;
        tpl.visit_mut_children_with(self);
    }

    fn visit_mut_jsx_opening_element(&mut self, element: &mut JSXOpeningElement) {
        element.type_args = None;
        element.visit_mut_children_with(self);
    }

    fn visit_mut_param(&mut self, param: &mut Param) {
        param.visit_mut_children_with(self);
    }

    fn visit_mut_ts_type(&mut self, _: &mut TsType) {}
}
