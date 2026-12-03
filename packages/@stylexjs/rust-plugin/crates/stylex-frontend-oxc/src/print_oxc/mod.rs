//! Printing oxc AST nodes in SWC codegen's layout (`Config::default()`, no
//! comments), byte-identical to lowering the node to the IR and printing it
//! with `crate::print`.
//!
//! The rules are those of `crate::print::emit` (which follow
//! `swc_ecma_codegen` 33.0.0), applied to oxc node shapes. Where the IR keeps
//! something oxc's AST drops, the lowering recovers it from the token stream;
//! here it is recovered from the source text when the caller passes it
//! (`PrintOptions::source`):
//!
//! - parentheses around assignment targets (`(a) = 1`, `(a.b)++`);
//! - empty class members (`;` between class elements).
//!
//! Without the source those print as oxc's AST holds them (no parentheses,
//! no `;`), which reparses to the same oxc AST.
//!
//! Nodes the core builds with `AstBuilder` (no `raw`) print the way the IR
//! printer prints generated nodes: strings quoted by `get_quoted_utf16`
//! rules, numbers by ECMAScript `Number::toString`. Apply
//! [`prepare_generated_expression`] (and friends) first for the emitter's spelling of generated
//! strings and its grouping parentheses (`GeneratedStrings` in the root
//! crate).

mod class;
mod generated;
mod jsx;
mod list;
mod lit;
mod stmt;
mod ts;

use anyhow::{Result, bail};
use oxc_allocator::{Address, GetAddress};
use oxc_ast::ast::*;
use oxc_span::GetSpan;

pub(crate) mod writer;

use crate::print_oxc::writer::Writer;
use list::ListFormat;

pub use generated::{
  js_string_literal, prepare_generated_expression, prepare_generated_expression_with,
  prepare_generated_jsx_attribute_item, prepare_generated_jsx_attribute_item_with,
  prepare_generated_object_property, prepare_generated_statement, prepare_generated_statement_with,
};

pub(crate) type R = Result<()>;

/// What the printer may read besides the node.
#[derive(Clone, Copy, Debug, Default)]
pub struct PrintOptions<'s> {
  /// The text the node was parsed from (its spans index it). Recovers the
  /// parentheses around assignment targets and the empty class members
  /// oxc's AST drops. Ignored for nodes with dummy spans.
  pub source: Option<&'s str>,
  /// Source text to copy instead of printing some subtrees (the emitter's
  /// reuse of authored code inside a printed node, see `emit`).
  pub reuse: Option<&'s Reuse>,
  /// The source's comments (sorted byte ranges), so the trivia around
  /// parenthesized targets and empty class members is read exactly.
  /// Without them, block comments are recognized by their delimiters.
  pub comments: Option<&'s [std::ops::Range<usize>]>,
  /// Authored text the AST does not carry that a printed block may copy back
  /// between its statements (the Flow declarations a front end blanked), as
  /// sorted byte ranges of `source`. Text outside them is never copied.
  pub gaps: Option<&'s [std::ops::Range<u32>]>,
}

/// The kind of subtree a [`Reuse`] entry stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReuseKind {
  /// An expression, keyed by its span.
  Expr,
  /// A binding pattern, keyed by its span (a parameter with a default: from
  /// the pattern's start to the default's end).
  Pat,
  /// A TypeScript type.
  Type,
  /// A statement or directive.
  Stmt,
  /// A type parameter list (`<T>`).
  TypeParams,
}

/// Text the printer writes in place of subtrees, by kind and node address
/// (two copies of one authored subtree are different nodes: one may be
/// copied, the other printed).
#[derive(Clone, Debug, Default)]
pub struct Reuse {
  entries: rustc_hash::FxHashMap<(ReuseKind, Address), ReuseEntry>,
  /// The source ranges of the entries the printer wrote, in the order it
  /// wrote them: what the output really copied (an entry the printer never
  /// reaches is printed from the AST instead).
  written: std::cell::RefCell<Vec<std::ops::Range<usize>>>,
  /// The authored gaps (blanked Flow text between statements and members)
  /// the printer copied, also in `written`.
  gaps: std::cell::RefCell<Vec<std::ops::Range<usize>>>,
}

/// One [`Reuse`] entry: the text, and the source range it copies (if any).
#[derive(Clone, Debug)]
struct ReuseEntry {
  text: String,
  from: Option<std::ops::Range<usize>>,
}

/// The address of a node that is not an enum of boxes.
pub fn address_of<T>(node: &T) -> Address {
  // SAFETY: `from_ptr` only records the pointer's value.
  unsafe { Address::from_ptr(std::ptr::from_ref(node)) }
}

impl Reuse {
  pub fn insert(&mut self, kind: ReuseKind, node: Address, text: String) {
    self.entries.insert((kind, node), ReuseEntry { text, from: None });
  }

  /// [`Reuse::insert`] for text copied from the source range `from`.
  pub fn insert_from(
    &mut self,
    kind: ReuseKind,
    node: Address,
    text: String,
    from: std::ops::Range<usize>,
  ) {
    self.entries.insert(
      (kind, node),
      ReuseEntry {
        text,
        from: Some(from),
      },
    );
  }

  pub fn get(&self, kind: ReuseKind, node: Address) -> Option<&str> {
    self.entries.get(&(kind, node)).map(|entry| entry.text.as_str())
  }

  /// The entry's text, recording its source range as written.
  pub(crate) fn write(&self, kind: ReuseKind, node: Address) -> Option<&str> {
    let entry = self.entries.get(&(kind, node))?;
    if let Some(from) = &entry.from {
      self.written.borrow_mut().push(from.clone());
    }
    Some(entry.text.as_str())
  }

  /// Records authored text the printer copied outside any entry.
  pub(crate) fn record(&self, from: std::ops::Range<usize>) {
    self.gaps.borrow_mut().push(from.clone());
    self.written.borrow_mut().push(from);
  }

  /// The authored gaps copied so far (see [`Reuse::record`]).
  pub fn gaps_written(&self) -> Vec<std::ops::Range<usize>> {
    self.gaps.borrow().clone()
  }

  /// The source ranges of the entries written so far.
  pub fn written(&self) -> Vec<std::ops::Range<usize>> {
    self.written.borrow().clone()
  }

  pub fn contains(&self, kind: ReuseKind, node: Address) -> bool {
    self.entries.contains_key(&(kind, node))
  }

  pub fn is_empty(&self) -> bool {
    self.entries.is_empty()
  }
}

/// Prints an expression.
pub fn print_expression(node: &Expression<'_>) -> Result<String> {
  print_expression_with(node, PrintOptions::default())
}

pub fn print_expression_with(node: &Expression<'_>, options: PrintOptions<'_>) -> Result<String> {
  run(options, |p| p.expr(node))
}

/// Prints a statement (module declarations included) with its line break,
/// as the IR printer prints a `Stmt` or `ModuleItem`.
pub fn print_statement(node: &Statement<'_>) -> Result<String> {
  print_statement_with(node, PrintOptions::default())
}

pub fn print_statement_with(node: &Statement<'_>, options: PrintOptions<'_>) -> Result<String> {
  run(options, |p| p.stmt(node))
}

/// Prints a declaration as the IR printer prints a `Decl` (no line break).
pub fn print_declaration(node: &Declaration<'_>) -> Result<String> {
  print_declaration_with(node, PrintOptions::default())
}

pub fn print_declaration_with(node: &Declaration<'_>, options: PrintOptions<'_>) -> Result<String> {
  run(options, |p| p.decl(node))
}

/// Prints a JSX attribute or spread attribute.
pub fn print_jsx_attribute_item(node: &JSXAttributeItem<'_>) -> Result<String> {
  print_jsx_attribute_item_with(node, PrintOptions::default())
}

pub fn print_jsx_attribute_item_with(
  node: &JSXAttributeItem<'_>,
  options: PrintOptions<'_>,
) -> Result<String> {
  run(options, |p| p.jsx_attr_item(node))
}

/// Prints an object literal member (property, method, accessor or spread),
/// as it appears inside the object's braces (no comma).
pub fn print_object_property(node: &ObjectPropertyKind<'_>) -> Result<String> {
  print_object_property_with(node, PrintOptions::default())
}

pub fn print_object_property_with(
  node: &ObjectPropertyKind<'_>,
  options: PrintOptions<'_>,
) -> Result<String> {
  run(options, |p| p.object_member(node))
}

/// Prints a binding pattern (with its type annotation and optional mark when
/// given), as the IR printer prints a `Pat`.
pub fn print_binding_pattern(
  node: &BindingPattern<'_>,
  type_annotation: Option<&TSTypeAnnotation<'_>>,
  optional: bool,
) -> Result<String> {
  run(PrintOptions::default(), |p| {
    p.binding_pattern(node, type_annotation, optional)
  })
}

fn run(options: PrintOptions<'_>, print: impl FnOnce(&mut P<'_>) -> R) -> Result<String> {
  let mut printer = P {
    w: Writer::new(0, true),
    src: options.source,
    reuse: options.reuse,
    comments: options.comments,
    gaps: options.gaps,
  };
  print(&mut printer)?;
  Ok(printer.w.out)
}

pub(crate) struct P<'s> {
  pub(crate) w: Writer,
  pub(crate) src: Option<&'s str>,
  pub(crate) reuse: Option<&'s Reuse>,
  pub(crate) comments: Option<&'s [std::ops::Range<usize>]>,
  pub(crate) gaps: Option<&'s [std::ops::Range<u32>]>,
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

  fn binary_left(op: BinOp) -> Prec {
    if op.exp {
      Prec::Prefix
    } else {
      Prec(op.prec - 1)
    }
  }

  fn binary_right(op: BinOp) -> Prec {
    if op.exp {
      Prec::Multiplicative
    } else {
      Prec(op.prec)
    }
  }
}

/// A binary, logical or private-`in` operator: SWC's text and precedence.
#[derive(Clone, Copy)]
struct BinOp {
  text: &'static str,
  prec: u8,
  exp: bool,
}

fn binary_op(op: BinaryOperator) -> BinOp {
  use BinaryOperator as B;
  let prec = match op {
    B::Equality | B::Inequality | B::StrictEquality | B::StrictInequality => 6,
    B::LessThan
    | B::LessEqualThan
    | B::GreaterThan
    | B::GreaterEqualThan
    | B::In
    | B::Instanceof => 7,
    B::ShiftLeft | B::ShiftRight | B::ShiftRightZeroFill => 8,
    B::Addition | B::Subtraction => 9,
    B::Multiplication | B::Division | B::Remainder => 10,
    B::Exponential => 11,
    B::BitwiseOR => 3,
    B::BitwiseXOR => 4,
    B::BitwiseAnd => 5,
  };
  BinOp {
    text: op.as_str(),
    prec,
    exp: op == B::Exponential,
  }
}

fn logical_op(op: LogicalOperator) -> BinOp {
  BinOp {
    text: op.as_str(),
    prec: match op {
      LogicalOperator::Or | LogicalOperator::Coalesce => 1,
      LogicalOperator::And => 2,
    },
    exp: false,
  }
}

/// The left operand of a binary node: an expression, or the private name of
/// `#x in o`.
enum Left<'b, 'a> {
  Expr(&'b Expression<'a>),
  Private(&'b PrivateIdentifier<'a>),
}

struct Bin<'b, 'a> {
  left: Left<'b, 'a>,
  op: BinOp,
  right: &'b Expression<'a>,
}

fn bin<'b, 'a>(e: &'b Expression<'a>) -> Option<Bin<'b, 'a>> {
  Some(match e {
    Expression::BinaryExpression(b) => Bin {
      left: Left::Expr(&b.left),
      op: binary_op(b.operator),
      right: &b.right,
    },
    Expression::LogicalExpression(b) => Bin {
      left: Left::Expr(&b.left),
      op: logical_op(b.operator),
      right: &b.right,
    },
    Expression::PrivateInExpression(b) => Bin {
      left: Left::Private(&b.left),
      op: binary_op(BinaryOperator::In),
      right: &b.right,
    },
    _ => return None,
  })
}

/// Whether a member or call inside an optional chain has a `?.` at or below
/// it (the lowering's `chain_has_optional`).
pub(crate) fn chain_has_optional(expr: &Expression<'_>) -> bool {
  match expr {
    Expression::CallExpression(call) => call.optional || chain_has_optional(&call.callee),
    Expression::TSNonNullExpression(expr) => chain_has_optional(&expr.expression),
    Expression::ComputedMemberExpression(_)
    | Expression::StaticMemberExpression(_)
    | Expression::PrivateFieldExpression(_) => {
      let member = expr.to_member_expression();
      member.optional() || chain_has_optional(member.object())
    },
    _ => false,
  }
}

pub(crate) fn is_dummy(span: oxc_span::Span) -> bool {
  span.start == 0 && span.end == 0
}

impl P<'_> {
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
        let delimiters = format & ListFormat::DelimitersMask;
        if delimiters == ListFormat::CommaDelimited {
          self.p(",");
        } else if delimiters == ListFormat::BarDelimited {
          self.p(" |");
        } else if delimiters == ListFormat::AmpersandDelimited {
          self.p(" &");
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

  /// Whether the authored token just before `span`, past white space and
  /// comments, is Flow's `typeof` keyword, as in an import specifier written
  /// `typeof x`: the AST marks it type-only, like `type x`.
  pub(crate) fn flow_typeof_before(&self, span: oxc_span::Span) -> bool {
    let Some(src) = self.src else {
      return false;
    };
    if is_dummy(span) {
      return false;
    }
    let Some(mut before) = src.get(..span.start as usize) else {
      return false;
    };
    // JavaScript white space includes U+FEFF, which Rust's does not.
    let space = |c: char| c.is_whitespace() || c == '\u{feff}';
    loop {
      before = before.trim_end_matches(space);
      let end = before.len();
      // A comment ending here, or a line comment whose trailing white space
      // was just trimmed (its range still covers that white space).
      let comment_start = match self.comments {
        Some(comments) => comments
          .iter()
          .find(|comment| comment.start < end && end <= comment.end)
          .map(|comment| comment.start),
        // Without the comment list, block comments by their delimiters.
        None => before
          .ends_with("*/")
          .then(|| before.rfind("/*"))
          .flatten(),
      };
      match comment_start {
        Some(start) if start < end => before = &before[..start],
        _ => break,
      }
    }
    before
      .strip_suffix("typeof")
      .is_some_and(|rest| !rest.ends_with(|c: char| c == '_' || c == '$' || c.is_alphanumeric()))
  }

  /// Writes the reused text for a subtree, if there is one.
  pub(crate) fn reused(&mut self, kind: ReuseKind, node: Address) -> bool {
    if let Some(reuse) = self.reuse
      && let Some(text) = reuse.write(kind, node)
    {
      self.w.write(text);
      return true;
    }
    false
  }

  pub(crate) fn name(&mut self, name: &str) {
    self.p(name);
  }

  pub(crate) fn private_name(&mut self, name: &PrivateIdentifier<'_>) {
    self.p("#");
    self.p(name.name.as_str());
  }

  pub(crate) fn expr(&mut self, e: &Expression<'_>) -> R {
    self.expr_in(e, false)
  }

  /// `chain`: `e` is a member, call or non-null assertion inside an optional
  /// chain (the IR's `OptChainExpr` nodes).
  fn expr_in(&mut self, e: &Expression<'_>, chain: bool) -> R {
    use Expression as E;
    if self.reused(ReuseKind::Expr, e.address()) {
      return Ok(());
    }
    match e {
      E::BooleanLiteral(b) => self.p(if b.value { "true" } else { "false" }),
      E::NullLiteral(_) => self.p("null"),
      E::NumericLiteral(n) => {
        self.num_lit_expr(n, Prec::Lowest, false);
      },
      E::BigIntLiteral(b) => self.bigint(b),
      E::RegExpLiteral(r) => self.regex(r),
      E::StringLiteral(s) => self.str_lit(s),
      E::TemplateLiteral(t) => self.tpl(t, false)?,
      E::Identifier(i) => self.name(i.name.as_str()),
      E::Super(_) => self.p("super"),
      E::ArrayExpression(a) => self.array(a)?,
      E::ArrowFunctionExpression(a) => self.arrow(a)?,
      E::AssignmentExpression(a) => {
        self.assign_target(&a.left)?;
        self.sp();
        self.p(a.operator.as_str());
        self.sp();
        self.expr(&a.right)?;
      },
      E::AwaitExpression(a) => {
        self.p("await");
        self.sp();
        self.expr_prec(&a.argument, Prec::Exponentiation)?;
      },
      E::BinaryExpression(_) | E::LogicalExpression(_) | E::PrivateInExpression(_) => {
        self.bin_chain(e)?;
      },
      E::CallExpression(c) => self.call(c, chain)?,
      E::ChainExpression(c) => match &c.expression {
        ChainElement::CallExpression(call) => self.call(call, true)?,
        ChainElement::TSNonNullExpression(n) => {
          self.expr_prec_in(&n.expression, Prec::Postfix, true)?;
          self.p("!");
        },
        element => self.member(element.to_member_expression(), true)?,
      },
      E::ClassExpression(c) => self.class_expr(c)?,
      E::ConditionalExpression(c) => {
        self.expr(&c.test)?;
        self.sp();
        self.p("?");
        self.sp();
        self.expr(&c.consequent)?;
        self.sp();
        self.p(":");
        self.sp();
        self.expr(&c.alternate)?;
      },
      E::FunctionExpression(f) => self.fn_expr(f)?,
      E::ImportExpression(i) => {
        self.p("import");
        match i.phase {
          Some(ImportPhase::Source) => self.p(".source"),
          Some(ImportPhase::Defer) => self.p(".defer"),
          None => {},
        }
        self.p("(");
        self.w.write("");
        self.expr(&i.source)?;
        if let Some(options) = &i.options {
          self.p(",");
          self.sp();
          self.expr(options)?;
        }
        self.p(")");
      },
      E::NewExpression(n) => self.new_expr(n, false)?,
      E::ObjectExpression(o) => self.object(o)?,
      E::ParenthesizedExpression(p) => {
        self.p("(");
        self.expr(&p.expression)?;
        self.p(")");
      },
      E::SequenceExpression(s) => {
        for (i, e) in s.expressions.iter().enumerate() {
          if i > 0 {
            self.p(",");
            self.sp();
          }
          self.expr(e)?;
        }
      },
      E::TaggedTemplateExpression(t) => {
        self.callee_expr(&t.tag, false)?;
        if let Some(args) = &t.type_arguments {
          self.ts_type_args(args, ListFormat::TypeParameters)?;
        }
        self.tpl(&t.quasi, true)?;
      },
      E::ThisExpression(_) => self.p("this"),
      E::UnaryExpression(u) => self.unary(u)?,
      E::UpdateExpression(u) => {
        if u.prefix {
          self.p(u.operator.as_str());
          self.simple_target_expr(&u.argument)?;
        } else {
          self.simple_target_expr(&u.argument)?;
          self.p(u.operator.as_str());
        }
      },
      E::YieldExpression(y) => {
        self.p("yield");
        if y.delegate {
          self.p("*");
        }
        if let Some(arg) = &y.argument {
          self.sp();
          self.expr(arg)?;
        }
      },
      E::ImportMeta(_) => self.p("import.meta"),
      E::NewTarget(_) => self.p("new.target"),
      E::JSXElement(el) => self.jsx_element(el)?,
      E::JSXFragment(f) => self.jsx_fragment(f)?,
      E::TSAsExpression(a) => {
        self.expr(&a.expression)?;
        self.sp();
        self.p("as");
        self.sp();
        self.ts_type(&a.type_annotation)?;
      },
      E::TSSatisfiesExpression(s) => {
        self.expr(&s.expression)?;
        self.sp();
        self.p("satisfies");
        self.sp();
        self.ts_type(&s.type_annotation)?;
      },
      E::TSTypeAssertion(t) => {
        // `<const>x` too keeps its prefix form, as Babel prints it (the IR
        // printed `x as const`, a different node, which could also start a
        // statement with `{`).
        self.p("<");
        if ts::type_starts_with_lt(&t.type_annotation) {
          self.sp();
        }
        self.ts_type(&t.type_annotation)?;
        self.p(">");
        self.expr_prec(&t.expression, Prec::Exponentiation)?;
      },
      E::TSNonNullExpression(n) => {
        self.expr_prec_in(&n.expression, Prec::Postfix, chain)?;
        self.p("!");
      },
      E::TSInstantiationExpression(i) => {
        self.expr_prec(&i.expression, Prec::Postfix)?;
        self.ts_type_args(&i.type_arguments, ListFormat::TypeParameters)?;
      },
      E::V8IntrinsicExpression(_) => bail!("the printer does not print V8 intrinsics"),
      E::ComputedMemberExpression(_)
      | E::StaticMemberExpression(_)
      | E::PrivateFieldExpression(_) => self.member(e.to_member_expression(), chain)?,
    }
    Ok(())
  }

  /// `emit_expr_with_precedence`: the precedence only matters for numbers
  /// without a finite value.
  pub(crate) fn expr_prec(&mut self, e: &Expression<'_>, prec: Prec) -> R {
    self.expr_prec_in(e, prec, false)
  }

  fn expr_prec_in(&mut self, e: &Expression<'_>, prec: Prec, chain: bool) -> R {
    if let Expression::NumericLiteral(n) = e
      && !n.value.is_finite()
    {
      self.num_lit_expr(n, prec, false);
      return Ok(());
    }
    self.expr_in(e, chain)
  }

  /// A callee, tag or chain object in postfix position.
  fn callee_expr(&mut self, e: &Expression<'_>, chain: bool) -> R {
    // A copied subtree is its text (parenthesized), whatever its kind.
    if self.reused(ReuseKind::Expr, e.address()) {
      return Ok(());
    }
    if let Expression::NewExpression(n) = e {
      self.new_expr(n, true)
    } else {
      self.expr_prec_in(e, Prec::Postfix, chain)
    }
  }

  fn call(&mut self, c: &CallExpression<'_>, chain: bool) -> R {
    let opt = chain && (c.optional || chain_has_optional(&c.callee));
    if opt {
      self.expr_prec_in(&c.callee, Prec::Postfix, true)?;
      if c.optional {
        self.p("?.");
      }
    } else if let Expression::Super(_) = &c.callee {
      self.p("super");
    } else {
      self.callee_expr(&c.callee, false)?;
    }
    if let Some(args) = &c.type_arguments {
      self.ts_type_args(args, ListFormat::TypeParameters)?;
    }
    self.args(&c.arguments, ListFormat::CallExpressionArguments)
  }

  pub(crate) fn args(&mut self, args: &[Argument<'_>], format: ListFormat) -> R {
    if args.is_empty() {
      self.p("()");
      return Ok(());
    }
    self.p("(");
    self.list(args, format, |p, a| p.argument(a))?;
    self.p(")");
    Ok(())
  }

  fn argument(&mut self, a: &Argument<'_>) -> R {
    match a {
      Argument::SpreadElement(s) => {
        self.p("...");
        self.expr(&s.argument)
      },
      _ => self.expr(a.to_expression()),
    }
  }

  /// `postfix`: the expression is a callee, tag or member object, where `new C`
  /// without an argument list would mean something else (`new C.x` reads
  /// `C.x` as the constructor, `new C()` takes the call's arguments). There
  /// `()` is printed even when the source had none, as SWC's codegen does.
  fn new_expr(&mut self, n: &NewExpression<'_>, postfix: bool) -> R {
    self.p("new");
    self.sp();
    // `new A` has no argument list; `new A()` has an empty one. A generated
    // node (dummy span) always gets one.
    let head_end = n
      .type_arguments
      .as_ref()
      .map_or(n.callee.span().end, |t| t.span.end);
    let has_args =
      postfix || !n.arguments.is_empty() || is_dummy(n.span) || n.span.end > head_end;
    match &n.callee {
      // In `new new C()(x)` the constructed value takes `x`; in `new new C(x)`
      // `C` does.
      Expression::NewExpression(callee)
        if has_args
          && !self
            .reuse
            .is_some_and(|reuse| reuse.contains(ReuseKind::Expr, n.callee.address())) =>
      {
        self.new_expr(callee, true)?
      },
      callee => self.expr_prec(callee, Prec::Postfix)?,
    }
    if let Some(args) = &n.type_arguments {
      self.ts_type_args(args, ListFormat::TypeParameters)?;
    }
    if has_args {
      self.args(&n.arguments, ListFormat::NewExpressionArguments)?;
    }
    Ok(())
  }

  fn member(&mut self, m: &MemberExpression<'_>, chain: bool) -> R {
    let object = m.object();
    if let Expression::Super(_) = object {
      self.p("super");
      return match m {
        MemberExpression::StaticMemberExpression(s) => {
          self.p(".");
          self.name(s.property.name.as_str());
          Ok(())
        },
        MemberExpression::ComputedMemberExpression(c) => self.computed(&c.expression),
        MemberExpression::PrivateFieldExpression(_) => bail!("private name on `super`"),
      };
    }
    let opt = chain && (m.optional() || chain_has_optional(object));
    if opt {
      self.callee_expr(object, true)?;
      if m.optional() {
        self.p("?.");
      } else if !matches!(m, MemberExpression::ComputedMemberExpression(_)) {
        self.p(".");
      }
      return match m {
        MemberExpression::ComputedMemberExpression(c) => self.computed(&c.expression),
        MemberExpression::StaticMemberExpression(s) => {
          self.name(s.property.name.as_str());
          Ok(())
        },
        MemberExpression::PrivateFieldExpression(f) => {
          self.private_name(&f.field);
          Ok(())
        },
      };
    }
    let mut two_dots = false;
    match object {
      _ if self.reused(ReuseKind::Expr, object.address()) => {},
      Expression::NewExpression(n) => self.new_expr(n, true)?,
      Expression::NumericLiteral(n) => two_dots = self.num_lit_expr(n, Prec::Postfix, true),
      object => self.expr(object)?,
    }
    match m {
      MemberExpression::ComputedMemberExpression(c) => self.computed(&c.expression),
      MemberExpression::StaticMemberExpression(s) => {
        if two_dots {
          self.p(".");
        }
        self.p(".");
        self.name(s.property.name.as_str());
        Ok(())
      },
      MemberExpression::PrivateFieldExpression(f) => {
        if two_dots {
          self.p(".");
        }
        self.p(".");
        self.private_name(&f.field);
        Ok(())
      },
    }
  }

  pub(crate) fn computed(&mut self, e: &Expression<'_>) -> R {
    self.p("[");
    self.expr(e)?;
    self.p("]");
    Ok(())
  }

  fn bin_chain(&mut self, e: &Expression<'_>) -> R {
    let mut nodes = Vec::new();
    let mut current = bin(e).expect("a binary expression");
    // `a < b > c` could read as `a<b>` type arguments (a call when `c` starts
    // with `(`) in TypeScript: the `<` comparison is grouped there.
    let mut group_left = false;
    loop {
      match &current.left {
        // A copied operand is text, not part of the chain.
        Left::Expr(left)
          if !self
            .reuse
            .is_some_and(|r| r.contains(ReuseKind::Expr, left.address()))
            && let Some(inner) = bin(left) =>
        {
          if matches!(current.op.text, ">" | ">=") && inner.op.text == "<" {
            group_left = true;
            break;
          }
          nodes.push(current);
          current = inner;
        },
        _ => break,
      }
    }
    nodes.push(current);
    let first = nodes.last().expect("one node");
    match &first.left {
      Left::Expr(left) if group_left => {
        self.p("(");
        self.expr(left)?;
        self.p(")");
      },
      Left::Expr(left) => self.expr_prec(left, Prec::binary_left(first.op))?,
      Left::Private(name) => self.private_name(name),
    }
    for node in nodes.iter().rev() {
      self.sp();
      self.p(node.op.text);
      self.sp();
      self.expr_prec(node.right, Prec::binary_right(node.op))?;
    }
    Ok(())
  }

  fn unary(&mut self, u: &UnaryExpression<'_>) -> R {
    use UnaryOperator as U;
    let keyword = matches!(u.operator, U::Typeof | U::Void | U::Delete);
    self.p(u.operator.as_str());
    let space_before_operand = match (&u.argument, u.operator) {
      (_, U::Typeof | U::Void | U::Delete) => false,
      (Expression::UpdateExpression(x), U::UnaryPlus) => {
        x.prefix && x.operator == UpdateOperator::Increment
      },
      (Expression::UnaryExpression(x), U::UnaryPlus) => x.operator == U::UnaryPlus,
      (Expression::UpdateExpression(x), U::UnaryNegation) => {
        x.prefix && x.operator == UpdateOperator::Decrement
      },
      (Expression::UnaryExpression(x), U::UnaryNegation) => x.operator == U::UnaryNegation,
      (Expression::NumericLiteral(n), U::UnaryNegation) => n.value.is_sign_negative(),
      _ => false,
    };
    if keyword || space_before_operand {
      self.sp();
    }
    self.expr_prec(&u.argument, Prec::Exponentiation)
  }

  fn array(&mut self, a: &ArrayExpression<'_>) -> R {
    self.p("[");
    let mut format = ListFormat::ArrayLiteralExpressionElements;
    if let Some(ArrayExpressionElement::Elision(_)) = a.elements.last() {
      format |= ListFormat::ForceTrailingComma;
    }
    self.list(&a.elements, format, |p, el| match el {
      ArrayExpressionElement::Elision(_) => Ok(()),
      ArrayExpressionElement::SpreadElement(s) => {
        p.p("...");
        p.expr(&s.argument)
      },
      _ => p.expr(el.to_expression()),
    })?;
    self.p("]");
    Ok(())
  }

  fn arrow(&mut self, a: &ArrowFunctionExpression<'_>) -> R {
    if a.r#async {
      self.p("async");
      self.sp();
    }
    if let Some(type_params) = &a.type_parameters {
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
    let params: Vec<ParamRef<'_, '_>> = a
      .params
      .items
      .iter()
      .map(ParamRef::Item)
      .chain(a.params.rest.as_deref().map(ParamRef::Rest))
      .collect();
    self.list(&params, ListFormat::CommaListElements, |p, param| {
      p.param_pat(param)
    })?;
    self.p(")");
    if let Some(ty) = &a.return_type {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
      self.sp();
    }
    self.p("=>");
    match &a.body {
      ArrowFunctionBody::FunctionBody(body) => self.function_body(body),
      body => {
        // A body whose first token is `{` would read as a block (the
        // generated pass groups a bare object; this covers `{}.x`, `{} as T`).
        let body = body.to_expression();
        let copied = self
          .reuse
          .is_some_and(|reuse| reuse.contains(ReuseKind::Expr, body.address()));
        let group = !copied && stmt::starts_with_a_brace(body);
        self.w.indent();
        if group {
          self.p("(");
        }
        self.expr(body)?;
        if group {
          self.p(")");
        }
        self.w.dedent();
        Ok(())
      },
    }
  }

  pub(crate) fn tpl(&mut self, t: &TemplateLiteral<'_>, tagged: bool) -> R {
    self.p("`");
    for (i, quasi) in t.quasis.iter().enumerate() {
      if i > 0 {
        self.p("${");
        self.expr(&t.expressions[i - 1])?;
        self.p("}");
      }
      if tagged {
        // oxc normalizes CR and CRLF in `raw`; the IR keeps the authored
        // text of a tagged template's quasis.
        let raw = quasi.value.raw.as_str();
        let authored = self
          .src
          .filter(|_| !is_dummy(quasi.span))
          .and_then(|src| src.get(quasi.span.start as usize..quasi.span.end as usize))
          .filter(|text| {
            text.contains('\r') && text.replace("\r\n", "\n").replace('\r', "\n") == raw
          });
        self.p(authored.unwrap_or(raw));
      } else {
        self.tpl_element(quasi);
      }
    }
    self.p("`");
    Ok(())
  }

  pub(crate) fn tpl_element(&mut self, quasi: &TemplateElement<'_>) {
    let raw = quasi.value.raw.as_str();
    if raw.contains('\r') {
      self.p(&raw.replace("\r\n", "\n").replace('\r', "\n"));
    } else {
      self.p(raw);
    }
  }

  // Assignment targets.

  /// How many pairs of parentheses wrap `span` in the source (oxc drops the
  /// ones around assignment targets; the IR keeps them).
  fn target_parens(&self, span: oxc_span::Span) -> usize {
    let Some(src) = self.src else {
      return 0;
    };
    if is_dummy(span) || span.end as usize > src.len() {
      return 0;
    }
    let bytes = src.as_bytes();
    let (mut start, mut end) = (span.start as usize, span.end as usize);
    let mut layers = 0;
    loop {
      let Some(open) = trivia_before(src, start, self.comments) else {
        return layers;
      };
      let Some(close) = trivia_after(src, end, self.comments) else {
        return layers;
      };
      if bytes[open] != b'(' || bytes[close] != b')' {
        return layers;
      }
      layers += 1;
      start = open;
      end = close + 1;
    }
  }

  fn open_parens(&mut self, n: usize) {
    for _ in 0..n {
      self.p("(");
    }
  }

  fn close_parens(&mut self, n: usize) {
    for _ in 0..n {
      self.p(")");
    }
  }

  pub(crate) fn assign_target(&mut self, t: &AssignmentTarget<'_>) -> R {
    match t {
      AssignmentTarget::ArrayAssignmentTarget(a) => self.array_target(a),
      AssignmentTarget::ObjectAssignmentTarget(o) => self.object_target(o),
      _ => self.simple_target_expr(t.to_simple_assignment_target()),
    }
  }

  /// A simple assignment target with its parentheses.
  fn simple_target_expr(&mut self, t: &SimpleAssignmentTarget<'_>) -> R {
    let layers = self.target_parens(t.span());
    self.open_parens(layers);
    self.simple_target(t)?;
    self.close_parens(layers);
    Ok(())
  }

  fn simple_target(&mut self, t: &SimpleAssignmentTarget<'_>) -> R {
    use SimpleAssignmentTarget as S;
    match t {
      S::AssignmentTargetIdentifier(i) => {
        self.name(i.name.as_str());
        Ok(())
      },
      S::TSAsExpression(a) => {
        self.expr(&a.expression)?;
        self.sp();
        self.p("as");
        self.sp();
        self.ts_type(&a.type_annotation)
      },
      S::TSSatisfiesExpression(s) => {
        self.expr(&s.expression)?;
        self.sp();
        self.p("satisfies");
        self.sp();
        self.ts_type(&s.type_annotation)
      },
      S::TSNonNullExpression(n) => {
        self.expr_prec(&n.expression, Prec::Postfix)?;
        self.p("!");
        Ok(())
      },
      S::TSTypeAssertion(t) => {
        if let TSType::TSTypeReference(r) = &t.type_annotation
          && r.type_arguments.is_none()
          && matches!(&r.type_name, TSTypeName::IdentifierReference(id) if id.name == "const")
        {
          bail!("const assertion as an assignment target");
        }
        self.p("<");
        if ts::type_starts_with_lt(&t.type_annotation) {
          self.sp();
        }
        self.ts_type(&t.type_annotation)?;
        self.p(">");
        self.expr_prec(&t.expression, Prec::Exponentiation)
      },
      S::ComputedMemberExpression(_)
      | S::StaticMemberExpression(_)
      | S::PrivateFieldExpression(_) => self.member(t.to_member_expression(), false),
    }
  }

  /// An assignment target in pattern position (`lower_target_pat`).
  fn target_pat(&mut self, t: &AssignmentTarget<'_>) -> R {
    self.assign_target(t)
  }

  fn target_maybe_default(&mut self, t: &AssignmentTargetMaybeDefault<'_>) -> R {
    match t {
      AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(d) => {
        self.target_pat(&d.binding)?;
        self.sp();
        self.p("=");
        self.sp();
        self.expr(&d.init)
      },
      _ => self.target_pat(t.to_assignment_target()),
    }
  }

  fn array_target(&mut self, a: &ArrayAssignmentTarget<'_>) -> R {
    self.p("[");
    let mut items: Vec<TargetElem<'_, '_>> = a
      .elements
      .iter()
      .map(|e| match e {
        Some(e) => TargetElem::Item(e),
        None => TargetElem::Hole,
      })
      .collect();
    if let Some(rest) = &a.rest {
      items.push(TargetElem::Rest(rest));
    }
    let mut format = ListFormat::ArrayBindingPatternElements;
    if let Some(TargetElem::Hole) = items.last() {
      format |= ListFormat::ForceTrailingComma;
    }
    self.list(&items, format, |p, item| match item {
      TargetElem::Hole => Ok(()),
      TargetElem::Item(e) => p.target_maybe_default(e),
      TargetElem::Rest(r) => {
        p.p("...");
        p.target_pat(&r.target)
      },
    })?;
    self.p("]");
    Ok(())
  }

  fn object_target(&mut self, o: &ObjectAssignmentTarget<'_>) -> R {
    self.p("{");
    let mut items: Vec<ObjTargetItem<'_, '_>> =
      o.properties.iter().map(ObjTargetItem::Prop).collect();
    if let Some(rest) = &o.rest {
      items.push(ObjTargetItem::Rest(rest));
    }
    self.list(
      &items,
      ListFormat::ObjectBindingPatternElements | ListFormat::CanSkipTrailingComma,
      |p, item| match item {
        ObjTargetItem::Prop(AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(i)) => {
          p.name(i.binding.name.as_str());
          if let Some(init) = &i.init {
            p.sp();
            p.p("=");
            p.sp();
            p.expr(init)?;
          }
          Ok(())
        },
        ObjTargetItem::Prop(AssignmentTargetProperty::AssignmentTargetPropertyProperty(kv)) => {
          p.prop_key(&kv.name, kv.computed)?;
          p.p(":");
          p.sp();
          p.target_maybe_default(&kv.binding)
        },
        ObjTargetItem::Rest(r) => {
          p.p("...");
          p.target_pat(&r.target)
        },
      },
    )?;
    self.p("}");
    Ok(())
  }

  // Binding patterns.

  /// A binding pattern with the type annotation and optional mark its
  /// declarator or parameter carries (`lower_binding_pattern_in`).
  pub(crate) fn binding_pattern(
    &mut self,
    pat: &BindingPattern<'_>,
    type_ann: Option<&TSTypeAnnotation<'_>>,
    optional: bool,
  ) -> R {
    if self.reused(ReuseKind::Pat, pat.address()) {
      return Ok(());
    }
    match pat {
      BindingPattern::BindingIdentifier(id) => {
        self.name(id.name.as_str());
        if optional {
          self.p("?");
        }
        self.type_ann_suffix(type_ann)
      },
      BindingPattern::ObjectPattern(o) => {
        self.object_pattern(o)?;
        if optional {
          self.p("?");
        }
        self.type_ann_suffix(type_ann)
      },
      BindingPattern::ArrayPattern(a) => {
        self.array_pattern(a)?;
        if optional {
          self.p("?");
        }
        self.type_ann_suffix(type_ann)
      },
      // The IR's `AssignPat` has no type annotation or optional mark.
      BindingPattern::AssignmentPattern(a) => {
        self.binding_pattern(&a.left, None, false)?;
        self.sp();
        self.p("=");
        self.sp();
        self.expr(&a.right)
      },
    }
  }

  fn type_ann_suffix(&mut self, type_ann: Option<&TSTypeAnnotation<'_>>) -> R {
    if let Some(ty) = type_ann {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    Ok(())
  }

  pub(crate) fn binding_rest(
    &mut self,
    rest: &BindingRestElement<'_>,
    type_ann: Option<&TSTypeAnnotation<'_>>,
  ) -> R {
    self.p("...");
    self.binding_pattern(&rest.argument, None, false)?;
    self.type_ann_suffix(type_ann)
  }

  fn object_pattern(&mut self, o: &ObjectPattern<'_>) -> R {
    self.p("{");
    let mut items: Vec<ObjPatItem<'_, '_>> = o.properties.iter().map(ObjPatItem::Prop).collect();
    if let Some(rest) = &o.rest {
      items.push(ObjPatItem::Rest(rest));
    }
    self.list(
      &items,
      ListFormat::ObjectBindingPatternElements | ListFormat::CanSkipTrailingComma,
      |p, item| match item {
        ObjPatItem::Prop(prop) if prop.shorthand => match &prop.value {
          BindingPattern::BindingIdentifier(id) => {
            p.name(id.name.as_str());
            Ok(())
          },
          BindingPattern::AssignmentPattern(a) => {
            let BindingPattern::BindingIdentifier(id) = &a.left else {
              bail!("shorthand pattern");
            };
            p.name(id.name.as_str());
            p.sp();
            p.p("=");
            p.sp();
            p.expr(&a.right)
          },
          _ => bail!("shorthand pattern"),
        },
        ObjPatItem::Prop(prop) => {
          p.prop_key(&prop.key, prop.computed)?;
          p.p(":");
          p.sp();
          p.binding_pattern(&prop.value, None, false)
        },
        ObjPatItem::Rest(r) => p.binding_rest(r, None),
      },
    )?;
    self.p("}");
    Ok(())
  }

  fn array_pattern(&mut self, a: &ArrayPattern<'_>) -> R {
    self.p("[");
    let mut items: Vec<ArrPatItem<'_, '_>> = a
      .elements
      .iter()
      .map(|e| match e {
        Some(e) => ArrPatItem::Item(e),
        None => ArrPatItem::Hole,
      })
      .collect();
    if let Some(rest) = &a.rest {
      items.push(ArrPatItem::Rest(rest));
    }
    let mut format = ListFormat::ArrayBindingPatternElements;
    if let Some(ArrPatItem::Hole) = items.last() {
      format |= ListFormat::ForceTrailingComma;
    }
    self.list(&items, format, |p, item| match item {
      ArrPatItem::Hole => Ok(()),
      ArrPatItem::Item(e) => p.binding_pattern(e, None, false),
      ArrPatItem::Rest(r) => p.binding_rest(r, None),
    })?;
    self.p("]");
    Ok(())
  }

  /// A function or arrow parameter as the IR's `Pat` (`lower_param_pat`).
  pub(crate) fn param_pat(&mut self, param: &ParamRef<'_, '_>) -> R {
    match param {
      ParamRef::Item(param) => {
        if param.initializer.is_some() && self.reused(ReuseKind::Pat, address_of(*param)) {
          return Ok(());
        }
        self.binding_pattern(
          &param.pattern,
          param.type_annotation.as_deref(),
          param.optional,
        )?;
        if let Some(init) = &param.initializer {
          self.sp();
          self.p("=");
          self.sp();
          self.expr(init)?;
        }
        Ok(())
      },
      ParamRef::Rest(rest) => self.binding_rest(&rest.rest, rest.type_annotation.as_deref()),
    }
  }
}

/// A formal parameter or the rest parameter.
pub(crate) enum ParamRef<'b, 'a> {
  Item(&'b FormalParameter<'a>),
  Rest(&'b FormalParameterRest<'a>),
}

impl<'b, 'a> ParamRef<'b, 'a> {
  pub(crate) fn decorators(&self) -> &'b [Decorator<'a>] {
    match self {
      ParamRef::Item(p) => &p.decorators,
      ParamRef::Rest(p) => &p.decorators,
    }
  }
}

pub(crate) fn params<'b, 'a>(params: &'b FormalParameters<'a>) -> Vec<ParamRef<'b, 'a>> {
  params
    .items
    .iter()
    .map(ParamRef::Item)
    .chain(params.rest.as_deref().map(ParamRef::Rest))
    .collect()
}

enum TargetElem<'b, 'a> {
  Hole,
  Item(&'b AssignmentTargetMaybeDefault<'a>),
  Rest(&'b AssignmentTargetRest<'a>),
}

enum ObjTargetItem<'b, 'a> {
  Prop(&'b AssignmentTargetProperty<'a>),
  Rest(&'b AssignmentTargetRest<'a>),
}

enum ObjPatItem<'b, 'a> {
  Prop(&'b BindingProperty<'a>),
  Rest(&'b BindingRestElement<'a>),
}

enum ArrPatItem<'b, 'a> {
  Hole,
  Item(&'b BindingPattern<'a>),
  Rest(&'b BindingRestElement<'a>),
}

/// ECMAScript white space and line terminators.
fn is_js_space(c: char) -> bool {
  matches!(
    c,
    '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
      ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
  )
}

/// The offset of the first character before `at` that is not white space
/// or a comment. With `comments` (sorted ranges) comments are skipped
/// exactly; without, a block comment is recognized by its delimiters (its
/// text must not hold `/*`) and line comments are not.
pub(crate) fn trivia_before(
  src: &str,
  mut at: usize,
  comments: Option<&[std::ops::Range<usize>]>,
) -> Option<usize> {
  loop {
    if let Some(c) = src[..at].chars().next_back()
      && is_js_space(c)
    {
      at -= c.len_utf8();
      continue;
    }
    match comments {
      Some(comments) => {
        let i = comments.partition_point(|r| r.end < at);
        if let Some(r) = comments.get(i)
          && r.end == at
          && r.start < at
        {
          at = r.start;
          continue;
        }
      },
      None => {
        if at >= 2 && src[..at].ends_with("*/") {
          at = src[..at - 2].rfind("/*")?;
          continue;
        }
      },
    }
    return src[..at].char_indices().next_back().map(|(i, _)| i);
  }
}

/// The offset of the first character at or after `at` that is not white
/// space or a comment (see [`trivia_before`] for `comments`).
pub(crate) fn trivia_after(
  src: &str,
  mut at: usize,
  comments: Option<&[std::ops::Range<usize>]>,
) -> Option<usize> {
  loop {
    if let Some(c) = src[at..].chars().next()
      && is_js_space(c)
    {
      at += c.len_utf8();
      continue;
    }
    match comments {
      Some(comments) => {
        let i = comments.partition_point(|r| r.start < at);
        if let Some(r) = comments.get(i)
          && r.start == at
        {
          at = r.end;
          continue;
        }
      },
      None => {
        if src[at..].starts_with("/*") {
          at = at + 2 + src[at + 2..].find("*/")? + 2;
          continue;
        }
        if src[at..].starts_with("//") {
          at += src[at..]
            .find(['\n', '\r', '\u{2028}', '\u{2029}'])
            .unwrap_or(src.len() - at);
          continue;
        }
      },
    }
    return (at < src.len()).then_some(at);
  }
}

pub(crate) use trivia_after as next_non_trivia;
