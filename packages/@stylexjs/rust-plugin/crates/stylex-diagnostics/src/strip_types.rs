//! TypeScript-only syntax removed from a module, for code frames.
//!
//! A code frame finds an expression in a reparse of the module by structural
//! equality. With SWC that reparse goes through `swc_ecma_transforms_typescript::strip`;
//! a front end without SWC goes through this visitor instead. It removes what
//! `strip` removes from expressions (type assertions, `!`, instantiation and
//! type arguments, parameter and return types, type parameters), and it moves
//! what `strip` moves: with parameter properties, `this.x = x` and the
//! instance field initializers go into the constructor after `super(...)`,
//! because a frame takes the first match in that order. Enums and namespaces
//! are not lowered: SWC's lowering inlines enum members, so SWC finds no frame
//! for `E.A` where this finds it.

use std::mem;

use swc_core::{
  common::{DUMMY_SP, Spanned, util::take::Take},
  ecma::{
    ast::*,
    utils::constructor::inject_after_super,
    visit::{VisitMut, VisitMutWith},
  },
};

#[derive(Default)]
pub(crate) struct StripTypes {
  /// Whether the class being visited has parameter properties.
  in_class_prop: bool,
  /// Assignments to inject into its constructor (boxed, as
  /// `inject_after_super` takes them).
  #[allow(clippy::vec_box)]
  in_class_prop_init: Vec<Box<Expr>>,
}

/// `this.<prop> = value`.
fn assign_to_this(prop: MemberProp, value: Expr) -> Box<Expr> {
  Box::new(Expr::Assign(AssignExpr {
    span: DUMMY_SP,
    op: AssignOp::Assign,
    left: AssignTarget::Simple(SimpleAssignTarget::Member(MemberExpr {
      span: DUMMY_SP,
      obj: Box::new(Expr::This(ThisExpr { span: DUMMY_SP })),
      prop,
    })),
    right: Box::new(value),
  }))
}

impl VisitMut for StripTypes {
  fn visit_mut_class_members(&mut self, members: &mut Vec<ClassMember>) {
    let saved = (
      mem::take(&mut self.in_class_prop),
      mem::take(&mut self.in_class_prop_init),
    );
    members.retain(|member| match member {
      ClassMember::TsIndexSignature(..) => false,
      ClassMember::Constructor(Constructor { body: None, .. }) => false,
      ClassMember::Method(ClassMethod {
        is_abstract,
        function,
        ..
      })
      | ClassMember::PrivateMethod(PrivateMethod {
        is_abstract,
        function,
        ..
      }) => !is_abstract && function.body.is_some(),
      ClassMember::ClassProp(ClassProp { declare: true, .. })
      | ClassMember::ClassProp(ClassProp {
        is_abstract: true, ..
      })
      | ClassMember::AutoAccessor(AutoAccessor {
        is_abstract: true, ..
      }) => false,
      _ => true,
    });
    members.visit_mut_children_with(self);
    let (in_class_prop, mut init_list) = (
      mem::replace(&mut self.in_class_prop, saved.0),
      mem::replace(&mut self.in_class_prop_init, saved.1),
    );
    if !in_class_prop {
      return;
    }
    let mut constructor = None;
    for member in members.iter_mut() {
      match member {
        ClassMember::Constructor(c) => constructor = Some(c),
        ClassMember::ClassProp(ClassProp {
          key,
          value: value @ Some(..),
          is_static: false,
          span,
          ..
        }) => {
          let prop = match key.clone() {
            PropName::Ident(name) => MemberProp::Ident(name),
            PropName::Computed(computed) => MemberProp::Computed(computed),
            other => MemberProp::Computed(ComputedPropName {
              span: other.span(),
              expr: Box::new(match other {
                PropName::Str(s) => Expr::Lit(Lit::Str(s)),
                PropName::Num(n) => Expr::Lit(Lit::Num(n)),
                PropName::BigInt(b) => Expr::Lit(Lit::BigInt(b)),
                _ => Expr::Invalid(Invalid { span: DUMMY_SP }),
              }),
            }),
          };
          let mut init = assign_to_this(prop, *value.take().unwrap());
          if let Expr::Assign(assign) = &mut *init {
            assign.span = *span;
          }
          init_list.push(init);
        },
        ClassMember::PrivateProp(PrivateProp {
          key,
          value: value @ Some(..),
          is_static: false,
          span,
          ..
        }) => {
          let mut init =
            assign_to_this(MemberProp::PrivateName(key.clone()), *value.take().unwrap());
          if let Expr::Assign(assign) = &mut *init {
            assign.span = *span;
          }
          init_list.push(init);
        },
        _ => {},
      }
    }
    if let Some(constructor) = constructor {
      inject_after_super(constructor, init_list);
    }
  }

  fn visit_mut_constructor(&mut self, constructor: &mut Constructor) {
    for param in constructor.params.iter_mut() {
      let ParamOrTsParamProp::TsParamProp(prop) = param else {
        continue;
      };
      let (pat, ident) = match &prop.param {
        TsParamPropParam::Ident(binding) => (Pat::Ident(binding.clone()), binding.id.clone()),
        TsParamPropParam::Assign(assign) => {
          let Pat::Ident(binding) = &*assign.left else {
            continue;
          };
          (Pat::Assign(assign.clone()), binding.id.clone())
        },
      };
      let mut value = ident.clone();
      value.optional = false;
      self.in_class_prop = true;
      self.in_class_prop_init.push(assign_to_this(
        MemberProp::Ident(ident.into()),
        Expr::Ident(value),
      ));
      *param = ParamOrTsParamProp::Param(Param {
        span: prop.span,
        decorators: prop.decorators.take(),
        pat,
      });
    }
    constructor.params.visit_mut_children_with(self);
    constructor.body.visit_mut_with(self);
  }

  fn visit_mut_expr(&mut self, expr: &mut Expr) {
    loop {
      let inner = match expr {
        Expr::TsAs(e) => &mut e.expr,
        Expr::TsSatisfies(e) => &mut e.expr,
        Expr::TsNonNull(e) => &mut e.expr,
        Expr::TsTypeAssertion(e) => &mut e.expr,
        Expr::TsConstAssertion(e) => &mut e.expr,
        Expr::TsInstantiation(e) => &mut e.expr,
        _ => break,
      };
      *expr = *std::mem::take(inner);
    }
    expr.visit_mut_children_with(self);
  }

  fn visit_mut_simple_assign_target(&mut self, target: &mut SimpleAssignTarget) {
    loop {
      let inner = match target {
        SimpleAssignTarget::TsAs(e) => &mut e.expr,
        SimpleAssignTarget::TsSatisfies(e) => &mut e.expr,
        SimpleAssignTarget::TsNonNull(e) => &mut e.expr,
        SimpleAssignTarget::TsTypeAssertion(e) => &mut e.expr,
        SimpleAssignTarget::TsInstantiation(e) => &mut e.expr,
        _ => break,
      };
      match SimpleAssignTarget::try_from(std::mem::take(inner)) {
        Ok(simple) => *target = simple,
        Err(_) => break,
      }
    }
    target.visit_mut_children_with(self);
  }

  fn visit_mut_opt_ts_type_ann(&mut self, ann: &mut Option<Box<TsTypeAnn>>) {
    *ann = None;
  }

  fn visit_mut_opt_ts_type_param_decl(&mut self, params: &mut Option<Box<TsTypeParamDecl>>) {
    *params = None;
  }

  fn visit_mut_opt_ts_type_param_instantiation(
    &mut self,
    args: &mut Option<Box<TsTypeParamInstantiation>>,
  ) {
    *args = None;
  }

  fn visit_mut_class(&mut self, class: &mut Class) {
    class.implements.clear();
    class.is_abstract = false;
    class.visit_mut_children_with(self);
  }

  fn visit_mut_binding_ident(&mut self, ident: &mut BindingIdent) {
    ident.type_ann = None;
    ident.id.optional = false;
  }

  fn visit_mut_function(&mut self, function: &mut Function) {
    function.this_param = None;
    function.visit_mut_children_with(self);
  }
}

#[cfg(test)]
#[path = "tests/strip_types_test.rs"]
mod tests;
