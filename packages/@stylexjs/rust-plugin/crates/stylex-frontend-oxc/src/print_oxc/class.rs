//! Objects, functions and classes.

use anyhow::bail;
use oxc_allocator::GetAddress;
use oxc_ast::ast::*;
use oxc_span::GetSpan;

use super::list::ListFormat;
use super::stmt::items;
use super::{P, ParamRef, Prec, R, ReuseKind, params};

impl P<'_> {
  pub(crate) fn object(&mut self, n: &ObjectExpression<'_>) -> R {
    self.p("{");
    let new_line = !n.properties.is_empty();
    if new_line {
      self.w.line();
    }
    let mut format =
      ListFormat::ObjectLiteralExpressionProperties | ListFormat::CanSkipTrailingComma;
    if !new_line {
      format -= ListFormat::MultiLine | ListFormat::Indented;
    }
    self.list(&n.properties, format, |p, prop| p.object_member(prop))?;
    if new_line {
      self.w.line();
    }
    self.p("}");
    Ok(())
  }

  pub(crate) fn object_member(&mut self, prop: &ObjectPropertyKind<'_>) -> R {
    match prop {
      ObjectPropertyKind::SpreadProperty(s) => {
        self.p("...");
        self.expr(&s.argument)
      },
      ObjectPropertyKind::ObjectProperty(p) => self.prop(p),
    }
  }

  fn prop(&mut self, p: &ObjectProperty<'_>) -> R {
    if p.shorthand {
      let Expression::Identifier(id) = &p.value else {
        bail!("shorthand property");
      };
      self.name(id.name.as_str());
      return Ok(());
    }
    let function = || match &p.value {
      Expression::FunctionExpression(f) => Ok(&**f),
      _ => bail!("method or accessor without a function"),
    };
    match p.kind {
      PropertyKind::Init if p.method => {
        let f = function()?;
        if f.r#async {
          self.p("async");
          self.sp();
        }
        if f.generator {
          self.p("*");
        }
        self.prop_key(&p.key, p.computed)?;
        self.sp();
        self.method_function(&p.value, f)
      },
      PropertyKind::Init => {
        self.prop_key(&p.key, p.computed)?;
        self.p(":");
        self.sp();
        self.expr(&p.value)
      },
      PropertyKind::Get => {
        let f = function()?;
        self.p("get");
        self.sp();
        self.prop_key(&p.key, p.computed)?;
        self.sp();
        self.method_function(&p.value, f)
      },
      PropertyKind::Set => {
        let f = function()?;
        self.p("set");
        self.sp();
        self.prop_key(&p.key, p.computed)?;
        self.sp();
        if self.reused(ReuseKind::Expr, p.value.address()) {
          return Ok(());
        }
        if let Some(tp) = &f.type_parameters {
          self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
        }
        self.fn_params(f)?;
        if let Some(ty) = &f.return_type {
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
        match &f.body {
          Some(body) => self.function_body(body),
          None => {
            self.p(";");
            Ok(())
          },
        }
      },
    }
  }

  /// A property key as the IR's `PropName` (`lower_prop_key`).
  pub(crate) fn prop_key(&mut self, key: &PropertyKey<'_>, computed: bool) -> R {
    if computed {
      let Some(expr) = key.as_expression() else {
        bail!("computed key");
      };
      return self.computed(expr);
    }
    match key {
      PropertyKey::StaticIdentifier(id) => self.name(id.name.as_str()),
      PropertyKey::StringLiteral(s) => self.str_lit(s),
      PropertyKey::NumericLiteral(n) => {
        self.num_lit(n, false);
      },
      PropertyKey::BigIntLiteral(b) => self.bigint(b),
      _ => bail!("property key"),
    }
    Ok(())
  }

  /// `emit_fn_trailing`: `<T>(params): R {body}`.
  /// An object method's or accessor's function after its key: copied
  /// source when the emitter chose to reuse it, else printed.
  fn method_function(&mut self, value: &Expression<'_>, f: &Function<'_>) -> R {
    if self.reused(ReuseKind::Expr, value.address()) {
      return Ok(());
    }
    self.fn_trailing(f)
  }

  pub(crate) fn fn_trailing(&mut self, f: &Function<'_>) -> R {
    if let Some(tp) = &f.type_parameters {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    self.fn_params(f)?;
    if let Some(ty) = &f.return_type {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    match &f.body {
      Some(body) => {
        self.sp();
        self.function_body(body)
      },
      None => {
        self.p(";");
        Ok(())
      },
    }
  }

  pub(crate) fn fn_params(&mut self, f: &Function<'_>) -> R {
    self.p("(");
    let list = params(&f.params);
    if let Some(this) = &f.this_param {
      self.ts_this_param(this)?;
      if !list.is_empty() {
        self.p(",");
        self.sp();
      }
    }
    if list.iter().any(
      |p| matches!(p, ParamRef::Item(p) if p.accessibility.is_some() || p.readonly || p.r#override),
    ) {
      bail!("parameter property outside a constructor");
    }
    self.list(&list, ListFormat::CommaListElements, |p, param| {
      p.param(param)
    })?;
    self.p(")");
    Ok(())
  }

  /// `Param`: decorators, then the pattern.
  pub(crate) fn param(&mut self, param: &ParamRef<'_, '_>) -> R {
    self.list(param.decorators(), ListFormat::Decorators, |p, d| {
      p.decorator(d)
    })?;
    self.param_pat(param)
  }

  pub(crate) fn decorator(&mut self, d: &Decorator<'_>) -> R {
    self.p("@");
    // The IR dropped the parentheses of `@(expr)`. They are kept where the
    // decorator grammar needs them: around anything but a name, a chain of
    // `.name` members on one, or a call of such a chain. A copied expression
    // is written parenthesized already.
    let e = match &d.expression {
      Expression::ParenthesizedExpression(p)
        if !self
          .reuse
          .is_some_and(|reuse| reuse.contains(ReuseKind::Expr, d.expression.address())) =>
      {
        &p.expression
      },
      e => e,
    };
    let copied = self
      .reuse
      .is_some_and(|reuse| reuse.contains(ReuseKind::Expr, e.address()));
    if copied || !decorator_needs_parens(e) {
      self.expr(e)?;
    } else {
      self.p("(");
      self.expr(e)?;
      self.p(")");
    }
    self.w.line();
    Ok(())
  }

  pub(crate) fn fn_expr(&mut self, f: &Function<'_>) -> R {
    if f.r#async {
      self.p("async");
      self.sp();
    }
    self.p("function");
    if f.generator {
      self.p("*");
    }
    if let Some(id) = &f.id {
      self.sp();
      self.name(id.name.as_str());
    }
    self.fn_trailing(f)
  }

  pub(crate) fn fn_decl(&mut self, f: &Function<'_>) -> R {
    let Some(id) = &f.id else {
      bail!("function declaration without a name");
    };
    if f.declare {
      self.p("declare");
      self.sp();
    }
    if f.r#async {
      self.p("async");
      self.sp();
    }
    self.p("function");
    if f.generator {
      self.p("*");
    }
    self.sp();
    self.name(id.name.as_str());
    self.fn_trailing(f)
  }

  pub(crate) fn class_decl(&mut self, c: &Class<'_>, skip_decorators: bool) -> R {
    let Some(id) = &c.id else {
      bail!("class declaration without a name");
    };
    if c.declare {
      self.p("declare");
      self.sp();
    }
    if !skip_decorators {
      for d in &c.decorators {
        self.decorator(d)?;
      }
    }
    if c.r#abstract {
      self.p("abstract");
      self.sp();
    }
    self.p("class");
    self.sp();
    self.name(id.name.as_str());
    if let Some(tp) = &c.type_parameters {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    self.class_trailing(c)
  }

  pub(crate) fn class_expr(&mut self, c: &Class<'_>) -> R {
    for d in &c.decorators {
      self.decorator(d)?;
    }
    if c.r#abstract {
      self.p("abstract");
      self.sp();
    }
    self.p("class");
    if let Some(id) = &c.id {
      self.sp();
      self.name(id.name.as_str());
    }
    // An anonymous class may have type parameters too (SWC 33 printed them
    // only after a name).
    if let Some(tp) = &c.type_parameters {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    self.class_trailing(c)
  }

  fn class_trailing(&mut self, c: &Class<'_>) -> R {
    if let Some(heritage) = &c.heritage {
      self.sp();
      self.p("extends");
      self.sp();
      self.expr_prec(&heritage.expression, Prec::Postfix)?;
      if let Some(args) = &heritage.type_arguments {
        self.ts_type_args(args, ListFormat::TypeParameters)?;
      }
    }
    if !c.implements.is_empty() {
      self.sp();
      self.p("implements");
      self.sp();
      self.list(&c.implements, ListFormat::ClassHeritageClauses, |p, i| {
        p.ts_type_name_expr(&i.expression);
        if let Some(args) = &i.type_arguments {
          p.ts_type_args(args, ListFormat::TypeParameters)?;
        }
        Ok(())
      })?;
    }
    self.sp();
    self.p("{");
    let members = self.class_members(&c.body);
    self.list(&members, ListFormat::ClassMembers, |p, m| match m {
      Member::Empty => {
        p.p(";");
        Ok(())
      },
      Member::Element(e) => p.class_element(e),
      Member::Gap(range) => {
        if let (Some(src), Some(reuse)) = (p.src, p.reuse) {
          p.w.write(&src[range.clone()]);
          reuse.record(range.clone());
        }
        Ok(())
      },
    })?;
    self.p("}");
    Ok(())
  }

  /// The class elements, with the empty members (`;`) the IR keeps,
  /// recovered from the source when it is known.
  fn class_members<'b, 'a>(&self, body: &'b ClassBody<'a>) -> Vec<Member<'b, 'a>> {
    let mut members = Vec::with_capacity(body.body.len());
    let src = self.src.filter(|_| !super::is_dummy(body.span));
    let mut cursor = body.span.start + 1;
    for element in &body.body {
      let span = element.span();
      if let Some(src) = src {
        self.gap_members(&mut members, src, cursor, span.start);
      }
      members.push(Member::Element(element));
      cursor = span.end;
    }
    if let Some(src) = src {
      self.gap_members(&mut members, src, cursor, body.span.end.saturating_sub(1));
    }
    members
  }

  /// The members in the authored text between two elements: blanked Flow
  /// members to copy back when the printer may (see `PrintOptions::gaps`), and
  /// the empty members its own semicolons write.
  fn gap_members<'b, 'a>(&self, members: &mut Vec<Member<'b, 'a>>, src: &str, from: u32, to: u32) {
    if from > to {
      return;
    }
    match self.gap_runs(src, from as usize, to as usize) {
      Some(runs) if runs.iter().any(|run| matches!(run, Member::Gap(_))) => members.extend(runs),
      _ => push_empty(members, src, from, to, self.comments),
    }
  }

  /// The gap `from..to` as copied runs of blanked text and empty members, when
  /// every significant character is either blanked (inside the allowed gaps) or
  /// an authored `;`.
  fn gap_runs<'b, 'a>(&self, src: &str, from: usize, to: usize) -> Option<Vec<Member<'b, 'a>>> {
    let allowed = self.gaps?;
    self.reuse?;
    let comments = self.comments.unwrap_or(&[]);
    let inside = |at: usize| {
      let at = at as u32;
      allowed.iter().any(|range| range.start <= at && at < range.end)
    };
    let mut out = Vec::new();
    let mut run: Option<std::ops::Range<usize>> = None;
    let mut at = from;
    while at < to.min(src.len()) {
      if let Some(comment) = comments.iter().find(|c| c.start == at) {
        at = comment.end.max(at + 1);
        continue;
      }
      let c = src[at..].chars().next()?;
      let width = c.len_utf8();
      if c.is_whitespace() || c == '\u{feff}' {
        at += width;
        continue;
      }
      if inside(at) {
        match &mut run {
          Some(range) => range.end = at + width,
          None => run = Some(at..at + width),
        }
      } else if c == ';' {
        if let Some(range) = run.take() {
          out.push(Member::Gap(range));
        }
        out.push(Member::Empty);
      } else {
        return None;
      }
      at += width;
    }
    if let Some(range) = run {
      out.push(Member::Gap(range));
    }
    Some(out)
  }

  fn accessibility(&mut self, a: Option<TSAccessibility>) {
    if let Some(a) = a {
      self.p(match a {
        TSAccessibility::Public => "public",
        TSAccessibility::Protected => "protected",
        TSAccessibility::Private => "private",
      });
      self.sp();
    }
  }

  fn class_element(&mut self, e: &ClassElement<'_>) -> R {
    match e {
      ClassElement::StaticBlock(b) => {
        self.p("static");
        // The authored block starts at the `{` after `static`.
        let span = (!super::is_dummy(b.span))
          .then(|| self.after_token(b.span.start + "static".len() as u32, b'{'))
          .flatten()
          .map(|open| oxc_span::Span::new(open - 1, b.span.end));
        self.braced_in(span, &items(&[], &b.body))
      },
      ClassElement::MethodDefinition(m) => self.method(m),
      ClassElement::PropertyDefinition(p) => self.property(p),
      ClassElement::AccessorProperty(a) => {
        self.list(&a.decorators, ListFormat::Decorators, |p, d| p.decorator(d))?;
        self.accessibility(a.accessibility);
        if a.r#static {
          self.p("static");
          self.sp();
        }
        if a.r#type == AccessorPropertyType::TSAbstractAccessorProperty {
          self.p("abstract");
          self.sp();
        }
        if a.r#override {
          self.p("override");
          self.sp();
        }
        self.p("accessor");
        self.sp();
        match &a.key {
          PropertyKey::PrivateIdentifier(id) => self.private_name(id),
          key => self.prop_key(key, a.computed)?,
        }
        if let Some(ty) = &a.type_annotation {
          if a.definite {
            self.p("!");
          }
          self.p(":");
          self.sp();
          self.ts_type_ann(ty)?;
        }
        if let Some(init) = &a.value {
          self.sp();
          self.p("=");
          self.sp();
          self.expr(init)?;
        }
        self.p(";");
        Ok(())
      },
      ClassElement::TSIndexSignature(s) => self.ts_index_signature(s),
    }
  }

  fn method(&mut self, m: &MethodDefinition<'_>) -> R {
    let f = &m.value;
    if m.kind == MethodDefinitionKind::Constructor {
      // The key is checked as the lowering does; the IR prints `constructor`.
      if !matches!(m.key, PropertyKey::PrivateIdentifier(_)) {
        let mut scratch = P {
          w: crate::print_oxc::writer::Writer::new(0, true),
          src: None,
          reuse: None,
          comments: None,
          gaps: None,
        };
        scratch.prop_key(&m.key, m.computed)?;
      }
      self.accessibility(m.accessibility);
      self.p("constructor");
      self.p("(");
      let list = params(&f.params);
      self.list(&list, ListFormat::Parameters, |p, param| {
        p.ctor_param(param)
      })?;
      self.p(")");
      return match &f.body {
        Some(body) => self.function_body(body),
        None => {
          self.p(";");
          Ok(())
        },
      };
    }
    if let PropertyKey::PrivateIdentifier(id) = &m.key {
      // The IR's `PrivateMethod` printed no decorators or modifiers but
      // `static`, which loses the decorators Babel keeps: they are printed
      // as on other methods.
      for d in &m.decorators {
        self.decorator(d)?;
      }
      if m.r#static {
        self.p("static");
        self.sp();
      }
      if m.r#override {
        self.p("override");
        self.sp();
      }
      self.method_key(m.kind, f, |p| {
        p.private_name(id);
        Ok(())
      })?;
      if m.optional {
        self.p("?");
      }
      return self.fn_trailing(f);
    }
    for d in &m.decorators {
      self.decorator(d)?;
    }
    self.accessibility(m.accessibility);
    if m.r#static {
      self.p("static");
      self.sp();
    }
    if m.r#type == MethodDefinitionType::TSAbstractMethodDefinition {
      self.p("abstract");
      self.sp();
    }
    if m.r#override {
      self.p("override");
      self.sp();
    }
    self.method_key(m.kind, f, |p| p.prop_key(&m.key, m.computed))?;
    if m.optional {
      self.p("?");
    }
    if let Some(tp) = &f.type_parameters {
      self.ts_type_param_decl(tp, ListFormat::TypeParameters)?;
    }
    self.fn_params(f)?;
    if let Some(ty) = &f.return_type {
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    match &f.body {
      Some(body) => {
        self.sp();
        self.function_body(body)
      },
      None => {
        self.p(";");
        Ok(())
      },
    }
  }

  /// A constructor parameter: a `TsParamProp` when it has a modifier.
  fn ctor_param(&mut self, param: &ParamRef<'_, '_>) -> R {
    let ParamRef::Item(item) = param else {
      return self.param(param);
    };
    if item.accessibility.is_none() && !item.readonly && !item.r#override {
      return self.param(param);
    }
    let shape_ok = item.initializer.is_some()
      || matches!(
        item.pattern,
        BindingPattern::BindingIdentifier(_) | BindingPattern::AssignmentPattern(_)
      );
    if !shape_ok {
      bail!("parameter property pattern");
    }
    self.list(&item.decorators, ListFormat::Decorators, |p, d| {
      p.decorator(d)
    })?;
    self.accessibility(item.accessibility);
    if item.r#override {
      self.p("override");
      self.sp();
    }
    if item.readonly {
      self.p("readonly");
      self.sp();
    }
    self.param_pat(param)
  }

  fn method_key(
    &mut self,
    kind: MethodDefinitionKind,
    f: &Function<'_>,
    key: impl FnOnce(&mut Self) -> R,
  ) -> R {
    match kind {
      MethodDefinitionKind::Get => {
        self.p("get");
        self.sp();
      },
      MethodDefinitionKind::Set => {
        self.p("set");
        self.sp();
      },
      _ => {
        if f.r#async {
          self.p("async");
          self.sp();
        }
        if f.generator {
          self.p("*");
        }
      },
    }
    key(self)
  }

  fn property(&mut self, prop: &PropertyDefinition<'_>) -> R {
    if let PropertyKey::PrivateIdentifier(id) = &prop.key {
      self.list(&prop.decorators, ListFormat::Decorators, |p, d| {
        p.decorator(d)
      })?;
      self.accessibility(prop.accessibility);
      if prop.r#static {
        self.p("static");
        self.sp();
      }
      if prop.r#override {
        self.p("override");
        self.sp();
      }
      if prop.readonly {
        self.p("readonly");
        self.sp();
      }
      self.private_name(id);
    } else {
      for d in &prop.decorators {
        self.decorator(d)?;
      }
      if prop.declare {
        self.p("declare");
        self.sp();
      }
      self.accessibility(prop.accessibility);
      if prop.r#static {
        self.p("static");
        self.sp();
      }
      if prop.r#type == PropertyDefinitionType::TSAbstractPropertyDefinition {
        self.p("abstract");
        self.sp();
      }
      if prop.r#override {
        self.p("override");
        self.sp();
      }
      if prop.readonly {
        self.p("readonly");
        self.sp();
      }
      self.prop_key(&prop.key, prop.computed)?;
    }
    if prop.optional {
      self.p("?");
    }
    if let Some(ty) = &prop.type_annotation {
      if prop.definite {
        self.p("!");
      }
      self.p(":");
      self.sp();
      self.ts_type_ann(ty)?;
    }
    if let Some(v) = &prop.value {
      self.sp();
      self.p("=");
      self.sp();
      if matches!(v, Expression::SequenceExpression(_)) {
        self.p("(");
        self.expr(v)?;
        self.p(")");
      } else {
        self.expr(v)?;
      }
    }
    self.p(";");
    Ok(())
  }
}

enum Member<'b, 'a> {
  Empty,
  Element(&'b ClassElement<'a>),
  /// Authored text between members the AST lacks (a blanked Flow member),
  /// copied as written.
  Gap(std::ops::Range<usize>),
}

/// Adds an empty member for each `;` in `src[from..to]` (only trivia and
/// semicolons sit between class elements).
fn push_empty(
  members: &mut Vec<Member<'_, '_>>,
  src: &str,
  from: u32,
  to: u32,
  comments: Option<&[std::ops::Range<usize>]>,
) {
  let bytes = src.as_bytes();
  let (mut at, to) = (from as usize, (to as usize).min(bytes.len()));
  while at < to {
    match super::next_non_trivia(src, at, comments) {
      Some(next) if next < to => {
        if bytes[next] == b';' {
          members.push(Member::Empty);
        }
        at = next + src[next..].chars().next().map_or(1, char::len_utf8);
      },
      _ => break,
    }
  }
}

/// Whether a decorator's expression needs `@(...)`: it is not a name, a chain
/// of `.name` members on a name, or a call of such a chain.
fn decorator_needs_parens(e: &Expression<'_>) -> bool {
  fn chain(e: &Expression<'_>) -> bool {
    match e {
      Expression::Identifier(_) => true,
      Expression::StaticMemberExpression(m) => !m.optional && chain(&m.object),
      _ => false,
    }
  }
  match e {
    Expression::CallExpression(c) => {
      c.optional || c.type_arguments.is_some() || !chain(&c.callee)
    },
    e => !chain(e),
  }
}
