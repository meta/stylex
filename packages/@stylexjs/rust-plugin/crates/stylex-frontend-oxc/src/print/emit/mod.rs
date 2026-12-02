//! SWC-layout printing of IR nodes.
//!
//! The rules here follow `swc_ecma_codegen` 33.0.0 (Apache-2.0) as the core
//! calls it: `Config::default()`, no comments, no source map. Under those
//! settings SWC's output does not depend on spans (its source map has no
//! files, so every "same line?" query answers no), which is what lets these
//! rules be written as a function of the tree alone:
//!
//! - lists with `MultiLine` or `PreserveLines` put every element on its own
//!   line (objects, arrays, blocks, class bodies);
//! - a list never prints its own brackets, and a trailing comma is printed
//!   only where SWC forces one (array holes, `<T,>`);
//! - literals print their `raw` text when they have one;
//! - an arrow's expression body is indented one level.
//!
//! Expression operators, calls, members and simple declarations are printed
//! by `oxc_codegen` instead (see `raise`), with everything else in them
//! printed here and passed through as opaque text.

mod class;
mod jsx;
mod lit;
mod stmt;
mod ts;

use anyhow::{Result, bail};
use swc_core::ecma::ast::*;

use super::writer::Writer;

pub(crate) type R = Result<()>;

pub(crate) struct Emitter {
  pub(crate) w: Writer,
  /// Print the operator subset through `oxc_codegen`.
  pub(crate) oxc: bool,
}

impl Emitter {
  pub(crate) fn new(oxc: bool) -> Self {
    Self {
      w: Writer::new(0, true),
      oxc,
    }
  }

  /// An emitter for a piece of text that continues the current line at the
  /// current indentation.
  pub(crate) fn nested(&self) -> Self {
    Self {
      w: Writer::new(self.w.indent, false),
      oxc: self.oxc,
    }
  }

  #[inline]
  pub(crate) fn p(&mut self, text: &str) {
    self.w.write(text);
  }

  #[inline]
  pub(crate) fn sp(&mut self) {
    self.w.space();
  }

  /// `emit_list5` with SWC's queries answered for a source map without files.
  pub(crate) fn list<T>(
    &mut self,
    items: &[T],
    format: ListFormat,
    mut each: impl FnMut(&mut Self, &T) -> R,
  ) -> R {
    if items.is_empty() {
      if format.contains(ListFormat::OptionalIfEmpty) {
        return Ok(());
      }
      if format.contains(ListFormat::MultiLine) {
        self.w.line();
      } else if format.contains(ListFormat::SpaceBetweenBraces)
        && !format.contains(ListFormat::NoSpaceIfEmpty)
      {
        self.sp();
      }
      return Ok(());
    }
    let lines = format.intersects(ListFormat::MultiLine | ListFormat::PreserveLines);
    if lines {
      self.w.line();
    } else if format.contains(ListFormat::SpaceBetweenBraces) {
      self.sp();
    }
    if format.contains(ListFormat::Indented) {
      self.w.indent();
    }
    for (i, item) in items.iter().enumerate() {
      if i > 0 {
        match format & ListFormat::DelimitersMask {
          ListFormat::CommaDelimited => self.p(","),
          ListFormat::BarDelimited => self.p(" |"),
          ListFormat::AmpersandDelimited => self.p(" &"),
          _ => {},
        }
        if lines {
          self.w.line();
        } else if format.contains(ListFormat::SpaceBetweenSiblings) {
          self.sp();
        }
      }
      each(self, item)?;
    }
    if format.contains(ListFormat::ForceTrailingComma)
      && format.contains(ListFormat::CommaDelimited)
    {
      self.p(",");
      self.sp();
    }
    if format.contains(ListFormat::Indented) {
      self.w.dedent();
    }
    let closing = if format.contains(ListFormat::MultiLine) {
      !format.contains(ListFormat::NoTrailingNewLine)
    } else {
      format.contains(ListFormat::PreserveLines)
    };
    if closing {
      self.w.line();
    } else if format.contains(ListFormat::SpaceBetweenBraces) {
      self.sp();
    }
    Ok(())
  }

  pub(crate) fn ident_like(&mut self, sym: &str, optional: bool) {
    // `handle_invalid_unicodes`: the writer cannot take lone surrogates.
    if sym.contains("\\\0") {
      self.p(&sym.replace("\\\0", "\\"));
    } else {
      self.p(sym);
    }
    if optional {
      self.p("?");
    }
  }

  pub(crate) fn ident(&mut self, ident: &Ident) {
    self.ident_like(&ident.sym, ident.optional);
  }

  pub(crate) fn ident_name(&mut self, ident: &IdentName) {
    self.ident_like(&ident.sym, false);
  }

  pub(crate) fn binding_ident(&mut self, ident: &BindingIdent) -> R {
    self.ident_like(&ident.id.sym, ident.id.optional);
    if let Some(ty) = &ident.type_ann {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    Ok(())
  }

  pub(crate) fn private_name(&mut self, name: &PrivateName) {
    self.p("#");
    self.ident_like(&name.name, false);
  }

  pub(crate) fn expr(&mut self, expr: &Expr) -> R {
    if self.oxc && super::raise::is_root(expr) {
      let text = super::raise::print_expr(self, expr)?;
      self.p(&text);
      return Ok(());
    }
    self.expr_swc(expr)
  }

  /// The expression printed by these rules at the top (its children still
  /// go through `expr`).
  pub(crate) fn expr_swc(&mut self, expr: &Expr) -> R {
    match expr {
      Expr::Array(n) => self.array(n),
      Expr::Arrow(n) => self.arrow(n),
      Expr::Assign(n) => {
        self.assign_target(&n.left)?;
        self.sp();
        self.p(n.op.as_str());
        self.sp();
        self.expr(&n.right)
      },
      Expr::Await(n) => {
        self.p("await");
        self.sp();
        self.expr_prec(&n.arg, Prec::Exponentiation)
      },
      Expr::Bin(n) => self.bin(n),
      Expr::Call(n) => {
        self.callee(&n.callee)?;
        if let Some(args) = &n.type_args {
          self.ts_type_args(args, ListFormat::TypeParameters)?;
        }
        self.args(&n.args, ListFormat::CallExpressionArguments)
      },
      Expr::Class(n) => self.class_expr(n),
      Expr::Cond(n) => {
        self.expr(&n.test)?;
        self.sp();
        self.p("?");
        self.sp();
        self.expr(&n.cons)?;
        self.sp();
        self.p(":");
        self.sp();
        self.expr(&n.alt)
      },
      Expr::Fn(n) => self.fn_expr(n),
      Expr::Ident(n) => {
        self.ident(n);
        Ok(())
      },
      Expr::Lit(n) => self.lit(n),
      Expr::Member(n) => self.member(n),
      Expr::SuperProp(n) => {
        self.p("super");
        match &n.prop {
          SuperProp::Computed(c) => self.computed(c),
          SuperProp::Ident(i) => {
            self.p(".");
            self.ident_name(i);
            Ok(())
          },
          #[allow(unreachable_patterns)]
          _ => bail!("unknown super prop"),
        }
      },
      Expr::MetaProp(n) => {
        self.p(match n.kind {
          MetaPropKind::ImportMeta => "import.meta",
          MetaPropKind::NewTarget => "new.target",
          #[allow(unreachable_patterns)]
          _ => bail!("unknown meta property"),
        });
        Ok(())
      },
      Expr::New(n) => self.new_expr(n, true),
      Expr::Object(n) => self.object(n),
      Expr::Paren(n) => {
        self.p("(");
        self.expr(&n.expr)?;
        self.p(")");
        Ok(())
      },
      Expr::Seq(n) => {
        for (i, e) in n.exprs.iter().enumerate() {
          if i > 0 {
            self.p(",");
            self.sp();
          }
          self.expr(e)?;
        }
        Ok(())
      },
      Expr::TaggedTpl(n) => {
        self.callee_expr(&n.tag)?;
        if let Some(args) = &n.type_params {
          self.ts_type_args(args, ListFormat::TypeParameters)?;
        }
        self.tpl_with(&n.tpl, true)
      },
      Expr::This(_) => {
        self.p("this");
        Ok(())
      },
      Expr::Tpl(n) => self.tpl_with(n, false),
      Expr::Unary(n) => self.unary(n),
      Expr::Update(n) => {
        if n.prefix {
          self.p(n.op.as_str());
          self.expr(&n.arg)
        } else {
          self.expr(&n.arg)?;
          self.p(n.op.as_str());
          Ok(())
        }
      },
      Expr::Yield(n) => {
        self.p("yield");
        if n.delegate {
          self.p("*");
        }
        if let Some(arg) = &n.arg {
          self.sp();
          self.expr(arg)?;
        }
        Ok(())
      },
      Expr::PrivateName(n) => {
        self.private_name(n);
        Ok(())
      },
      Expr::JSXMember(n) => self.jsx_member(n),
      Expr::JSXNamespacedName(n) => {
        self.jsx_namespaced_name(n);
        Ok(())
      },
      Expr::JSXEmpty(_) => Ok(()),
      Expr::JSXElement(n) => self.jsx_element(n),
      Expr::JSXFragment(n) => self.jsx_fragment(n),
      Expr::TsAs(n) => {
        self.expr(&n.expr)?;
        self.sp();
        self.p("as");
        self.sp();
        self.ts_type(&n.type_ann)
      },
      Expr::TsSatisfies(n) => {
        self.expr(&n.expr)?;
        self.sp();
        self.p("satisfies");
        self.sp();
        self.ts_type(&n.type_ann)
      },
      Expr::TsNonNull(n) => {
        self.expr_prec(&n.expr, Prec::Postfix)?;
        self.p("!");
        Ok(())
      },
      Expr::TsTypeAssertion(n) => {
        self.p("<");
        if ts::type_starts_with_lt(&n.type_ann) {
          self.sp();
        }
        self.ts_type(&n.type_ann)?;
        self.p(">");
        self.expr_prec(&n.expr, Prec::Exponentiation)
      },
      Expr::TsConstAssertion(n) => {
        self.expr(&n.expr)?;
        self.sp();
        self.p("as");
        self.sp();
        self.p("const");
        Ok(())
      },
      Expr::TsInstantiation(n) => {
        self.expr_prec(&n.expr, Prec::Postfix)?;
        self.ts_type_args(&n.type_args, ListFormat::TypeParameters)
      },
      Expr::OptChain(n) => self.opt_chain(n),
      Expr::Invalid(_) => {
        self.p("<invalid>");
        Ok(())
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown expression"),
    }
  }

  /// `emit_expr_with_precedence`: the precedence only matters for numbers
  /// without a finite value.
  pub(crate) fn expr_prec(&mut self, expr: &Expr, prec: Prec) -> R {
    if let Expr::Lit(Lit::Num(num)) = expr
      && !num.value.is_finite()
    {
      self.num_lit_expr(num, prec, false)?;
      return Ok(());
    }
    self.expr(expr)
  }

  fn callee(&mut self, callee: &Callee) -> R {
    match callee {
      Callee::Expr(e) => self.callee_expr(e),
      Callee::Super(_) => {
        self.p("super");
        Ok(())
      },
      Callee::Import(i) => {
        self.p("import");
        match i.phase {
          ImportPhase::Source => self.p(".source"),
          ImportPhase::Defer => self.p(".defer"),
          _ => {},
        }
        Ok(())
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown callee"),
    }
  }

  /// A callee, tag or member object in postfix position.
  fn callee_expr(&mut self, e: &Expr) -> R {
    if let Expr::New(new) = e {
      self.new_expr(new, false)
    } else {
      self.expr_prec(e, Prec::Postfix)
    }
  }

  pub(crate) fn args(&mut self, args: &[ExprOrSpread], format: ListFormat) -> R {
    if args.is_empty() {
      self.p("()");
      return Ok(());
    }
    self.p("(");
    self.list(args, format, |e, a| e.expr_or_spread(a))?;
    self.p(")");
    Ok(())
  }

  pub(crate) fn expr_or_spread(&mut self, a: &ExprOrSpread) -> R {
    if a.spread.is_some() {
      self.p("...");
    }
    self.expr(&a.expr)
  }

  /// `new` as SWC prints it. Without `ignore_empty_args` the expression sits
  /// where `new F` without `()` would mean something else (a callee, tag or
  /// member object), so `()` is printed even when the AST has no argument list.
  fn new_expr(&mut self, n: &NewExpr, ignore_empty_args: bool) -> R {
    self.p("new");
    self.sp();
    let emits_args = !ignore_empty_args || n.args.is_some();
    match &*n.callee {
      // In `new new F()(x)`, `x` is passed to the constructed value, but in
      // `new new F(x)`, `x` is passed to `F`.
      Expr::New(callee) if emits_args => self.new_expr(callee, false)?,
      _ => self.expr_prec(&n.callee, Prec::Postfix)?,
    }
    if let Some(args) = &n.type_args {
      self.ts_type_args(args, ListFormat::TypeParameters)?;
    }
    if emits_args {
      self.args(
        n.args.as_deref().unwrap_or_default(),
        ListFormat::NewExpressionArguments,
      )?;
    }
    Ok(())
  }

  fn member(&mut self, n: &MemberExpr) -> R {
    let mut two_dots = false;
    match &*n.obj {
      Expr::New(new) => self.new_expr(new, false)?,
      Expr::Lit(Lit::Num(num)) => {
        two_dots = self.num_lit_expr(num, Prec::Postfix, true)?;
      },
      obj => self.expr(obj)?,
    }
    match &n.prop {
      MemberProp::Computed(c) => self.computed(c),
      MemberProp::Ident(i) => {
        if two_dots {
          self.p(".");
        }
        self.p(".");
        self.ident_name(i);
        Ok(())
      },
      MemberProp::PrivateName(p) => {
        if two_dots {
          self.p(".");
        }
        self.p(".");
        self.private_name(p);
        Ok(())
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown member prop"),
    }
  }

  pub(crate) fn computed(&mut self, c: &ComputedPropName) -> R {
    self.p("[");
    self.expr(&c.expr)?;
    self.p("]");
    Ok(())
  }

  fn opt_chain(&mut self, n: &OptChainExpr) -> R {
    match &*n.base {
      OptChainBase::Member(m) => {
        self.callee_expr(&m.obj)?;
        if n.optional {
          self.p("?.");
        } else if !m.prop.is_computed() {
          self.p(".");
        }
        match &m.prop {
          MemberProp::Computed(c) => self.computed(c),
          MemberProp::Ident(i) => {
            self.ident_name(i);
            Ok(())
          },
          MemberProp::PrivateName(p) => {
            self.private_name(p);
            Ok(())
          },
          #[allow(unreachable_patterns)]
          _ => bail!("unknown member prop"),
        }
      },
      OptChainBase::Call(c) => {
        self.expr_prec(&c.callee, Prec::Postfix)?;
        if n.optional {
          self.p("?.");
        }
        if let Some(args) = &c.type_args {
          self.ts_type_args(args, ListFormat::TypeParameters)?;
        }
        self.args(&c.args, ListFormat::CallExpressionArguments)
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown optional chain"),
    }
  }

  fn bin(&mut self, n: &BinExpr) -> R {
    let mut lefts = vec![n];
    let mut left = n;
    while let Expr::Bin(b) = &*left.left {
      lefts.push(b);
      left = b;
    }
    let first = lefts[lefts.len() - 1];
    self.expr_prec(&first.left, Prec::for_binary_left(first.op))?;
    for b in lefts.iter().rev() {
      self.bin_trailing(b)?;
    }
    Ok(())
  }

  fn bin_trailing(&mut self, n: &BinExpr) -> R {
    self.sp();
    self.p(n.op.as_str());
    self.sp();
    self.expr_prec(&n.right, Prec::for_binary_right(n.op))
  }

  fn unary(&mut self, n: &UnaryExpr) -> R {
    let keyword = matches!(n.op, UnaryOp::TypeOf | UnaryOp::Void | UnaryOp::Delete);
    self.p(n.op.as_str());
    let space_before_operand = match (&*n.arg, n.op) {
      (_, UnaryOp::TypeOf | UnaryOp::Void | UnaryOp::Delete) => false,
      (
        Expr::Update(UpdateExpr {
          op: UpdateOp::PlusPlus,
          prefix: true,
          ..
        }),
        UnaryOp::Plus,
      ) => true,
      (
        Expr::Unary(UnaryExpr {
          op: UnaryOp::Plus, ..
        }),
        UnaryOp::Plus,
      ) => true,
      (
        Expr::Update(UpdateExpr {
          op: UpdateOp::MinusMinus,
          prefix: true,
          ..
        }),
        UnaryOp::Minus,
      ) => true,
      (
        Expr::Unary(UnaryExpr {
          op: UnaryOp::Minus, ..
        }),
        UnaryOp::Minus,
      ) => true,
      (Expr::Lit(Lit::Num(v)), UnaryOp::Minus) if v.value.is_sign_negative() => true,
      _ => false,
    };
    if keyword || space_before_operand {
      self.sp();
    }
    self.expr_prec(&n.arg, Prec::Exponentiation)
  }

  fn array(&mut self, n: &ArrayLit) -> R {
    self.p("[");
    let mut format = ListFormat::ArrayLiteralExpressionElements;
    if let Some(None) = n.elems.last() {
      format |= ListFormat::ForceTrailingComma;
    }
    self.list(&n.elems, format, |e, el| match el {
      Some(el) => e.expr_or_spread(el),
      None => Ok(()),
    })?;
    self.p("]");
    Ok(())
  }

  fn arrow(&mut self, n: &ArrowExpr) -> R {
    if n.is_async {
      self.p("async");
      self.sp();
    }
    if n.is_generator {
      self.p("*");
    }
    if let Some(type_params) = &n.type_params {
      let needs_comma = matches!(
        type_params.params.as_slice(),
        [param] if param.constraint.is_none() && param.default.is_none()
      );
      let format = if needs_comma {
        ListFormat::TypeParameters | ListFormat::ForceTrailingComma
      } else {
        ListFormat::TypeParameters
      };
      self.ts_type_param_decl(type_params, format)?;
    }
    self.p("(");
    self.list(&n.params, ListFormat::CommaListElements, |e, p| e.pat(p))?;
    self.p(")");
    if let Some(ty) = &n.return_type {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
      self.sp();
    }
    self.p("=>");
    match &*n.body {
      ArrowFunctionBody::FunctionBody(body) => self.braced_stmts(&body.stmts),
      ArrowFunctionBody::Expr(expr) => {
        self.w.indent();
        self.expr(expr)?;
        self.w.dedent();
        Ok(())
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown arrow body"),
    }
  }

  pub(crate) fn tpl_with(&mut self, n: &Tpl, tagged: bool) -> R {
    self.p("`");
    for (i, quasi) in n.quasis.iter().enumerate() {
      if i > 0 {
        self.p("${");
        self.expr(&n.exprs[i - 1])?;
        self.p("}");
      }
      if tagged {
        self.p(&quasi.raw);
      } else {
        self.tpl_element(quasi);
      }
    }
    self.p("`");
    Ok(())
  }

  pub(crate) fn tpl_element(&mut self, quasi: &TplElement) {
    if quasi.raw.contains('\r') {
      self.p(&quasi.raw.replace("\r\n", "\n").replace('\r', "\n"));
    } else {
      self.p(&quasi.raw);
    }
  }

  pub(crate) fn assign_target(&mut self, t: &AssignTarget) -> R {
    match t {
      AssignTarget::Simple(s) => match s {
        SimpleAssignTarget::Ident(n) => self.binding_ident(n),
        SimpleAssignTarget::Member(n) => self.member(n),
        SimpleAssignTarget::SuperProp(n) => self.expr_swc(&Expr::SuperProp(n.clone())),
        SimpleAssignTarget::Paren(n) => {
          self.p("(");
          self.expr(&n.expr)?;
          self.p(")");
          Ok(())
        },
        SimpleAssignTarget::OptChain(n) => self.opt_chain(n),
        SimpleAssignTarget::TsAs(n) => self.expr_swc(&Expr::TsAs(n.clone())),
        SimpleAssignTarget::TsSatisfies(n) => self.expr_swc(&Expr::TsSatisfies(n.clone())),
        SimpleAssignTarget::TsNonNull(n) => self.expr_swc(&Expr::TsNonNull(n.clone())),
        SimpleAssignTarget::TsTypeAssertion(n) => self.expr_swc(&Expr::TsTypeAssertion(n.clone())),
        SimpleAssignTarget::TsInstantiation(n) => self.expr_swc(&Expr::TsInstantiation(n.clone())),
        SimpleAssignTarget::Invalid(_) => {
          self.p("<invalid>");
          Ok(())
        },
        #[allow(unreachable_patterns)]
        _ => bail!("unknown assignment target"),
      },
      AssignTarget::Pat(p) => match p {
        AssignTargetPat::Array(n) => self.array_pat(n),
        AssignTargetPat::Object(n) => self.object_pat(n),
        AssignTargetPat::Invalid(_) => {
          self.p("<invalid>");
          Ok(())
        },
        #[allow(unreachable_patterns)]
        _ => bail!("unknown assignment pattern"),
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown assignment target"),
    }
  }

  pub(crate) fn pat(&mut self, p: &Pat) -> R {
    match p {
      Pat::Ident(n) => self.binding_ident(n),
      Pat::Array(n) => self.array_pat(n),
      Pat::Rest(n) => self.rest_pat(n),
      Pat::Object(n) => self.object_pat(n),
      Pat::Assign(n) => {
        self.pat(&n.left)?;
        self.sp();
        self.p("=");
        self.sp();
        self.expr(&n.right)
      },
      Pat::Invalid(_) => {
        self.p("<invalid>");
        Ok(())
      },
      Pat::Expr(e) => self.expr(e),
      #[allow(unreachable_patterns)]
      _ => bail!("unknown pattern"),
    }
  }

  fn rest_pat(&mut self, n: &RestPat) -> R {
    self.p("...");
    self.pat(&n.arg)?;
    if let Some(ty) = &n.type_ann {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    Ok(())
  }

  fn array_pat(&mut self, n: &ArrayPat) -> R {
    self.p("[");
    let mut format = ListFormat::ArrayBindingPatternElements;
    if let Some(None) = n.elems.last() {
      format |= ListFormat::ForceTrailingComma;
    }
    self.list(&n.elems, format, |e, el| match el {
      Some(p) => e.pat(p),
      None => Ok(()),
    })?;
    self.p("]");
    if n.optional {
      self.p("?");
    }
    if let Some(ty) = &n.type_ann {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    Ok(())
  }

  fn object_pat(&mut self, n: &ObjectPat) -> R {
    self.p("{");
    self.list(
      &n.props,
      ListFormat::ObjectBindingPatternElements | ListFormat::CanSkipTrailingComma,
      |e, prop| match prop {
        ObjectPatProp::KeyValue(kv) => {
          e.prop_name(&kv.key)?;
          e.p(":");
          e.sp();
          e.pat(&kv.value)
        },
        ObjectPatProp::Assign(a) => {
          e.binding_ident(&a.key)?;
          if let Some(value) = &a.value {
            e.sp();
            e.p("=");
            e.sp();
            e.expr(value)?;
          }
          Ok(())
        },
        ObjectPatProp::Rest(r) => e.rest_pat(r),
        #[allow(unreachable_patterns)]
        _ => bail!("unknown object pattern property"),
      },
    )?;
    self.p("}");
    if n.optional {
      self.p("?");
    }
    if let Some(ty) = &n.type_ann {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    Ok(())
  }
}

/// SWC's `ExprPrecedence` (only non-finite numbers read it).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Prec(u8);

#[allow(non_upper_case_globals)]
impl Prec {
  pub(crate) const Lowest: Prec = Prec(0);
  pub(crate) const Multiplicative: Prec = Prec(10);
  pub(crate) const Exponentiation: Prec = Prec(11);
  pub(crate) const Prefix: Prec = Prec(12);
  pub(crate) const Postfix: Prec = Prec(13);

  pub(crate) fn for_binary_left(op: BinaryOp) -> Prec {
    if op == BinaryOp::Exp {
      Prec::Prefix
    } else {
      Prec(op.precedence() - 1)
    }
  }

  pub(crate) fn for_binary_right(op: BinaryOp) -> Prec {
    if op == BinaryOp::Exp {
      Prec::Multiplicative
    } else {
      Prec(op.precedence())
    }
  }
}
