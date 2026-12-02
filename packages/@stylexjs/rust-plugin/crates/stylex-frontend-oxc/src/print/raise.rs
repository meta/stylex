//! Raising IR to `oxc_ast` for the node kinds `oxc_codegen` prints exactly as
//! SWC does: calls, member access, `new`, binary, logical, unary, update,
//! conditional, assignment, sequence and `await` expressions, plus
//! expression, variable, `return` and `throw` statements.
//!
//! A child of another kind (a literal, an object, an arrow, ...) is printed
//! by the SWC-layout rules in `emit` first, at the indentation it will sit
//! at, and enters the oxc tree as an identifier whose name is that text.
//! `oxc_codegen` prints identifier names verbatim and never parenthesizes
//! them, so the text lands unchanged.
//!
//! SWC never adds parentheses (the IR carries them as `Paren` nodes, and
//! `Paren` is itself printed as text), while `oxc_codegen` adds them where
//! precedence requires. So a child that `oxc_codegen` would wrap in its slot
//! is also passed as text: what oxc prints is then exactly the IR's shape.

use std::cell::RefCell;

use anyhow::Result;
use oxc_allocator::Allocator;
use oxc_ast::{ast as oxc, builder::AstBuilder};
use oxc_codegen::{Codegen, CodegenOptions, CommentOptions, Context, Gen};
use oxc_span::SPAN;
use oxc_syntax::operator::{
  AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};
use oxc_syntax::precedence::Precedence;
use swc_core::ecma::ast::*;

use super::emit::{Emitter, Prec};

thread_local! {
  /// Arenas reused across prints (a print inside a print takes another).
  static ARENAS: RefCell<Vec<Allocator>> = const { RefCell::new(Vec::new()) };
}

thread_local! {
  static OXC_PRINTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many subtrees this thread printed with `oxc_codegen` so far.
pub(crate) fn oxc_prints() -> usize {
  OXC_PRINTS.with(std::cell::Cell::get)
}

fn with_arena<T>(work: impl FnOnce(&Allocator) -> T) -> T {
  OXC_PRINTS.with(|n| n.set(n.get() + 1));
  let mut arena = ARENAS.with(|a| a.borrow_mut().pop()).unwrap_or_default();
  let out = work(&arena);
  arena.reset();
  ARENAS.with(|a| a.borrow_mut().push(arena));
  out
}

fn codegen<'a>() -> Codegen<'a> {
  Codegen::new().with_options(CodegenOptions {
    comments: CommentOptions::disabled(),
    ..CodegenOptions::default()
  })
}

/// Whether `oxc_codegen` prints this expression (at the top of a print).
pub(crate) fn is_root(e: &Expr) -> bool {
  match e {
    Expr::Call(c) => {
      matches!(c.callee, Callee::Expr(_) | Callee::Super(_)) && c.type_args.is_none()
    },
    Expr::Member(m) => member_is_raised(m),
    Expr::New(n) => n.args.is_some() && n.type_args.is_none(),
    Expr::Bin(_) | Expr::Unary(_) | Expr::Cond(_) | Expr::Seq(_) | Expr::Await(_) => true,
    Expr::Update(_) | Expr::Assign(_) => true,
    _ => false,
  }
}

fn member_is_raised(m: &MemberExpr) -> bool {
  // `1..x` and `(let)[x]` print differently in oxc.
  !matches!(&*m.obj, Expr::Lit(Lit::Num(_)))
    && !matches!(&*m.obj, Expr::Ident(i) if &*i.sym == "let")
}

/// Whether `oxc_codegen` prints this statement.
pub(crate) fn is_stmt_root(s: &Stmt) -> bool {
  match s {
    Stmt::Expr(_) | Stmt::Return(_) | Stmt::Throw(_) => true,
    Stmt::Decl(Decl::Var(v)) => !v.declare,
    _ => false,
  }
}

pub(crate) fn print_expr(em: &Emitter, e: &Expr) -> Result<String> {
  with_arena(|alloc| {
    let raise = Raise {
      em,
      ast: AstBuilder::new(alloc),
      alloc,
    };
    let expr = raise.expr(e, Precedence::Lowest, false)?;
    let mut cg = codegen();
    cg.print_expression(&expr);
    Ok(cg.into_source_text())
  })
}

/// The statement without its line break.
pub(crate) fn print_stmt(em: &Emitter, s: &Stmt) -> Result<String> {
  with_arena(|alloc| {
    let raise = Raise {
      em,
      ast: AstBuilder::new(alloc),
      alloc,
    };
    let stmt = raise.stmt(s)?;
    let mut cg = codegen();
    stmt.print(&mut cg, Context::empty());
    let mut text = cg.into_source_text();
    if text.ends_with('\n') {
      text.pop();
    }
    Ok(text)
  })
}

struct Raise<'e, 'a> {
  em: &'e Emitter,
  ast: AstBuilder<'a>,
  alloc: &'a Allocator,
}

impl<'a> Raise<'_, 'a> {
  /// Text printed by the SWC-layout rules, as an identifier.
  fn text(&self, text: &str) -> oxc::Expression<'a> {
    oxc::Expression::new_identifier(SPAN, self.alloc.alloc_str(text), &self.ast)
  }

  fn hole(&self, e: &Expr) -> Result<oxc::Expression<'a>> {
    let mut sub = self.em.nested();
    sub.expr_swc(e)?;
    Ok(self.text(&sub.w.out))
  }

  fn hole_with(&self, print: impl FnOnce(&mut Emitter) -> super::emit::R) -> Result<&'a str> {
    let mut sub = self.em.nested();
    print(&mut sub)?;
    Ok(self.alloc.alloc_str(&sub.w.out))
  }

  /// `e` in a slot `oxc_codegen` prints at `slot` precedence (`forbid_call`:
  /// inside a `new` callee).
  fn expr(&self, e: &Expr, slot: Precedence, forbid_call: bool) -> Result<oxc::Expression<'a>> {
    let ast = &self.ast;
    Ok(match e {
      Expr::Ident(i) if !i.optional && !i.sym.contains("\\\0") => {
        oxc::Expression::new_identifier(SPAN, self.alloc.alloc_str(&i.sym), ast)
      },
      Expr::This(_) => oxc::Expression::new_this_expression(SPAN, ast),
      Expr::Member(m) if member_is_raised(m) => {
        let object = self.expr(&m.obj, Precedence::Postfix, forbid_call)?;
        match &m.prop {
          MemberProp::Ident(i) => {
            // `handle_invalid_unicodes`, as `Emitter::ident_like` does.
            let name = oxc::IdentifierName::new(SPAN, self.alloc.alloc_str(&unmark(&i.sym)), ast);
            oxc::Expression::new_static_member_expression(SPAN, object, name, false, ast)
          },
          MemberProp::Computed(c) => {
            let property = self.expr(&c.expr, Precedence::Lowest, false)?;
            oxc::Expression::new_computed_member_expression(SPAN, object, property, false, ast)
          },
          MemberProp::PrivateName(p) => {
            let field =
              oxc::PrivateIdentifier::new(SPAN, self.alloc.alloc_str(&unmark(&p.name)), ast);
            oxc::Expression::new_private_field_expression(SPAN, object, field, false, ast)
          },
          #[allow(unreachable_patterns)]
          _ => return self.hole(e),
        }
      },
      Expr::Call(c) if is_root(e) && slot < Precedence::New && !forbid_call => {
        let callee = match &c.callee {
          Callee::Expr(callee) => {
            self.expr_prec(callee, Precedence::Postfix, false, Prec::Postfix)?
          },
          Callee::Super(_) => oxc::Expression::new_super(SPAN, ast),
          _ => return self.hole(e),
        };
        let args = self.args(&c.args)?;
        oxc::Expression::new_call_expression(SPAN, callee, None, args, false, ast)
      },
      // A `new` without an argument list prints `()` as a callee or member
      // object, as SWC does: `new F.x` would read `F.x` as the constructor.
      Expr::New(n)
        if n.type_args.is_none()
          && (n.args.is_some() || slot >= Precedence::Postfix)
          && slot < Precedence::Call =>
      {
        let callee = self.expr_prec(&n.callee, Precedence::New, true, Prec::Postfix)?;
        let args = self.args(n.args.as_deref().unwrap_or_default())?;
        oxc::Expression::new_new_expression(SPAN, callee, None, args, ast)
      },
      Expr::Bin(b) => {
        let prec = binary_precedence(b.op);
        // Raising recurses down a left-nested chain; SWC's emitter (and the
        // layout rules) walk it in a loop. Long chains (`"a" + "b" + ...`)
        // print with the layout rules, whose operands still come back here.
        if slot >= prec || left_chain_exceeds(b, 256) {
          return self.hole(e);
        }
        let exp = b.op == BinaryOp::Exp;
        let mut left_slot = if exp { prec } else { lower(prec) };
        let mut right_slot = if exp { lower(prec) } else { prec };
        if exp && matches!(&*b.left, Expr::Unary(_) | Expr::Await(_)) {
          left_slot = Precedence::Call;
        }
        if b.op == BinaryOp::NullishCoalescing {
          let logical = |e: &Expr| matches!(e, Expr::Bin(x) if matches!(x.op, BinaryOp::LogicalAnd | BinaryOp::LogicalOr));
          if logical(&b.left) {
            left_slot = Precedence::Prefix;
          }
          if logical(&b.right) {
            right_slot = Precedence::Prefix;
          }
        }
        let left = self.expr_prec(&b.left, left_slot, false, Prec::for_binary_left(b.op))?;
        let right = self.expr_prec(&b.right, right_slot, false, Prec::for_binary_right(b.op))?;
        match binary_operator(b.op) {
          Ok(op) => oxc::Expression::new_binary_expression(SPAN, left, op, right, ast),
          Err(op) => oxc::Expression::new_logical_expression(SPAN, left, op, right, ast),
        }
      },
      // SWC spaces `- -1` for a negative literal; oxc sees only text there.
      Expr::Unary(u)
        if slot < Precedence::Prefix
          && !matches!(&*u.arg, Expr::Lit(Lit::Num(n)) if n.value.is_sign_negative()) =>
      {
        let arg = self.expr_prec(
          &u.arg,
          Precedence::Exponentiation,
          false,
          Prec::Exponentiation,
        )?;
        oxc::Expression::new_unary_expression(SPAN, unary_operator(u.op), arg, ast)
      },
      Expr::Await(a) if slot < Precedence::Prefix => {
        let arg = self.expr_prec(
          &a.arg,
          Precedence::Exponentiation,
          false,
          Prec::Exponentiation,
        )?;
        oxc::Expression::new_await_expression(SPAN, arg, ast)
      },
      Expr::Update(u)
        if slot
          < if u.prefix {
            Precedence::Prefix
          } else {
            Precedence::Postfix
          } =>
      {
        let name = self.hole_with(|sub| sub.expr(&u.arg))?;
        let target = oxc::SimpleAssignmentTarget::new_assignment_target_identifier(SPAN, name, ast);
        let op = match u.op {
          UpdateOp::PlusPlus => UpdateOperator::Increment,
          UpdateOp::MinusMinus => UpdateOperator::Decrement,
          #[allow(unreachable_patterns)]
          _ => return self.hole(e),
        };
        oxc::Expression::new_update_expression(SPAN, op, u.prefix, target, ast)
      },
      Expr::Cond(c) if slot < Precedence::Conditional => {
        let test = self.expr(&c.test, Precedence::Conditional, false)?;
        let cons = self.expr(&c.cons, Precedence::Yield, false)?;
        let alt = self.expr(&c.alt, Precedence::Yield, false)?;
        oxc::Expression::new_conditional_expression(SPAN, test, cons, alt, ast)
      },
      Expr::Assign(a) if slot < Precedence::Assign => {
        let name = self.hole_with(|sub| sub.assign_target(&a.left))?;
        let target = oxc::AssignmentTarget::new_assignment_target_identifier(SPAN, name, ast);
        let right = self.expr(&a.right, Precedence::Comma, false)?;
        oxc::Expression::new_assignment_expression(SPAN, assign_operator(a.op), target, right, ast)
      },
      Expr::Seq(s) if slot < Precedence::Comma => {
        let mut exprs = oxc_allocator::Vec::with_capacity_in(s.exprs.len(), &self.alloc);
        for e in &s.exprs {
          exprs.push(self.expr(e, Precedence::Lowest, false)?);
        }
        oxc::Expression::new_sequence_expression(SPAN, exprs, ast)
      },
      _ => return self.hole(e),
    })
  }

  /// A child SWC prints with `emit_expr_with_precedence`: a number without a
  /// finite value prints by that precedence (`1 / 0`, `(1 / 0)`, `2e308`).
  fn expr_prec(
    &self,
    e: &Expr,
    slot: Precedence,
    forbid_call: bool,
    swc: super::emit::Prec,
  ) -> Result<oxc::Expression<'a>> {
    if let Expr::Lit(Lit::Num(n)) = e
      && !n.value.is_finite()
    {
      let text = self.hole_with(|sub| sub.num_lit_expr(n, swc, false).map(drop))?;
      return Ok(oxc::Expression::new_identifier(SPAN, text, &self.ast));
    }
    self.expr(e, slot, forbid_call)
  }

  fn args(&self, args: &[ExprOrSpread]) -> Result<oxc_allocator::Vec<'a, oxc::Argument<'a>>> {
    let mut out = oxc_allocator::Vec::with_capacity_in(args.len(), &self.alloc);
    for a in args {
      let expr = self.expr(&a.expr, Precedence::Comma, false)?;
      out.push(if a.spread.is_some() {
        oxc::Argument::new_spread_element(SPAN, expr, &self.ast)
      } else {
        oxc::Argument::from(expr)
      });
    }
    Ok(out)
  }

  fn stmt(&self, s: &Stmt) -> Result<oxc::Statement<'a>> {
    let ast = &self.ast;
    Ok(match s {
      Stmt::Expr(e) => {
        let expr = self.expr(&e.expr, Precedence::Lowest, false)?;
        oxc::Statement::new_expression_statement(SPAN, expr, ast)
      },
      Stmt::Return(r) => {
        let arg = match &r.arg {
          Some(arg) => Some(self.expr(arg, Precedence::Lowest, false)?),
          None => None,
        };
        oxc::Statement::new_return_statement(SPAN, arg, ast)
      },
      Stmt::Throw(t) => {
        let arg = self.expr(&t.arg, Precedence::Lowest, false)?;
        oxc::Statement::new_throw_statement(SPAN, arg, ast)
      },
      Stmt::Decl(Decl::Var(v)) => {
        let mut decls = oxc_allocator::Vec::with_capacity_in(v.decls.len(), &self.alloc);
        for d in &v.decls {
          let name = self.hole_with(|sub| sub.pat(&d.name))?;
          let id = oxc::BindingPattern::new_binding_identifier(SPAN, name, ast);
          let init = match &d.init {
            Some(init) => Some(self.expr(init, Precedence::Comma, false)?),
            None => None,
          };
          decls.push(oxc::VariableDeclarator::new(
            SPAN, id, None, init, false, ast,
          ));
        }
        let kind = match v.kind {
          VarDeclKind::Var => oxc::VariableDeclarationKind::Var,
          VarDeclKind::Let => oxc::VariableDeclarationKind::Let,
          VarDeclKind::Const => oxc::VariableDeclarationKind::Const,
          #[allow(unreachable_patterns)]
          _ => anyhow::bail!("unknown variable kind"),
        };
        oxc::Statement::new_variable_declaration(SPAN, kind, decls, false, ast)
      },
      _ => anyhow::bail!("statement is not raised"),
    })
  }
}

fn left_chain_exceeds(mut b: &BinExpr, limit: usize) -> bool {
  for _ in 0..limit {
    match &*b.left {
      Expr::Bin(left) => b = left,
      _ => return false,
    }
  }
  true
}

fn lower(p: Precedence) -> Precedence {
  // `Precedence` is a fieldless `u8` enum.
  let below = (p as u8).saturating_sub(1);
  ALL_PRECEDENCES[below as usize]
}

const ALL_PRECEDENCES: [Precedence; 23] = [
  Precedence::Lowest,
  Precedence::Comma,
  Precedence::Spread,
  Precedence::Yield,
  Precedence::Assign,
  Precedence::Conditional,
  Precedence::NullishCoalescing,
  Precedence::LogicalOr,
  Precedence::LogicalAnd,
  Precedence::BitwiseOr,
  Precedence::BitwiseXor,
  Precedence::BitwiseAnd,
  Precedence::Equals,
  Precedence::Compare,
  Precedence::Shift,
  Precedence::Add,
  Precedence::Multiply,
  Precedence::Exponentiation,
  Precedence::Prefix,
  Precedence::Postfix,
  Precedence::New,
  Precedence::Call,
  Precedence::Member,
];

fn binary_precedence(op: BinaryOp) -> Precedence {
  use oxc_syntax::precedence::GetPrecedence;
  match binary_operator(op) {
    Ok(op) => op.precedence(),
    Err(op) => op.precedence(),
  }
}

fn binary_operator(op: BinaryOp) -> std::result::Result<BinaryOperator, LogicalOperator> {
  Ok(match op {
    BinaryOp::EqEq => BinaryOperator::Equality,
    BinaryOp::NotEq => BinaryOperator::Inequality,
    BinaryOp::EqEqEq => BinaryOperator::StrictEquality,
    BinaryOp::NotEqEq => BinaryOperator::StrictInequality,
    BinaryOp::Lt => BinaryOperator::LessThan,
    BinaryOp::LtEq => BinaryOperator::LessEqualThan,
    BinaryOp::Gt => BinaryOperator::GreaterThan,
    BinaryOp::GtEq => BinaryOperator::GreaterEqualThan,
    BinaryOp::LShift => BinaryOperator::ShiftLeft,
    BinaryOp::RShift => BinaryOperator::ShiftRight,
    BinaryOp::ZeroFillRShift => BinaryOperator::ShiftRightZeroFill,
    BinaryOp::Add => BinaryOperator::Addition,
    BinaryOp::Sub => BinaryOperator::Subtraction,
    BinaryOp::Mul => BinaryOperator::Multiplication,
    BinaryOp::Div => BinaryOperator::Division,
    BinaryOp::Mod => BinaryOperator::Remainder,
    BinaryOp::BitOr => BinaryOperator::BitwiseOR,
    BinaryOp::BitXor => BinaryOperator::BitwiseXOR,
    BinaryOp::BitAnd => BinaryOperator::BitwiseAnd,
    BinaryOp::In => BinaryOperator::In,
    BinaryOp::InstanceOf => BinaryOperator::Instanceof,
    BinaryOp::Exp => BinaryOperator::Exponential,
    BinaryOp::LogicalOr => return Err(LogicalOperator::Or),
    BinaryOp::LogicalAnd => return Err(LogicalOperator::And),
    BinaryOp::NullishCoalescing => return Err(LogicalOperator::Coalesce),
    #[allow(unreachable_patterns)]
    _ => BinaryOperator::Equality,
  })
}

fn unary_operator(op: UnaryOp) -> UnaryOperator {
  match op {
    UnaryOp::Minus => UnaryOperator::UnaryNegation,
    UnaryOp::Plus => UnaryOperator::UnaryPlus,
    UnaryOp::Bang => UnaryOperator::LogicalNot,
    UnaryOp::Tilde => UnaryOperator::BitwiseNot,
    UnaryOp::TypeOf => UnaryOperator::Typeof,
    UnaryOp::Void => UnaryOperator::Void,
    UnaryOp::Delete => UnaryOperator::Delete,
    #[allow(unreachable_patterns)]
    _ => UnaryOperator::Void,
  }
}

fn assign_operator(op: AssignOp) -> AssignmentOperator {
  match op {
    AssignOp::Assign => AssignmentOperator::Assign,
    AssignOp::AddAssign => AssignmentOperator::Addition,
    AssignOp::SubAssign => AssignmentOperator::Subtraction,
    AssignOp::MulAssign => AssignmentOperator::Multiplication,
    AssignOp::DivAssign => AssignmentOperator::Division,
    AssignOp::ModAssign => AssignmentOperator::Remainder,
    AssignOp::LShiftAssign => AssignmentOperator::ShiftLeft,
    AssignOp::RShiftAssign => AssignmentOperator::ShiftRight,
    AssignOp::ZeroFillRShiftAssign => AssignmentOperator::ShiftRightZeroFill,
    AssignOp::BitOrAssign => AssignmentOperator::BitwiseOR,
    AssignOp::BitXorAssign => AssignmentOperator::BitwiseXOR,
    AssignOp::BitAndAssign => AssignmentOperator::BitwiseAnd,
    AssignOp::ExpAssign => AssignmentOperator::Exponential,
    AssignOp::AndAssign => AssignmentOperator::LogicalAnd,
    AssignOp::OrAssign => AssignmentOperator::LogicalOr,
    AssignOp::NullishAssign => AssignmentOperator::LogicalNullish,
    #[allow(unreachable_patterns)]
    _ => AssignmentOperator::Assign,
  }
}

/// A name with the lone-surrogate marker (`\\\0`) the writer cannot take
/// replaced by `\\`, as `Emitter::ident_like` prints it.
fn unmark(sym: &str) -> std::borrow::Cow<'_, str> {
  if sym.contains("\\\0") {
    std::borrow::Cow::Owned(sym.replace("\\\0", "\\"))
  } else {
    std::borrow::Cow::Borrowed(sym)
  }
}
