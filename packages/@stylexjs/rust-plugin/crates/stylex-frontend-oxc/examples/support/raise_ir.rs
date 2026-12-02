//! Raising captured IR nodes (`swc_ecma_ast`, as the emitter printed them) to
//! oxc nodes with the same shape: spans, `raw` text (absent on generated
//! numbers) and parentheses kept. Covers JavaScript and JSX; a class or a
//! TypeScript node makes the raise give up (`None`), and the caller counts
//! it as not raised.

use oxc_allocator::{Allocator, Box as ABox, Vec as AVec};
use oxc_ast::{ast as o, builder::AstBuilder};
use oxc_span::Span;
use oxc_syntax::operator::{
  AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};
use serde_json::Value;
use stylex_frontend_oxc::print_oxc;
use swc_core::ecma::ast as ir;
use swc_core::ecma::visit::{VisitMut, VisitMutWith};

type O<T> = Option<T>;

/// Deserializes the captured `node` of `kind`, raises it and prints it with
/// the oxc printer. `None` when the node cannot be read or raised.
pub fn raise_and_print(kind: &str, mut node: Value) -> Option<anyhow::Result<String>> {
  restore_non_finite(&mut node);
  let allocator = Allocator::default();
  let r = Raise {
    ast: AstBuilder::new(&allocator),
    alloc: &allocator,
  };
  macro_rules! read {
    ($t:ty) => {{
      let mut n: $t = serde_json::from_value(node).ok()?;
      n.visit_mut_with(&mut RestoreNonFinite);
      n
    }};
  }
  Some(match kind {
    "Expr" => {
      let n = read!(ir::Expr);
      print_oxc::print_expression(&r.expr(&n)?)
    },
    "Stmt" => {
      let n = read!(ir::Stmt);
      print_oxc::print_statement(&r.stmt(&n)?)
    },
    "ModuleItem" => {
      let n = read!(ir::ModuleItem);
      let stmt = match &n {
        ir::ModuleItem::Stmt(s) => r.stmt(s)?,
        ir::ModuleItem::ModuleDecl(d) => r.module_decl(d)?,
      };
      print_oxc::print_statement(&stmt)
    },
    "Decl" => {
      let n = read!(ir::Decl);
      let stmt = r.decl(&n)?;
      print_oxc::print_declaration(stmt.as_declaration()?)
    },
    "JSXAttrOrSpread" => {
      let n = read!(ir::JSXAttrOrSpread);
      print_oxc::print_jsx_attribute_item(&r.jsx_attr(&n)?)
    },
    "Pat" => {
      let n = read!(ir::Pat);
      let (pat, ty, optional) = r.pat(&n)?;
      if ty {
        return None;
      }
      print_oxc::print_binding_pattern(&pat, None, optional)
    },
    _ => return None,
  })
}

struct Raise<'a> {
  ast: AstBuilder<'a>,
  alloc: &'a Allocator,
}

fn span(s: swc_core::common::Span) -> Span {
  Span::new(s.lo.0, s.hi.0)
}

impl<'a> Raise<'a> {
  fn s(&self, text: &str) -> &'a str {
    self.alloc.alloc_str(text)
  }

  fn vec<T>(&self, items: Vec<T>) -> AVec<'a, T> {
    AVec::from_iter_in(items, &self.alloc)
  }

  fn bx<T>(&self, v: T) -> ABox<'a, T> {
    ABox::new_in(v, &self.alloc)
  }

  fn all<I, T>(
    &self,
    items: impl IntoIterator<Item = I>,
    f: impl Fn(&Self, I) -> O<T>,
  ) -> O<Vec<T>> {
    items.into_iter().map(|i| f(self, i)).collect()
  }

  fn str_lit(&self, s: &ir::Str) -> O<o::StringLiteral<'a>> {
    let value = s.value.as_str()?;
    Some(o::StringLiteral::new(
      span(s.span),
      self.s(value),
      s.raw.as_ref().map(|r| self.s(r).into()),
      &self.ast,
    ))
  }

  fn num(&self, n: &ir::Number) -> o::NumericLiteral<'a> {
    o::NumericLiteral::new(
      span(n.span),
      n.value,
      n.raw.as_ref().map(|r| self.s(r).into()),
      oxc_syntax::number::NumberBase::Decimal,
      &self.ast,
    )
  }

  fn ident_ref(&self, i: &ir::Ident) -> O<o::IdentifierReference<'a>> {
    if i.optional {
      return None;
    }
    Some(o::IdentifierReference::new(
      span(i.span),
      self.s(&i.sym),
      &self.ast,
    ))
  }

  fn binding_ident(&self, i: &ir::Ident) -> o::BindingIdentifier<'a> {
    o::BindingIdentifier::new(span(i.span), self.s(&i.sym), &self.ast)
  }

  fn ident_name(&self, i: &ir::IdentName) -> o::IdentifierName<'a> {
    o::IdentifierName::new(span(i.span), self.s(&i.sym), &self.ast)
  }

  fn expr(&self, e: &ir::Expr) -> O<o::Expression<'a>> {
    self.expr_in(e, false)
  }

  /// `in_chain`: inside an `OptChainExpr` (no `ChainExpression` wrapper).
  fn expr_in(&self, e: &ir::Expr, in_chain: bool) -> O<o::Expression<'a>> {
    let ast = &self.ast;
    use o::Expression as E;
    Some(match e {
      ir::Expr::This(t) => E::new_this_expression(span(t.span), ast),
      ir::Expr::Array(a) => {
        let mut elems = Vec::new();
        for el in &a.elems {
          elems.push(match el {
            None => {
              o::ArrayExpressionElement::Elision(self.bx(o::Elision::new(Span::default(), ast)))
            },
            Some(el) if el.spread.is_some() => o::ArrayExpressionElement::SpreadElement(
              o::SpreadElement::boxed(Span::default(), self.expr(&el.expr)?, ast),
            ),
            Some(el) => o::ArrayExpressionElement::from(self.expr(&el.expr)?),
          });
        }
        E::ArrayExpression(o::ArrayExpression::boxed(
          span(a.span),
          self.vec(elems),
          ast,
        ))
      },
      ir::Expr::Object(obj) => E::ObjectExpression(self.bx(self.object(obj)?)),
      ir::Expr::Fn(f) => E::FunctionExpression(self.bx(self.function(
        &f.function,
        o::FunctionType::FunctionExpression,
        f.ident.as_ref(),
      )?)),
      ir::Expr::Unary(u) => E::UnaryExpression(o::UnaryExpression::boxed(
        span(u.span),
        unary(u.op)?,
        self.expr(&u.arg)?,
        ast,
      )),
      ir::Expr::Update(u) => E::UpdateExpression(o::UpdateExpression::boxed(
        span(u.span),
        match u.op {
          ir::UpdateOp::PlusPlus => UpdateOperator::Increment,
          ir::UpdateOp::MinusMinus => UpdateOperator::Decrement,
        },
        u.prefix,
        self.simple_target(&u.arg)?,
        ast,
      )),
      ir::Expr::Bin(b) => {
        let left = self.expr(&b.left)?;
        let right = self.expr(&b.right)?;
        match binary(b.op) {
          Ok(op) => E::BinaryExpression(o::BinaryExpression::boxed(
            span(b.span),
            left,
            op,
            right,
            ast,
          )),
          Err(op) => E::LogicalExpression(o::LogicalExpression::boxed(
            span(b.span),
            left,
            op,
            right,
            ast,
          )),
        }
      },
      ir::Expr::Assign(a) => E::AssignmentExpression(o::AssignmentExpression::boxed(
        span(a.span),
        assign(a.op)?,
        self.assign_target(&a.left)?,
        self.expr(&a.right)?,
        ast,
      )),
      ir::Expr::Member(m) => self.member(m, false)?,
      ir::Expr::Cond(c) => E::ConditionalExpression(o::ConditionalExpression::boxed(
        span(c.span),
        self.expr(&c.test)?,
        self.expr(&c.cons)?,
        self.expr(&c.alt)?,
        ast,
      )),
      ir::Expr::Call(c) => {
        let callee = match &c.callee {
          ir::Callee::Expr(e) => self.expr(e)?,
          ir::Callee::Super(s) => E::Super(self.bx(o::Super::new(span(s.span), ast))),
          ir::Callee::Import(_) => {
            if c.args.is_empty() || c.args.len() > 2 || c.args.iter().any(|a| a.spread.is_some()) {
              return None;
            }
            let source = self.expr(&c.args[0].expr)?;
            let options = match c.args.get(1) {
              Some(a) => Some(self.expr(&a.expr)?),
              None => None,
            };
            return Some(E::ImportExpression(o::ImportExpression::boxed(
              span(c.span),
              source,
              options,
              None,
              ast,
            )));
          },
        };
        if c.type_args.is_some() {
          return None;
        }
        E::CallExpression(o::CallExpression::boxed(
          span(c.span),
          callee,
          None,
          self.args(&c.args)?,
          false,
          ast,
        ))
      },
      ir::Expr::New(n) => {
        if n.type_args.is_some() {
          return None;
        }
        // `new A` (no argument list) keeps a span that ends at the callee.
        let callee = self.expr(&n.callee)?;
        let args = match &n.args {
          Some(args) => self.args(args)?,
          None => {
            if n.span.is_dummy() {
              return None;
            }
            AVec::new_in(&self.alloc)
          },
        };
        let mut s = span(n.span);
        if n.args.is_none() {
          s.end = span(n.callee.span()).end;
        }
        E::NewExpression(o::NewExpression::boxed(s, callee, None, args, ast))
      },
      ir::Expr::Seq(s) => E::SequenceExpression(o::SequenceExpression::boxed(
        span(s.span),
        self.vec(self.all(&s.exprs, |r, e| r.expr(e))?),
        ast,
      )),
      ir::Expr::Ident(i) => E::Identifier(self.bx(self.ident_ref(i)?)),
      ir::Expr::Lit(l) => match l {
        ir::Lit::Str(s) => E::StringLiteral(self.bx(self.str_lit(s)?)),
        ir::Lit::Bool(b) => {
          E::BooleanLiteral(self.bx(o::BooleanLiteral::new(span(b.span), b.value, ast)))
        },
        ir::Lit::Null(n) => E::NullLiteral(self.bx(o::NullLiteral::new(span(n.span), ast))),
        ir::Lit::Num(n) => E::NumericLiteral(self.bx(self.num(n))),
        _ => return None,
      },
      ir::Expr::Tpl(t) => E::TemplateLiteral(self.bx(self.tpl(t)?)),
      ir::Expr::TaggedTpl(t) => {
        if t.type_params.is_some() {
          return None;
        }
        E::TaggedTemplateExpression(o::TaggedTemplateExpression::boxed(
          span(t.span),
          self.expr(&t.tag)?,
          None,
          self.tpl(&t.tpl)?,
          ast,
        ))
      },
      ir::Expr::Arrow(a) => {
        if a.is_generator || a.type_params.is_some() || a.return_type.is_some() {
          return None;
        }
        let params = self.params(a.params.iter().map(|p| (p, &[][..])))?;
        let body = match &*a.body {
          ir::ArrowFunctionBody::FunctionBody(b) => {
            o::ArrowFunctionBody::FunctionBody(self.bx(self.body(&b.stmts, b.span)?))
          },
          ir::ArrowFunctionBody::Expr(e) => o::ArrowFunctionBody::from(self.expr(e)?),
        };
        E::ArrowFunctionExpression(o::ArrowFunctionExpression::boxed(
          span(a.span),
          a.is_async,
          None,
          self.bx(params),
          None,
          body,
          ast,
        ))
      },
      ir::Expr::Paren(p) => E::ParenthesizedExpression(o::ParenthesizedExpression::boxed(
        span(p.span),
        self.expr(&p.expr)?,
        ast,
      )),
      ir::Expr::JSXElement(el) => E::JSXElement(self.bx(self.jsx_element(el)?)),
      ir::Expr::JSXFragment(f) => E::JSXFragment(self.bx(self.jsx_fragment(f)?)),
      ir::Expr::OptChain(c) if !in_chain => {
        let element = match self.opt_chain(c)? {
          E::CallExpression(call) => o::ChainElement::CallExpression(call),
          E::StaticMemberExpression(m) => o::ChainElement::StaticMemberExpression(m),
          E::ComputedMemberExpression(m) => o::ChainElement::ComputedMemberExpression(m),
          E::PrivateFieldExpression(m) => o::ChainElement::PrivateFieldExpression(m),
          _ => return None,
        };
        E::ChainExpression(o::ChainExpression::boxed(span(c.span), element, ast))
      },
      ir::Expr::OptChain(c) => self.opt_chain(c)?,
      _ => return None,
    })
  }

  fn opt_chain(&self, c: &ir::OptChainExpr) -> O<o::Expression<'a>> {
    let ast = &self.ast;
    Some(match &*c.base {
      ir::OptChainBase::Member(m) => {
        let object = self.expr_in(&m.obj, true)?;
        match &m.prop {
          ir::MemberProp::Ident(i) => {
            o::Expression::StaticMemberExpression(o::StaticMemberExpression::boxed(
              span(m.span),
              object,
              self.ident_name(i),
              c.optional,
              ast,
            ))
          },
          ir::MemberProp::Computed(p) => {
            o::Expression::ComputedMemberExpression(o::ComputedMemberExpression::boxed(
              span(m.span),
              object,
              self.expr(&p.expr)?,
              c.optional,
              ast,
            ))
          },
          _ => return None,
        }
      },
      ir::OptChainBase::Call(call) => {
        if call.type_args.is_some() {
          return None;
        }
        o::Expression::CallExpression(o::CallExpression::boxed(
          span(call.span),
          self.expr_in(&call.callee, true)?,
          None,
          self.args(&call.args)?,
          c.optional,
          ast,
        ))
      },
    })
  }

  fn member(&self, m: &ir::MemberExpr, optional: bool) -> O<o::Expression<'a>> {
    let ast = &self.ast;
    let object = self.expr(&m.obj)?;
    Some(match &m.prop {
      ir::MemberProp::Ident(i) => o::Expression::StaticMemberExpression(
        o::StaticMemberExpression::boxed(span(m.span), object, self.ident_name(i), optional, ast),
      ),
      ir::MemberProp::Computed(p) => {
        o::Expression::ComputedMemberExpression(o::ComputedMemberExpression::boxed(
          span(m.span),
          object,
          self.expr(&p.expr)?,
          optional,
          ast,
        ))
      },
      ir::MemberProp::PrivateName(_) => return None,
    })
  }

  fn args(&self, args: &[ir::ExprOrSpread]) -> O<AVec<'a, o::Argument<'a>>> {
    let mut out = Vec::new();
    for a in args {
      let e = self.expr(&a.expr)?;
      out.push(match a.spread {
        Some(s) => o::Argument::SpreadElement(o::SpreadElement::boxed(span(s), e, &self.ast)),
        None => o::Argument::from(e),
      });
    }
    Some(self.vec(out))
  }

  fn tpl(&self, t: &ir::Tpl) -> O<o::TemplateLiteral<'a>> {
    let quasis = t
      .quasis
      .iter()
      .map(|q| {
        let cooked = match &q.cooked {
          Some(c) => Some(oxc_str::JSStr::from_str_in(c.as_str()?, &self.alloc)),
          None => None,
        };
        Some(o::TemplateElement::new(
          span(q.span),
          o::TemplateElementValue {
            raw: self.s(&q.raw).into(),
            cooked,
          },
          q.tail,
          &self.ast,
        ))
      })
      .collect::<O<Vec<_>>>()?;
    let exprs = self.all(&t.exprs, |r, e| r.expr(e))?;
    Some(o::TemplateLiteral::new(
      span(t.span),
      self.vec(quasis),
      self.vec(exprs),
      &self.ast,
    ))
  }

  fn object(&self, obj: &ir::ObjectLit) -> O<o::ObjectExpression<'a>> {
    let ast = &self.ast;
    let mut props = Vec::new();
    for p in &obj.props {
      props.push(match p {
        ir::PropOrSpread::Spread(s) => o::ObjectPropertyKind::SpreadProperty(
          o::SpreadElement::boxed(span(s.dot3_token), self.expr(&s.expr)?, ast),
        ),
        ir::PropOrSpread::Prop(p) => o::ObjectPropertyKind::ObjectProperty(self.bx(self.prop(p)?)),
      });
    }
    Some(o::ObjectExpression::new(
      span(obj.span),
      self.vec(props),
      ast,
    ))
  }

  fn prop_key(&self, key: &ir::PropName) -> O<(o::PropertyKey<'a>, bool)> {
    let ast = &self.ast;
    Some(match key {
      ir::PropName::Ident(i) => (
        o::PropertyKey::StaticIdentifier(self.bx(self.ident_name(i))),
        false,
      ),
      ir::PropName::Str(s) => (
        o::PropertyKey::StringLiteral(self.bx(self.str_lit(s)?)),
        false,
      ),
      ir::PropName::Num(n) => (o::PropertyKey::NumericLiteral(self.bx(self.num(n))), false),
      ir::PropName::Computed(c) => (o::PropertyKey::from(self.expr(&c.expr)?), true),
      ir::PropName::BigInt(_) => return None,
    })
    .map(|(k, c)| {
      let _ = ast;
      (k, c)
    })
  }

  fn prop(&self, p: &ir::Prop) -> O<o::ObjectProperty<'a>> {
    let ast = &self.ast;
    Some(match p {
      ir::Prop::Shorthand(i) => {
        let key = o::PropertyKey::StaticIdentifier(self.bx(o::IdentifierName::new(
          span(i.span),
          self.s(&i.sym),
          ast,
        )));
        o::ObjectProperty::new(
          span(i.span),
          o::PropertyKind::Init,
          key,
          o::Expression::Identifier(self.bx(self.ident_ref(i)?)),
          false,
          true,
          false,
          ast,
        )
      },
      ir::Prop::KeyValue(kv) => {
        let (key, computed) = self.prop_key(&kv.key)?;
        o::ObjectProperty::new(
          Span::default(),
          o::PropertyKind::Init,
          key,
          self.expr(&kv.value)?,
          false,
          false,
          computed,
          ast,
        )
      },
      ir::Prop::Method(m) => {
        let (key, computed) = self.prop_key(&m.key)?;
        let f = self.function(&m.function, o::FunctionType::FunctionExpression, None)?;
        o::ObjectProperty::new(
          Span::default(),
          o::PropertyKind::Init,
          key,
          o::Expression::FunctionExpression(self.bx(f)),
          true,
          false,
          computed,
          ast,
        )
      },
      ir::Prop::Getter(g) => {
        let (key, computed) = self.prop_key(&g.key)?;
        let f = self.function(&g.function, o::FunctionType::FunctionExpression, None)?;
        o::ObjectProperty::new(
          span(g.span),
          o::PropertyKind::Get,
          key,
          o::Expression::FunctionExpression(self.bx(f)),
          false,
          false,
          computed,
          ast,
        )
      },
      _ => return None,
    })
  }

  fn function(
    &self,
    f: &ir::Function,
    kind: o::FunctionType,
    id: Option<&ir::Ident>,
  ) -> O<o::Function<'a>> {
    if f.type_params.is_some() || f.return_type.is_some() || f.this_param.is_some() {
      return None;
    }
    let params = self.params(f.params.iter().map(|p| (&p.pat, &p.decorators[..])))?;
    let body = match &f.body {
      Some(b) => Some(self.bx(self.body(&b.stmts, b.span)?)),
      None => None,
    };
    Some(o::Function::new(
      span(f.span),
      kind,
      id.map(|i| self.binding_ident(i)),
      f.is_generator,
      f.is_async,
      false,
      None,
      None,
      self.bx(params),
      None,
      body,
      &self.ast,
    ))
  }

  fn params<'p>(
    &self,
    params: impl Iterator<Item = (&'p ir::Pat, &'p [ir::Decorator])>,
  ) -> O<o::FormalParameters<'a>> {
    let ast = &self.ast;
    let mut items = Vec::new();
    let mut rest = None;
    for (pat, decorators) in params {
      if !decorators.is_empty() || rest.is_some() {
        return None;
      }
      match pat {
        ir::Pat::Rest(r) => {
          let (arg, ty, _) = self.pat(&r.arg)?;
          if ty || r.type_ann.is_some() {
            return None;
          }
          rest = Some(self.bx(o::FormalParameterRest::new(
            span(r.span),
            AVec::new_in(&self.alloc),
            o::BindingRestElement::new(span(r.span), arg, ast),
            None,
            ast,
          )));
        },
        ir::Pat::Assign(a) => {
          let (left, ty, optional) = self.pat(&a.left)?;
          if ty {
            return None;
          }
          items.push(o::FormalParameter::new(
            span(a.span),
            AVec::new_in(&self.alloc),
            left,
            None,
            Some(self.bx(self.expr(&a.right)?)),
            optional,
            None,
            false,
            false,
            ast,
          ));
        },
        pat => {
          let (p, ty, optional) = self.pat(pat)?;
          if ty {
            return None;
          }
          items.push(o::FormalParameter::new(
            Span::default(),
            AVec::new_in(&self.alloc),
            p,
            None,
            None,
            optional,
            None,
            false,
            false,
            ast,
          ));
        },
      }
    }
    Some(o::FormalParameters::new(
      Span::default(),
      o::FormalParameterKind::FormalParameter,
      self.vec(items),
      rest,
      ast,
    ))
  }

  /// A pattern: (pattern, has a type annotation, optional mark).
  fn pat(&self, p: &ir::Pat) -> O<(o::BindingPattern<'a>, bool, bool)> {
    let ast = &self.ast;
    Some(match p {
      ir::Pat::Ident(i) => (
        o::BindingPattern::BindingIdentifier(self.bx(self.binding_ident(&i.id))),
        i.type_ann.is_some(),
        i.id.optional,
      ),
      ir::Pat::Array(a) => {
        let mut elems = Vec::new();
        let mut rest = None;
        for el in &a.elems {
          if rest.is_some() {
            return None;
          }
          match el {
            None => elems.push(None),
            Some(ir::Pat::Rest(r)) => {
              let (arg, ty, _) = self.pat(&r.arg)?;
              if ty || r.type_ann.is_some() {
                return None;
              }
              rest = Some(self.bx(o::BindingRestElement::new(span(r.span), arg, ast)));
            },
            Some(el) => {
              let (p, ty, opt) = self.pat(el)?;
              if ty || opt {
                return None;
              }
              elems.push(Some(p));
            },
          }
        }
        (
          o::BindingPattern::ArrayPattern(o::ArrayPattern::boxed(
            span(a.span),
            self.vec(elems),
            rest,
            ast,
          )),
          a.type_ann.is_some(),
          a.optional,
        )
      },
      ir::Pat::Object(obj) => {
        let mut props = Vec::new();
        let mut rest = None;
        for prop in &obj.props {
          if rest.is_some() {
            return None;
          }
          match prop {
            ir::ObjectPatProp::KeyValue(kv) => {
              let (key, computed) = self.prop_key(&kv.key)?;
              let (value, ty, opt) = self.pat(&kv.value)?;
              if ty || opt {
                return None;
              }
              props.push(o::BindingProperty::new(
                Span::default(),
                key,
                value,
                false,
                computed,
                ast,
              ));
            },
            ir::ObjectPatProp::Assign(a) => {
              let key = o::PropertyKey::StaticIdentifier(self.bx(o::IdentifierName::new(
                span(a.key.id.span),
                self.s(&a.key.id.sym),
                ast,
              )));
              let id = o::BindingPattern::BindingIdentifier(self.bx(self.binding_ident(&a.key.id)));
              let value = match &a.value {
                Some(v) => o::BindingPattern::AssignmentPattern(o::AssignmentPattern::boxed(
                  span(a.span),
                  id,
                  self.expr(v)?,
                  ast,
                )),
                None => id,
              };
              props.push(o::BindingProperty::new(
                span(a.span),
                key,
                value,
                true,
                false,
                ast,
              ));
            },
            ir::ObjectPatProp::Rest(r) => {
              let (arg, ty, _) = self.pat(&r.arg)?;
              if ty || r.type_ann.is_some() {
                return None;
              }
              rest = Some(self.bx(o::BindingRestElement::new(span(r.span), arg, ast)));
            },
          }
        }
        (
          o::BindingPattern::ObjectPattern(o::ObjectPattern::boxed(
            span(obj.span),
            self.vec(props),
            rest,
            ast,
          )),
          obj.type_ann.is_some(),
          obj.optional,
        )
      },
      ir::Pat::Assign(a) => {
        let (left, ty, opt) = self.pat(&a.left)?;
        if ty || opt {
          return None;
        }
        (
          o::BindingPattern::AssignmentPattern(o::AssignmentPattern::boxed(
            span(a.span),
            left,
            self.expr(&a.right)?,
            ast,
          )),
          false,
          false,
        )
      },
      _ => return None,
    })
  }

  fn simple_target(&self, e: &ir::Expr) -> O<o::SimpleAssignmentTarget<'a>> {
    Some(match e {
      ir::Expr::Ident(i) => {
        o::SimpleAssignmentTarget::AssignmentTargetIdentifier(self.bx(self.ident_ref(i)?))
      },
      ir::Expr::Member(m) => match self.member(m, false)? {
        o::Expression::StaticMemberExpression(m) => {
          o::SimpleAssignmentTarget::StaticMemberExpression(m)
        },
        o::Expression::ComputedMemberExpression(m) => {
          o::SimpleAssignmentTarget::ComputedMemberExpression(m)
        },
        _ => return None,
      },
      _ => return None,
    })
  }

  fn assign_target(&self, t: &ir::AssignTarget) -> O<o::AssignmentTarget<'a>> {
    Some(match t {
      ir::AssignTarget::Simple(ir::SimpleAssignTarget::Ident(i)) => {
        if i.type_ann.is_some() {
          return None;
        }
        o::AssignmentTarget::AssignmentTargetIdentifier(self.bx(self.ident_ref(&i.id)?))
      },
      ir::AssignTarget::Simple(ir::SimpleAssignTarget::Member(m)) => match self.member(m, false)? {
        o::Expression::StaticMemberExpression(m) => o::AssignmentTarget::StaticMemberExpression(m),
        o::Expression::ComputedMemberExpression(m) => {
          o::AssignmentTarget::ComputedMemberExpression(m)
        },
        _ => return None,
      },
      _ => return None,
    })
  }

  fn body(&self, stmts: &[ir::Stmt], s: swc_core::common::Span) -> O<o::FunctionBody<'a>> {
    let stmts = self.all(stmts, |r, s| r.stmt(s))?;
    Some(o::FunctionBody::new(
      span(s),
      AVec::new_in(&self.alloc),
      self.vec(stmts),
      &self.ast,
    ))
  }

  fn stmt(&self, s: &ir::Stmt) -> O<o::Statement<'a>> {
    let ast = &self.ast;
    use o::Statement as S;
    Some(match s {
      ir::Stmt::Expr(e) => S::ExpressionStatement(o::ExpressionStatement::boxed(
        span(e.span),
        self.expr(&e.expr)?,
        ast,
      )),
      ir::Stmt::Return(r) => S::ReturnStatement(o::ReturnStatement::boxed(
        span(r.span),
        match &r.arg {
          Some(a) => Some(self.expr(a)?),
          None => None,
        },
        ast,
      )),
      ir::Stmt::Block(b) => S::BlockStatement(o::BlockStatement::boxed(
        span(b.span),
        self.vec(self.all(&b.stmts, |r, s| r.stmt(s))?),
        ast,
      )),
      ir::Stmt::If(i) => S::IfStatement(o::IfStatement::boxed(
        span(i.span),
        self.expr(&i.test)?,
        self.stmt(&i.cons)?,
        match &i.alt {
          Some(a) => Some(self.stmt(a)?),
          None => None,
        },
        ast,
      )),
      ir::Stmt::Decl(d) => self.decl(d)?,
      _ => return None,
    })
  }

  fn decl(&self, d: &ir::Decl) -> O<o::Statement<'a>> {
    let ast = &self.ast;
    Some(match d {
      ir::Decl::Var(v) => o::Statement::VariableDeclaration(self.bx(self.var_decl(v)?)),
      ir::Decl::Fn(f) => {
        if f.declare {
          return None;
        }
        o::Statement::FunctionDeclaration(self.bx(self.function(
          &f.function,
          o::FunctionType::FunctionDeclaration,
          Some(&f.ident),
        )?))
      },
      _ => {
        let _ = ast;
        return None;
      },
    })
  }

  fn var_decl(&self, v: &ir::VarDecl) -> O<o::VariableDeclaration<'a>> {
    let ast = &self.ast;
    if v.declare {
      return None;
    }
    let mut decls = Vec::new();
    for d in &v.decls {
      let (id, ty, opt) = self.pat(&d.name)?;
      if ty || opt {
        return None;
      }
      decls.push(o::VariableDeclarator::new(
        span(d.span),
        id,
        None,
        match &d.init {
          Some(i) => Some(self.expr(i)?),
          None => None,
        },
        d.definite,
        ast,
      ));
    }
    Some(o::VariableDeclaration::new(
      span(v.span),
      match v.kind {
        ir::VarDeclKind::Var => o::VariableDeclarationKind::Var,
        ir::VarDeclKind::Let => o::VariableDeclarationKind::Let,
        ir::VarDeclKind::Const => o::VariableDeclarationKind::Const,
      },
      self.vec(decls),
      false,
      ast,
    ))
  }

  fn module_export_name(&self, n: &ir::ModuleExportName) -> O<o::ModuleExportName<'a>> {
    Some(match n {
      ir::ModuleExportName::Ident(i) => o::ModuleExportName::IdentifierName(
        o::IdentifierName::new(span(i.span), self.s(&i.sym), &self.ast),
      ),
      ir::ModuleExportName::Str(s) => o::ModuleExportName::StringLiteral(self.str_lit(s)?),
    })
  }

  fn module_decl(&self, d: &ir::ModuleDecl) -> O<o::Statement<'a>> {
    let ast = &self.ast;
    Some(match d {
      ir::ModuleDecl::Import(i) => {
        if i.type_only || i.with.is_some() || i.phase != ir::ImportPhase::Evaluation {
          return None;
        }
        let mut specifiers = Vec::new();
        for s in &i.specifiers {
          specifiers.push(match s {
            ir::ImportSpecifier::Named(n) => {
              if n.is_type_only {
                return None;
              }
              let local = self.binding_ident(&n.local);
              // The IR has no `imported` for `{ a }`: same name, same span.
              let imported = match &n.imported {
                Some(imported) => self.module_export_name(imported)?,
                None => o::ModuleExportName::IdentifierName(o::IdentifierName::new(
                  span(n.local.span),
                  self.s(&n.local.sym),
                  ast,
                )),
              };
              o::ImportDeclarationSpecifier::ImportSpecifier(o::ImportSpecifier::boxed(
                span(n.span),
                imported,
                local,
                o::ImportOrExportKind::Value,
                ast,
              ))
            },
            ir::ImportSpecifier::Default(d) => {
              o::ImportDeclarationSpecifier::ImportDefaultSpecifier(
                o::ImportDefaultSpecifier::boxed(span(d.span), self.binding_ident(&d.local), ast),
              )
            },
            ir::ImportSpecifier::Namespace(n) => {
              o::ImportDeclarationSpecifier::ImportNamespaceSpecifier(
                o::ImportNamespaceSpecifier::boxed(span(n.span), self.binding_ident(&n.local), ast),
              )
            },
          });
        }
        o::Statement::ImportDeclaration(o::ImportDeclaration::boxed(
          span(i.span),
          Some(self.vec(specifiers)),
          self.str_lit(&i.src)?,
          None,
          None,
          o::ImportOrExportKind::Value,
          ast,
        ))
      },
      ir::ModuleDecl::ExportDecl(e) => {
        let decl = self.decl(&e.decl)?;
        o::Statement::ExportDeclaration(o::ExportDeclaration::boxed(
          span(e.span),
          decl.into_declaration(),
          ast,
        ))
      },
      ir::ModuleDecl::ExportDefaultExpr(e) => {
        o::Statement::ExportDefaultDeclaration(o::ExportDefaultDeclaration::boxed(
          span(e.span),
          o::ExportDefaultDeclarationKind::from(self.expr(&e.expr)?),
          ast,
        ))
      },
      ir::ModuleDecl::ExportNamed(n) => {
        if n.type_only || n.with.is_some() {
          return None;
        }
        let mut specifiers = Vec::new();
        for s in &n.specifiers {
          let ir::ExportSpecifier::Named(s) = s else {
            return None;
          };
          if s.is_type_only {
            return None;
          }
          let local = self.module_export_name(&s.orig)?;
          let exported = match &s.exported {
            Some(e) => self.module_export_name(e)?,
            None => self.module_export_name(&s.orig)?,
          };
          specifiers.push(o::ExportSpecifier::new(
            span(s.span),
            local,
            exported,
            o::ImportOrExportKind::Value,
            ast,
          ));
        }
        match &n.src {
          Some(src) => o::Statement::ExportFromDeclaration(o::ExportFromDeclaration::boxed(
            span(n.span),
            self.vec(specifiers),
            self.str_lit(src)?,
            o::ImportOrExportKind::Value,
            None,
            ast,
          )),
          None => o::Statement::ExportNamedDeclaration(o::ExportNamedDeclaration::boxed(
            span(n.span),
            self.vec(specifiers),
            o::ImportOrExportKind::Value,
            ast,
          )),
        }
      },
      _ => return None,
    })
  }

  fn jsx_attr(&self, a: &ir::JSXAttrOrSpread) -> O<o::JSXAttributeItem<'a>> {
    let ast = &self.ast;
    Some(match a {
      ir::JSXAttrOrSpread::SpreadElement(s) => o::JSXAttributeItem::SpreadAttribute(
        o::JSXSpreadAttribute::boxed(span(s.dot3_token), self.expr(&s.expr)?, ast),
      ),
      ir::JSXAttrOrSpread::JSXAttr(a) => {
        let name = match &a.name {
          ir::JSXAttrName::Ident(i) => o::JSXAttributeName::Identifier(
            self.bx(o::JSXIdentifier::new(span(i.span), self.s(&i.sym), ast)),
          ),
          _ => return None,
        };
        let value = match &a.value {
          None => None,
          Some(ir::JSXAttrValue::Str(s)) => Some(o::JSXAttributeValue::StringLiteral(
            self.bx(self.str_lit(s)?),
          )),
          Some(ir::JSXAttrValue::JSXExprContainer(c)) => Some(
            o::JSXAttributeValue::ExpressionContainer(self.bx(self.jsx_container(c)?)),
          ),
          Some(ir::JSXAttrValue::JSXElement(e)) => {
            Some(o::JSXAttributeValue::Element(self.bx(self.jsx_element(e)?)))
          },
          _ => return None,
        };
        o::JSXAttributeItem::Attribute(o::JSXAttribute::boxed(span(a.span), name, value, ast))
      },
    })
  }

  fn jsx_container(&self, c: &ir::JSXExprContainer) -> O<o::JSXExpressionContainer<'a>> {
    let expr = match &c.expr {
      ir::JSXExpr::Expr(e) => o::JSXExpression::from(self.expr(e)?),
      ir::JSXExpr::JSXEmptyExpr(e) => o::JSXExpression::EmptyExpression(
        self.bx(o::JSXEmptyExpression::new(span(e.span), &self.ast)),
      ),
    };
    Some(o::JSXExpressionContainer::new(
      span(c.span),
      expr,
      &self.ast,
    ))
  }

  fn jsx_name(&self, n: &ir::JSXElementName) -> O<o::JSXElementName<'a>> {
    Some(match n {
      ir::JSXElementName::Ident(i) => {
        let first = i.sym.chars().next()?;
        if first.is_ascii_lowercase() || i.sym.contains('-') {
          o::JSXElementName::Identifier(self.bx(o::JSXIdentifier::new(
            span(i.span),
            self.s(&i.sym),
            &self.ast,
          )))
        } else {
          o::JSXElementName::IdentifierReference(self.bx(self.ident_ref(i)?))
        }
      },
      _ => return None,
    })
  }

  fn jsx_children(&self, children: &[ir::JSXElementChild]) -> O<AVec<'a, o::JSXChild<'a>>> {
    let ast = &self.ast;
    let mut out = Vec::new();
    for c in children {
      out.push(match c {
        ir::JSXElementChild::JSXText(t) => o::JSXChild::Text(o::JSXText::boxed(
          span(t.span),
          self.s(t.value.as_str()?),
          Some(self.s(&t.raw).into()),
          ast,
        )),
        ir::JSXElementChild::JSXElement(e) => o::JSXChild::Element(self.bx(self.jsx_element(e)?)),
        ir::JSXElementChild::JSXExprContainer(c) => {
          o::JSXChild::ExpressionContainer(self.bx(self.jsx_container(c)?))
        },
        ir::JSXElementChild::JSXFragment(f) => {
          o::JSXChild::Fragment(self.bx(self.jsx_fragment(f)?))
        },
        _ => return None,
      });
    }
    Some(self.vec(out))
  }

  fn jsx_element(&self, e: &ir::JSXElement) -> O<o::JSXElement<'a>> {
    let ast = &self.ast;
    if e.opening.type_args.is_some() {
      return None;
    }
    let attrs = self.all(&e.opening.attrs, |r, a| r.jsx_attr(a))?;
    let opening = o::JSXOpeningElement::boxed(
      span(e.opening.span),
      self.jsx_name(&e.opening.name)?,
      None,
      self.vec(attrs),
      ast,
    );
    let closing = match &e.closing {
      Some(c) => Some(o::JSXClosingElement::boxed(
        span(c.span),
        self.jsx_name(&c.name)?,
        ast,
      )),
      None => None,
    };
    Some(o::JSXElement::new(
      span(e.span),
      opening,
      self.jsx_children(&e.children)?,
      closing,
      ast,
    ))
  }

  fn jsx_fragment(&self, f: &ir::JSXFragment) -> O<o::JSXFragment<'a>> {
    let ast = &self.ast;
    Some(o::JSXFragment::new(
      span(f.span),
      o::JSXOpeningFragment::new(span(f.opening.span), ast),
      self.jsx_children(&f.children)?,
      o::JSXClosingFragment::new(span(f.closing.span), ast),
      ast,
    ))
  }
}

trait SpanOf {
  fn span(&self) -> swc_core::common::Span;
}

impl SpanOf for ir::Expr {
  fn span(&self) -> swc_core::common::Span {
    swc_core::common::Spanned::span(self)
  }
}

fn unary(op: ir::UnaryOp) -> O<UnaryOperator> {
  Some(match op {
    ir::UnaryOp::Minus => UnaryOperator::UnaryNegation,
    ir::UnaryOp::Plus => UnaryOperator::UnaryPlus,
    ir::UnaryOp::Bang => UnaryOperator::LogicalNot,
    ir::UnaryOp::Tilde => UnaryOperator::BitwiseNot,
    ir::UnaryOp::TypeOf => UnaryOperator::Typeof,
    ir::UnaryOp::Void => UnaryOperator::Void,
    ir::UnaryOp::Delete => UnaryOperator::Delete,
  })
}

fn binary(op: ir::BinaryOp) -> Result<BinaryOperator, LogicalOperator> {
  use ir::BinaryOp as B;
  Ok(match op {
    B::EqEq => BinaryOperator::Equality,
    B::NotEq => BinaryOperator::Inequality,
    B::EqEqEq => BinaryOperator::StrictEquality,
    B::NotEqEq => BinaryOperator::StrictInequality,
    B::Lt => BinaryOperator::LessThan,
    B::LtEq => BinaryOperator::LessEqualThan,
    B::Gt => BinaryOperator::GreaterThan,
    B::GtEq => BinaryOperator::GreaterEqualThan,
    B::LShift => BinaryOperator::ShiftLeft,
    B::RShift => BinaryOperator::ShiftRight,
    B::ZeroFillRShift => BinaryOperator::ShiftRightZeroFill,
    B::Add => BinaryOperator::Addition,
    B::Sub => BinaryOperator::Subtraction,
    B::Mul => BinaryOperator::Multiplication,
    B::Div => BinaryOperator::Division,
    B::Mod => BinaryOperator::Remainder,
    B::BitOr => BinaryOperator::BitwiseOR,
    B::BitXor => BinaryOperator::BitwiseXOR,
    B::BitAnd => BinaryOperator::BitwiseAnd,
    B::In => BinaryOperator::In,
    B::InstanceOf => BinaryOperator::Instanceof,
    B::Exp => BinaryOperator::Exponential,
    B::LogicalOr => return Err(LogicalOperator::Or),
    B::LogicalAnd => return Err(LogicalOperator::And),
    B::NullishCoalescing => return Err(LogicalOperator::Coalesce),
  })
}

fn assign(op: ir::AssignOp) -> O<AssignmentOperator> {
  use ir::AssignOp as A;
  Some(match op {
    A::Assign => AssignmentOperator::Assign,
    A::AddAssign => AssignmentOperator::Addition,
    A::SubAssign => AssignmentOperator::Subtraction,
    A::MulAssign => AssignmentOperator::Multiplication,
    A::DivAssign => AssignmentOperator::Division,
    A::ModAssign => AssignmentOperator::Remainder,
    A::LShiftAssign => AssignmentOperator::ShiftLeft,
    A::RShiftAssign => AssignmentOperator::ShiftRight,
    A::ZeroFillRShiftAssign => AssignmentOperator::ShiftRightZeroFill,
    A::BitOrAssign => AssignmentOperator::BitwiseOR,
    A::BitXorAssign => AssignmentOperator::BitwiseXOR,
    A::BitAndAssign => AssignmentOperator::BitwiseAnd,
    A::ExpAssign => AssignmentOperator::Exponential,
    A::AndAssign => AssignmentOperator::LogicalAnd,
    A::OrAssign => AssignmentOperator::LogicalOr,
    A::NullishAssign => AssignmentOperator::LogicalNullish,
  })
}

/// JSON has no non-finite numbers (serde writes `null`): take the value from
/// `raw`, else assume `Infinity` (as `print_check` does).
fn restore_non_finite(node: &mut Value) {
  match node {
    Value::Object(map) => {
      if map.get("type").and_then(Value::as_str) == Some("NumericLiteral")
        && map.get("value").is_some_and(Value::is_null)
      {
        let value = map
          .get("raw")
          .and_then(Value::as_str)
          .and_then(|raw| raw.replace('_', "").parse::<f64>().ok())
          .unwrap_or(f64::INFINITY);
        let sentinel = if value.is_nan() {
          NAN_SENTINEL
        } else if value > 0.0 {
          INF_SENTINEL
        } else {
          NEG_INF_SENTINEL
        };
        map.insert("value".into(), serde_json::json!(sentinel));
      }
      for value in map.values_mut() {
        restore_non_finite(value);
      }
    },
    Value::Array(items) => items.iter_mut().for_each(restore_non_finite),
    _ => {},
  }
}

const INF_SENTINEL: f64 = 1.234_567_890_123e-300;
const NEG_INF_SENTINEL: f64 = -1.234_567_890_123e-300;
const NAN_SENTINEL: f64 = 2.345_678_901_234e-300;

struct RestoreNonFinite;

impl VisitMut for RestoreNonFinite {
  fn visit_mut_number(&mut self, n: &mut ir::Number) {
    if n.value == INF_SENTINEL {
      n.value = f64::INFINITY;
    } else if n.value == NEG_INF_SENTINEL {
      n.value = f64::NEG_INFINITY;
    } else if n.value == NAN_SENTINEL {
      n.value = f64::NAN;
    }
  }
}
