//! Lowering: expressions.

use oxc_ast::ast::{self, Expression as E};
use oxc_span::GetSpan;
use oxc_syntax::operator::{
  AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};
use swc_core::ecma::ast as ir;

use super::{LResult, Lowerer};
use crate::ParseError;

pub(crate) fn binary_op(op: BinaryOperator) -> ir::BinaryOp {
  use BinaryOperator as B;
  use ir::BinaryOp as O;
  match op {
    B::Equality => O::EqEq,
    B::Inequality => O::NotEq,
    B::StrictEquality => O::EqEqEq,
    B::StrictInequality => O::NotEqEq,
    B::LessThan => O::Lt,
    B::LessEqualThan => O::LtEq,
    B::GreaterThan => O::Gt,
    B::GreaterEqualThan => O::GtEq,
    B::Addition => O::Add,
    B::Subtraction => O::Sub,
    B::Multiplication => O::Mul,
    B::Division => O::Div,
    B::Remainder => O::Mod,
    B::Exponential => O::Exp,
    B::ShiftLeft => O::LShift,
    B::ShiftRight => O::RShift,
    B::ShiftRightZeroFill => O::ZeroFillRShift,
    B::BitwiseOR => O::BitOr,
    B::BitwiseXOR => O::BitXor,
    B::BitwiseAnd => O::BitAnd,
    B::In => O::In,
    B::Instanceof => O::InstanceOf,
  }
}

fn logical_op(op: LogicalOperator) -> ir::BinaryOp {
  match op {
    LogicalOperator::Or => ir::BinaryOp::LogicalOr,
    LogicalOperator::And => ir::BinaryOp::LogicalAnd,
    LogicalOperator::Coalesce => ir::BinaryOp::NullishCoalescing,
  }
}

fn assign_op(op: AssignmentOperator) -> ir::AssignOp {
  use AssignmentOperator as A;
  use ir::AssignOp as O;
  match op {
    A::Assign => O::Assign,
    A::Addition => O::AddAssign,
    A::Subtraction => O::SubAssign,
    A::Multiplication => O::MulAssign,
    A::Division => O::DivAssign,
    A::Remainder => O::ModAssign,
    A::Exponential => O::ExpAssign,
    A::ShiftLeft => O::LShiftAssign,
    A::ShiftRight => O::RShiftAssign,
    A::ShiftRightZeroFill => O::ZeroFillRShiftAssign,
    A::BitwiseOR => O::BitOrAssign,
    A::BitwiseXOR => O::BitXorAssign,
    A::BitwiseAnd => O::BitAndAssign,
    A::LogicalOr => O::OrAssign,
    A::LogicalAnd => O::AndAssign,
    A::LogicalNullish => O::NullishAssign,
  }
}

pub(crate) fn unary_op(op: UnaryOperator) -> ir::UnaryOp {
  use UnaryOperator as U;
  use ir::UnaryOp as O;
  match op {
    U::UnaryPlus => O::Plus,
    U::UnaryNegation => O::Minus,
    U::LogicalNot => O::Bang,
    U::BitwiseNot => O::Tilde,
    U::Typeof => O::TypeOf,
    U::Void => O::Void,
    U::Delete => O::Delete,
  }
}

/// Whether an optional `?.` occurs in the object or callee spine of `expr`.
fn chain_has_optional(expr: &E<'_>) -> bool {
  match expr {
    E::CallExpression(call) => call.optional || chain_has_optional(&call.callee),
    E::TSNonNullExpression(expr) => chain_has_optional(&expr.expression),
    E::ComputedMemberExpression(_)
    | E::StaticMemberExpression(_)
    | E::PrivateFieldExpression(_) => {
      let member = expr.to_member_expression();
      member.optional() || chain_has_optional(member.object())
    },
    _ => false,
  }
}

impl Lowerer<'_> {
  pub(crate) fn lower_expr(&mut self, expr: &E<'_>) -> LResult<ir::Expr> {
    self.lower_expr_in(expr, false)
  }

  pub(crate) fn lower_box_expr(&mut self, expr: &E<'_>) -> LResult<Box<ir::Expr>> {
    Ok(Box::new(self.lower_expr(expr)?))
  }

  /// Lowers `expr`. `chain` is true for the members and calls of an optional
  /// chain, which the IR wraps in `OptChainExpr` nodes.
  fn lower_expr_in(&mut self, expr: &E<'_>, chain: bool) -> LResult<ir::Expr> {
    if self.flow.is_some() {
      let span = expr.span();
      if self.flow_has_cast(span) {
        // Claim the casts first: a child with the same span stays bare.
        let mut placeholder = std::mem::take(&mut self.flow_casts_done);
        let flow = self.flow.unwrap();
        placeholder.resize(flow.facts.casts.len(), false);
        let (start, end) = (
          self.original_offset(span.start),
          self.original_offset(span.end),
        );
        let mut claimed = Vec::new();
        for (index, cast) in flow.facts.casts.iter().enumerate() {
          if (cast.start, cast.end) == (start, end) && !placeholder[index] {
            placeholder[index] = true;
            claimed.push(index);
          }
        }
        self.flow_casts_done = placeholder;
        let lowered = self.lower_expr_in_plain(expr, chain)?;
        // Release the claims and wrap.
        for index in &claimed {
          self.flow_casts_done[*index] = false;
        }
        return Ok(self.flow_casts(span, lowered));
      }
    }
    self.lower_expr_in_plain(expr, chain)
  }

  fn lower_expr_in_plain(&mut self, expr: &E<'_>, chain: bool) -> LResult<ir::Expr> {
    Ok(match expr {
      E::BooleanLiteral(lit) => ir::Expr::Lit(ir::Lit::Bool(self.lower_bool(lit))),
      E::NullLiteral(lit) => ir::Expr::Lit(ir::Lit::Null(ir::Null {
        span: self.span(lit.span),
      })),
      E::NumericLiteral(lit) => ir::Expr::Lit(ir::Lit::Num(self.lower_number(lit))),
      E::BigIntLiteral(lit) => ir::Expr::Lit(ir::Lit::BigInt(self.lower_bigint(lit)?)),
      E::RegExpLiteral(lit) => ir::Expr::Lit(ir::Lit::Regex(self.lower_regex(lit))),
      E::StringLiteral(lit) => ir::Expr::Lit(ir::Lit::Str(self.lower_str(lit))),
      E::TemplateLiteral(tpl) => ir::Expr::Tpl(self.lower_tpl(tpl)?),
      E::Identifier(id) => ir::Expr::Ident(self.ident_ref(id)),
      E::Super(sup) => return Err(self.unsupported("`super` outside a member or call", sup.span)),
      E::ArrayExpression(array) => {
        let lowered = self.lower_array(array)?;
        self.flow_match(array.span, lowered)
      },
      E::ArrowFunctionExpression(arrow) => ir::Expr::Arrow(self.lower_arrow(arrow)?),
      E::AssignmentExpression(assign) => ir::Expr::Assign(ir::AssignExpr {
        span: self.span(assign.span),
        op: assign_op(assign.operator),
        left: self.lower_assign_target(&assign.left)?,
        right: self.lower_box_expr(&assign.right)?,
      }),
      E::AwaitExpression(await_expr) => ir::Expr::Await(ir::AwaitExpr {
        span: self.span(await_expr.span),
        arg: self.lower_box_expr(&await_expr.argument)?,
      }),
      E::BinaryExpression(bin)
        if self.flow_guard
          && bin.operator == BinaryOperator::GreaterThan
          && matches!(bin.right, E::ParenthesizedExpression(_))
          && matches!(&bin.left, E::BinaryExpression(left) if left.operator == BinaryOperator::LessThan) =>
      {
        return Err(ParseError {
          message: "Flow type arguments read as comparisons in JavaScript".into(),
          start: bin.span.start as usize,
          end: bin.span.end as usize,
        });
      },
      E::BinaryExpression(bin) => ir::Expr::Bin(ir::BinExpr {
        span: self.span(bin.span),
        op: binary_op(bin.operator),
        left: self.lower_box_expr(&bin.left)?,
        right: self.lower_box_expr(&bin.right)?,
      }),
      E::LogicalExpression(bin) => ir::Expr::Bin(ir::BinExpr {
        span: self.span(bin.span),
        op: logical_op(bin.operator),
        left: self.lower_box_expr(&bin.left)?,
        right: self.lower_box_expr(&bin.right)?,
      }),
      E::PrivateInExpression(expr) => ir::Expr::Bin(ir::BinExpr {
        span: self.span(expr.span),
        op: ir::BinaryOp::In,
        left: Box::new(ir::Expr::PrivateName(self.private_name(&expr.left))),
        right: self.lower_box_expr(&expr.right)?,
      }),
      E::CallExpression(call) => self.lower_call(call, chain)?,
      E::ChainExpression(chain_expr) => self.lower_chain_element(&chain_expr.expression)?,
      E::ClassExpression(class) => ir::Expr::Class(ir::ClassExpr {
        ident: class.id.as_ref().map(|id| self.ident_binding(id)),
        class: Box::new(self.lower_class(class)?),
      }),
      E::ConditionalExpression(cond) => ir::Expr::Cond(ir::CondExpr {
        span: self.span(cond.span),
        test: self.lower_box_expr(&cond.test)?,
        cons: self.lower_box_expr(&cond.consequent)?,
        alt: self.lower_box_expr(&cond.alternate)?,
      }),
      E::FunctionExpression(func) => ir::Expr::Fn(ir::FnExpr {
        ident: func.id.as_ref().map(|id| self.ident_binding(id)),
        function: Box::new(self.lower_function(func)?),
      }),
      E::ImportExpression(import) => self.lower_import_call(import)?,
      E::NewExpression(new) => self.lower_new(new)?,
      E::ObjectExpression(object) => ir::Expr::Object(self.lower_object(object)?),
      E::ParenthesizedExpression(paren) => ir::Expr::Paren(ir::ParenExpr {
        span: self.span(paren.span),
        expr: self.lower_box_expr(&paren.expression)?,
      }),
      E::SequenceExpression(seq) => {
        let mut exprs = Vec::with_capacity(seq.expressions.len());
        for expr in &seq.expressions {
          exprs.push(self.lower_box_expr(expr)?);
        }
        ir::Expr::Seq(ir::SeqExpr {
          span: self.span(seq.span),
          exprs,
        })
      },
      E::TaggedTemplateExpression(tagged) => ir::Expr::TaggedTpl(ir::TaggedTpl {
        span: self.span(tagged.span),
        ctxt: self.ctxt(),
        tag: self.lower_box_expr(&tagged.tag)?,
        type_params: match self.lower_type_args_opt(tagged.type_arguments.as_deref())? {
          Some(args) => Some(args),
          None => self.flow_type_args_after(tagged.tag.span().end),
        },
        tpl: Box::new(self.lower_tpl(&tagged.quasi)?),
      }),
      E::ThisExpression(this) => ir::Expr::This(ir::ThisExpr {
        span: self.span(this.span),
      }),
      E::UnaryExpression(unary) => ir::Expr::Unary(ir::UnaryExpr {
        span: self.span(unary.span),
        op: unary_op(unary.operator),
        arg: self.lower_box_expr(&unary.argument)?,
      }),
      E::UpdateExpression(update) => ir::Expr::Update(ir::UpdateExpr {
        span: self.span(update.span),
        op: match update.operator {
          UpdateOperator::Increment => ir::UpdateOp::PlusPlus,
          UpdateOperator::Decrement => ir::UpdateOp::MinusMinus,
        },
        prefix: update.prefix,
        arg: Box::new(self.lower_simple_target_expr(&update.argument, update.span)?),
      }),
      E::YieldExpression(yield_expr) => ir::Expr::Yield(ir::YieldExpr {
        span: self.span(yield_expr.span),
        arg: match &yield_expr.argument {
          Some(arg) => Some(self.lower_box_expr(arg)?),
          None => None,
        },
        delegate: yield_expr.delegate,
      }),
      E::ImportMeta(meta) => ir::Expr::MetaProp(ir::MetaPropExpr {
        span: self.span(meta.span),
        kind: ir::MetaPropKind::ImportMeta,
      }),
      E::NewTarget(meta) => ir::Expr::MetaProp(ir::MetaPropExpr {
        span: self.span(meta.span),
        kind: ir::MetaPropKind::NewTarget,
      }),
      E::JSXElement(element) => ir::Expr::JSXElement(Box::new(self.lower_jsx_element(element)?)),
      E::JSXFragment(fragment) => ir::Expr::JSXFragment(self.lower_jsx_fragment(fragment)?),
      E::TSAsExpression(expr) => self.lower_ts_as(expr)?,
      E::TSSatisfiesExpression(expr) => ir::Expr::TsSatisfies(self.lower_ts_satisfies(expr)?),
      E::TSTypeAssertion(expr) => self.lower_ts_type_assertion(expr)?,
      E::TSNonNullExpression(expr) => ir::Expr::TsNonNull(ir::TsNonNullExpr {
        span: self.span(expr.span),
        expr: Box::new(self.lower_expr_in(&expr.expression, chain)?),
      }),
      E::TSInstantiationExpression(expr) => {
        ir::Expr::TsInstantiation(self.lower_ts_instantiation(expr)?)
      },
      E::V8IntrinsicExpression(expr) => {
        return Err(self.unsupported("V8 intrinsic", expr.span));
      },
      E::ComputedMemberExpression(_)
      | E::StaticMemberExpression(_)
      | E::PrivateFieldExpression(_) => self.lower_member(expr.to_member_expression(), chain)?,
    })
  }

  fn lower_chain_element(&mut self, element: &ast::ChainElement<'_>) -> LResult<ir::Expr> {
    match element {
      ast::ChainElement::CallExpression(call) => self.lower_call(call, true),
      ast::ChainElement::TSNonNullExpression(expr) => Ok(ir::Expr::TsNonNull(ir::TsNonNullExpr {
        span: self.span(expr.span),
        expr: Box::new(self.lower_expr_in(&expr.expression, true)?),
      })),
      ast::ChainElement::ComputedMemberExpression(_)
      | ast::ChainElement::StaticMemberExpression(_)
      | ast::ChainElement::PrivateFieldExpression(_) => {
        self.lower_member(element.to_member_expression(), true)
      },
    }
  }

  pub(crate) fn private_name(&self, id: &ast::PrivateIdentifier<'_>) -> ir::PrivateName {
    ir::PrivateName {
      span: self.span_exact(id.span),
      name: self.atom(id.name.as_str()),
    }
  }

  /// `[` ... `]` around a computed key or member property `expr`, given the
  /// end of the enclosing node (the `]`).
  fn computed_prop(
    &mut self,
    expr: &E<'_>,
    open_from: u32,
    close_end: u32,
  ) -> LResult<ir::ComputedPropName> {
    // Skip the `?.` of `a?.[b]`.
    let open_from = match self.token_after(open_from) {
      Some(token) if self.token_text(token) == "?." => token.end(),
      _ => open_from,
    };
    let open = self.expect_token_after(open_from, "[", expr.span())?;
    Ok(ir::ComputedPropName {
      span: self.span_of(open.start, close_end),
      expr: self.lower_box_expr(expr)?,
    })
  }

  fn lower_member(&mut self, member: &ast::MemberExpression<'_>, chain: bool) -> LResult<ir::Expr> {
    // Members before the first `?.` of a chain are plain members in the IR.
    let chain = chain && (member.optional() || chain_has_optional(member.object()));
    let span = member.span();
    let object = member.object();
    let optional = member.optional();
    if let E::Super(sup) = object {
      let prop = match member {
        ast::MemberExpression::StaticMemberExpression(m) => {
          ir::SuperProp::Ident(self.ident_name(&m.property))
        },
        ast::MemberExpression::ComputedMemberExpression(m) => {
          ir::SuperProp::Computed(self.computed_prop(&m.expression, sup.span.end, span.end)?)
        },
        ast::MemberExpression::PrivateFieldExpression(m) => {
          return Err(self.unsupported("private name on `super`", m.span));
        },
      };
      return Ok(ir::Expr::SuperProp(ir::SuperPropExpr {
        span: self.span(span),
        obj: ir::Super {
          span: self.span(sup.span),
        },
        prop,
      }));
    }
    let obj = Box::new(self.lower_expr_in(object, chain)?);
    let prop = match member {
      ast::MemberExpression::StaticMemberExpression(m) => {
        ir::MemberProp::Ident(self.ident_name(&m.property))
      },
      ast::MemberExpression::ComputedMemberExpression(m) => {
        ir::MemberProp::Computed(self.computed_prop(&m.expression, object.span().end, span.end)?)
      },
      ast::MemberExpression::PrivateFieldExpression(m) => {
        ir::MemberProp::PrivateName(self.private_name(&m.field))
      },
    };
    let member_expr = ir::MemberExpr {
      span: self.span(span),
      obj,
      prop,
    };
    if chain {
      Ok(ir::Expr::OptChain(ir::OptChainExpr {
        span: self.span(span),
        optional,
        base: Box::new(ir::OptChainBase::Member(member_expr)),
      }))
    } else {
      Ok(ir::Expr::Member(member_expr))
    }
  }

  pub(crate) fn lower_args(
    &mut self,
    args: &[ast::Argument<'_>],
  ) -> LResult<Vec<ir::ExprOrSpread>> {
    let mut out = Vec::with_capacity(args.len());
    for arg in args {
      out.push(match arg {
        ast::Argument::SpreadElement(spread) => ir::ExprOrSpread {
          spread: Some(self.span_of(spread.span.start, spread.span.start + 3)),
          expr: self.lower_box_expr(&spread.argument)?,
        },
        _ => ir::ExprOrSpread {
          spread: None,
          expr: self.lower_box_expr(arg.to_expression())?,
        },
      });
    }
    Ok(out)
  }

  fn lower_call(&mut self, call: &ast::CallExpression<'_>, chain: bool) -> LResult<ir::Expr> {
    let chain = chain && (call.optional || chain_has_optional(&call.callee));
    let mut type_args = self.lower_type_args_opt(call.type_arguments.as_deref())?;
    if type_args.is_none() {
      type_args = self.flow_type_args_after(call.callee.span().end);
    }
    if chain {
      let callee = Box::new(self.lower_expr_in(&call.callee, true)?);
      let args = self.lower_args(&call.arguments)?;
      return Ok(ir::Expr::OptChain(ir::OptChainExpr {
        span: self.span(call.span),
        optional: call.optional,
        base: Box::new(ir::OptChainBase::Call(ir::OptCall {
          span: self.span(call.span),
          ctxt: self.ctxt(),
          callee,
          args,
          type_args,
        })),
      }));
    }
    let callee = match &call.callee {
      E::Super(sup) => ir::Callee::Super(ir::Super {
        span: self.span(sup.span),
      }),
      callee => ir::Callee::Expr(self.lower_box_expr(callee)?),
    };
    let args = self.lower_args(&call.arguments)?;
    Ok(ir::Expr::Call(ir::CallExpr {
      span: self.span(call.span),
      ctxt: self.ctxt(),
      callee,
      args,
      type_args,
    }))
  }

  fn lower_import_call(&mut self, import: &ast::ImportExpression<'_>) -> LResult<ir::Expr> {
    let keyword = self.expect_token_after(import.span.start, "import", import.span)?;
    let (phase, callee_end) = match import.phase {
      None => (ir::ImportPhase::Evaluation, keyword.end),
      Some(phase) => {
        let name = match phase {
          ast::ImportPhase::Source => "source",
          ast::ImportPhase::Defer => "defer",
        };
        let word = self
          .find_token(keyword.end, import.span.end, name)
          .ok_or_else(|| self.unsupported("import phase", import.span))?;
        (
          match phase {
            ast::ImportPhase::Source => ir::ImportPhase::Source,
            ast::ImportPhase::Defer => ir::ImportPhase::Defer,
          },
          word.end,
        )
      },
    };
    let mut args = vec![ir::ExprOrSpread {
      spread: None,
      expr: self.lower_box_expr(&import.source)?,
    }];
    if let Some(options) = &import.options {
      args.push(ir::ExprOrSpread {
        spread: None,
        expr: self.lower_box_expr(options)?,
      });
    }
    Ok(ir::Expr::Call(ir::CallExpr {
      span: self.span(import.span),
      ctxt: self.ctxt(),
      callee: ir::Callee::Import(ir::Import {
        span: self.span_of(keyword.start, callee_end),
        phase,
      }),
      args,
      type_args: None,
    }))
  }

  fn lower_new(&mut self, new: &ast::NewExpression<'_>) -> LResult<ir::Expr> {
    let callee = self.lower_box_expr(&new.callee)?;
    let mut type_args = self.lower_type_args_opt(new.type_arguments.as_deref())?;
    if type_args.is_none() {
      type_args = self.flow_type_args_after(new.callee.span().end);
    }
    let head_end = new
      .type_arguments
      .as_ref()
      .map_or(new.callee.span().end, |t| t.span.end);
    // `new A` has no argument list; `new A()` has an empty one.
    let args = if new.arguments.is_empty() && new.span.end <= head_end {
      None
    } else {
      Some(self.lower_args(&new.arguments)?)
    };
    let mut span = self.span(new.span);
    // `new C<T>` without arguments: SWC spans it over the (blanked) type
    // arguments.
    if args.is_none()
      && let Some(type_args) = &type_args
    {
      span.hi = span.hi.max(type_args.span.hi);
    }
    Ok(ir::Expr::New(ir::NewExpr {
      span,
      ctxt: self.ctxt(),
      callee,
      args,
      type_args,
    }))
  }

  fn lower_array(&mut self, array: &ast::ArrayExpression<'_>) -> LResult<ir::Expr> {
    let mut elems = Vec::with_capacity(array.elements.len());
    for element in &array.elements {
      elems.push(match element {
        ast::ArrayExpressionElement::Elision(_) => None,
        ast::ArrayExpressionElement::SpreadElement(spread) => Some(ir::ExprOrSpread {
          spread: Some(self.span_of(spread.span.start, spread.span.start + 3)),
          expr: self.lower_box_expr(&spread.argument)?,
        }),
        _ => Some(ir::ExprOrSpread {
          spread: None,
          expr: self.lower_box_expr(element.to_expression())?,
        }),
      });
    }
    Ok(ir::Expr::Array(ir::ArrayLit {
      span: self.span(array.span),
      elems,
    }))
  }

  pub(crate) fn lower_object(
    &mut self,
    object: &ast::ObjectExpression<'_>,
  ) -> LResult<ir::ObjectLit> {
    let mut props = Vec::with_capacity(object.properties.len());
    for prop in &object.properties {
      props.push(match prop {
        ast::ObjectPropertyKind::SpreadProperty(spread) => {
          ir::PropOrSpread::Spread(ir::SpreadElement {
            dot3_token: self.span_of(spread.span.start, spread.span.start + 3),
            expr: self.lower_box_expr(&spread.argument)?,
          })
        },
        ast::ObjectPropertyKind::ObjectProperty(prop) => {
          ir::PropOrSpread::Prop(Box::new(self.lower_object_property(prop)?))
        },
      });
    }
    Ok(ir::ObjectLit {
      span: self.span(object.span),
      props,
    })
  }

  fn lower_object_property(&mut self, prop: &ast::ObjectProperty<'_>) -> LResult<ir::Prop> {
    if prop.shorthand {
      return match &prop.value {
        E::Identifier(id) => Ok(ir::Prop::Shorthand(self.ident_ref(id))),
        other => Err(self.unsupported("shorthand property", other.span())),
      };
    }
    let key = self.lower_prop_key(&prop.key, prop.computed)?;
    match prop.kind {
      ast::PropertyKind::Init if prop.method => {
        let E::FunctionExpression(func) = &prop.value else {
          return Err(self.unsupported("method", prop.span));
        };
        Ok(ir::Prop::Method(ir::MethodProp {
          key,
          function: Box::new(self.lower_method_function(func, prop.span)?),
        }))
      },
      ast::PropertyKind::Init => Ok(ir::Prop::KeyValue(ir::KeyValueProp {
        key,
        value: self.lower_box_expr(&prop.value)?,
      })),
      ast::PropertyKind::Get | ast::PropertyKind::Set => {
        let E::FunctionExpression(func) = &prop.value else {
          return Err(self.unsupported("accessor", prop.span));
        };
        let function = Box::new(self.lower_method_function(func, prop.span)?);
        let span = self.span(prop.span);
        Ok(if prop.kind == ast::PropertyKind::Get {
          ir::Prop::Getter(ir::GetterProp {
            span,
            key,
            function,
          })
        } else {
          ir::Prop::Setter(ir::SetterProp {
            span,
            key,
            function,
          })
        })
      },
    }
  }

  /// A property key as the IR's `PropName`.
  pub(crate) fn lower_prop_key(
    &mut self,
    key: &ast::PropertyKey<'_>,
    computed: bool,
  ) -> LResult<ir::PropName> {
    if computed {
      let expr = key
        .as_expression()
        .ok_or_else(|| self.unsupported("computed key", key.span()))?;
      let span = expr.span();
      let open = self.expect_token_before(span.start, "[", span)?;
      let close = self.expect_token_after(span.end, "]", span)?;
      return Ok(ir::PropName::Computed(ir::ComputedPropName {
        span: self.span_of(open.start, close.end),
        expr: self.lower_box_expr(expr)?,
      }));
    }
    Ok(match key {
      ast::PropertyKey::StaticIdentifier(id) => ir::PropName::Ident(self.ident_name(id)),
      ast::PropertyKey::StringLiteral(lit) => ir::PropName::Str(self.lower_str(lit)),
      ast::PropertyKey::NumericLiteral(lit) => ir::PropName::Num(self.lower_number(lit)),
      ast::PropertyKey::BigIntLiteral(lit) => ir::PropName::BigInt(self.lower_bigint(lit)?),
      other => return Err(self.unsupported("property key", other.span())),
    })
  }

  // Assignment targets.

  pub(crate) fn lower_assign_target(
    &mut self,
    target: &ast::AssignmentTarget<'_>,
  ) -> LResult<ir::AssignTarget> {
    Ok(match target {
      ast::AssignmentTarget::ArrayAssignmentTarget(array) => {
        ir::AssignTarget::Pat(ir::AssignTargetPat::Array(self.lower_array_target(array)?))
      },
      ast::AssignmentTarget::ObjectAssignmentTarget(object) => ir::AssignTarget::Pat(
        ir::AssignTargetPat::Object(self.lower_object_target(object)?),
      ),
      _ => {
        let simple = target.to_simple_assignment_target();
        let layers = self.target_parens(simple.span());
        if layers.is_empty() {
          ir::AssignTarget::Simple(self.lower_simple_target(simple)?)
        } else {
          let inner = self.lower_simple_target_expr_bare(simple)?;
          match self.wrap_parens(inner, &layers) {
            ir::Expr::Paren(paren) => {
              ir::AssignTarget::Simple(ir::SimpleAssignTarget::Paren(paren))
            },
            _ => return Err(self.unsupported("assignment target", simple.span())),
          }
        }
      },
    })
  }

  fn lower_simple_target(
    &mut self,
    target: &ast::SimpleAssignmentTarget<'_>,
  ) -> LResult<ir::SimpleAssignTarget> {
    use ast::SimpleAssignmentTarget as S;
    Ok(match target {
      S::AssignmentTargetIdentifier(id) => ir::SimpleAssignTarget::Ident(ir::BindingIdent {
        id: self.ident_ref(id),
        type_ann: None,
      }),
      S::TSAsExpression(expr) => match self.lower_ts_as(expr)? {
        ir::Expr::TsAs(e) => ir::SimpleAssignTarget::TsAs(e),
        _ => return Err(self.unsupported("assignment target", expr.span)),
      },
      S::TSSatisfiesExpression(expr) => {
        ir::SimpleAssignTarget::TsSatisfies(self.lower_ts_satisfies(expr)?)
      },
      S::TSNonNullExpression(expr) => ir::SimpleAssignTarget::TsNonNull(ir::TsNonNullExpr {
        span: self.span(expr.span),
        expr: self.lower_box_expr(&expr.expression)?,
      }),
      S::TSTypeAssertion(expr) => match self.lower_ts_type_assertion(expr)? {
        ir::Expr::TsTypeAssertion(e) => ir::SimpleAssignTarget::TsTypeAssertion(e),
        _ => return Err(self.unsupported("assignment target", expr.span)),
      },
      S::ComputedMemberExpression(_)
      | S::StaticMemberExpression(_)
      | S::PrivateFieldExpression(_) => {
        match self.lower_member(target.to_member_expression(), false)? {
          ir::Expr::Member(m) => ir::SimpleAssignTarget::Member(m),
          ir::Expr::SuperProp(m) => ir::SimpleAssignTarget::SuperProp(m),
          _ => return Err(self.unsupported("assignment target", target.span())),
        }
      },
    })
  }

  /// A simple assignment target as an expression (update operands), with
  /// its parentheses.
  fn lower_simple_target_expr(
    &mut self,
    target: &ast::SimpleAssignmentTarget<'_>,
    _context: oxc_span::Span,
  ) -> LResult<ir::Expr> {
    let layers = self.target_parens(target.span());
    let expr = self.lower_simple_target_expr_bare(target)?;
    Ok(self.wrap_parens(expr, &layers))
  }

  fn lower_simple_target_expr_bare(
    &mut self,
    target: &ast::SimpleAssignmentTarget<'_>,
  ) -> LResult<ir::Expr> {
    Ok(match self.lower_simple_target(target)? {
      ir::SimpleAssignTarget::Ident(id) => ir::Expr::Ident(id.id),
      ir::SimpleAssignTarget::Member(e) => ir::Expr::Member(e),
      ir::SimpleAssignTarget::SuperProp(e) => ir::Expr::SuperProp(e),
      ir::SimpleAssignTarget::TsAs(e) => ir::Expr::TsAs(e),
      ir::SimpleAssignTarget::TsSatisfies(e) => ir::Expr::TsSatisfies(e),
      ir::SimpleAssignTarget::TsNonNull(e) => ir::Expr::TsNonNull(e),
      ir::SimpleAssignTarget::TsTypeAssertion(e) => ir::Expr::TsTypeAssertion(e),
      _ => return Err(self.unsupported("update operand", target.span())),
    })
  }

  /// An assignment target as a pattern (destructuring assignment, for-in/of).
  pub(crate) fn lower_target_pat(
    &mut self,
    target: &ast::AssignmentTarget<'_>,
  ) -> LResult<ir::Pat> {
    Ok(match target {
      ast::AssignmentTarget::ArrayAssignmentTarget(array) => {
        ir::Pat::Array(self.lower_array_target(array)?)
      },
      ast::AssignmentTarget::ObjectAssignmentTarget(object) => {
        ir::Pat::Object(self.lower_object_target(object)?)
      },
      ast::AssignmentTarget::AssignmentTargetIdentifier(id)
        if self.target_parens(id.span).is_empty() =>
      {
        ir::Pat::Ident(ir::BindingIdent {
          id: self.ident_ref(id),
          type_ann: None,
        })
      },
      _ => {
        let expr =
          self.lower_simple_target_expr(target.to_simple_assignment_target(), target.span())?;
        ir::Pat::Expr(Box::new(expr))
      },
    })
  }

  fn lower_target_maybe_default(
    &mut self,
    target: &ast::AssignmentTargetMaybeDefault<'_>,
  ) -> LResult<ir::Pat> {
    match target {
      ast::AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(with_default) => {
        Ok(ir::Pat::Assign(ir::AssignPat {
          span: self.span(with_default.span),
          left: Box::new(self.lower_target_pat(&with_default.binding)?),
          right: self.lower_box_expr(&with_default.init)?,
        }))
      },
      _ => self.lower_target_pat(target.to_assignment_target()),
    }
  }

  fn lower_target_rest(&mut self, rest: &ast::AssignmentTargetRest<'_>) -> LResult<ir::RestPat> {
    Ok(ir::RestPat {
      span: self.span(rest.span),
      dot3_token: self.span_of(rest.span.start, rest.span.start + 3),
      arg: Box::new(self.lower_target_pat(&rest.target)?),
      type_ann: None,
    })
  }

  /// The spans of parentheses around an assignment target, innermost
  /// first. oxc drops them; SWC keeps them as `Paren` nodes.
  fn target_parens(&self, span: oxc_span::Span) -> Vec<oxc_span::Span> {
    let mut layers = Vec::new();
    let mut current = span;
    loop {
      let before = self.token_before(current.start);
      let after = self.token_after(current.end);
      match (before, after) {
        (Some(open), Some(close))
          if self.token_text(open) == "(" && self.token_text(close) == ")" =>
        {
          current = oxc_span::Span::new(open.start(), close.end());
          layers.push(current);
        },
        _ => return layers,
      }
    }
  }

  fn wrap_parens(&self, mut expr: ir::Expr, layers: &[oxc_span::Span]) -> ir::Expr {
    for layer in layers {
      expr = ir::Expr::Paren(ir::ParenExpr {
        span: self.span(*layer),
        expr: Box::new(expr),
      });
    }
    expr
  }

  fn lower_array_target(
    &mut self,
    array: &ast::ArrayAssignmentTarget<'_>,
  ) -> LResult<ir::ArrayPat> {
    let mut elems = Vec::with_capacity(array.elements.len() + 1);
    for element in &array.elements {
      elems.push(match element {
        Some(element) => Some(self.lower_target_maybe_default(element)?),
        None => None,
      });
    }
    if let Some(rest) = &array.rest {
      // SWC spans a rest element of an array assignment like its target.
      let mut pat = self.lower_target_rest(rest)?;
      pat.span = self.span(rest.target.span());
      elems.push(Some(ir::Pat::Rest(pat)));
    }
    Ok(ir::ArrayPat {
      span: self.span(array.span),
      elems,
      optional: false,
      type_ann: None,
    })
  }

  fn lower_object_target(
    &mut self,
    object: &ast::ObjectAssignmentTarget<'_>,
  ) -> LResult<ir::ObjectPat> {
    let mut props = Vec::with_capacity(object.properties.len() + 1);
    for prop in &object.properties {
      props.push(match prop {
        ast::AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(prop) => {
          ir::ObjectPatProp::Assign(ir::AssignPatProp {
            span: self.span(prop.span),
            key: ir::BindingIdent {
              id: self.ident_ref(&prop.binding),
              type_ann: None,
            },
            value: match &prop.init {
              Some(init) => Some(self.lower_box_expr(init)?),
              None => None,
            },
          })
        },
        ast::AssignmentTargetProperty::AssignmentTargetPropertyProperty(prop) => {
          ir::ObjectPatProp::KeyValue(ir::KeyValuePatProp {
            key: self.lower_prop_key(&prop.name, prop.computed)?,
            value: Box::new(self.lower_target_maybe_default(&prop.binding)?),
          })
        },
      });
    }
    if let Some(rest) = &object.rest {
      props.push(ir::ObjectPatProp::Rest(self.lower_target_rest(rest)?));
    }
    Ok(ir::ObjectPat {
      span: self.span(object.span),
      props,
      optional: false,
      type_ann: None,
    })
  }
}
