//! JSX.

use oxc_ast::ast::*;

use super::list::ListFormat;
use super::{P, R};

impl P<'_> {
  pub(crate) fn jsx_element(&mut self, n: &JSXElement<'_>) -> R {
    let o = &n.opening_element;
    self.p("<");
    self.jsx_element_name(&o.name);
    if let Some(args) = &o.type_arguments {
      self.ts_type_args(args, ListFormat::TypeParameters)?;
    }
    if !o.attributes.is_empty() {
      self.sp();
      self.list(&o.attributes, ListFormat::JsxElementAttributes, |p, a| {
        p.jsx_attr_item(a)
      })?;
    }
    if n.closing_element.is_none() {
      self.p("/");
    }
    self.p(">");
    self.list(
      &n.children,
      ListFormat::JsxElementOrFragmentChildren,
      |p, c| p.jsx_child(c),
    )?;
    if let Some(closing) = &n.closing_element {
      self.p("</");
      self.jsx_element_name(&closing.name);
      self.p(">");
    }
    Ok(())
  }

  pub(crate) fn jsx_fragment(&mut self, n: &JSXFragment<'_>) -> R {
    self.p("<>");
    self.list(
      &n.children,
      ListFormat::JsxElementOrFragmentChildren,
      |p, c| p.jsx_child(c),
    )?;
    self.p("</>");
    Ok(())
  }

  fn jsx_element_name(&mut self, n: &JSXElementName<'_>) {
    match n {
      JSXElementName::Identifier(i) => self.name(i.name.as_str()),
      JSXElementName::IdentifierReference(i) => self.name(i.name.as_str()),
      JSXElementName::NamespacedName(n) => self.jsx_namespaced_name(n),
      JSXElementName::MemberExpression(m) => self.jsx_member(m),
      JSXElementName::ThisExpression(_) => self.p("this"),
    }
  }

  fn jsx_member(&mut self, m: &JSXMemberExpression<'_>) {
    match &m.object {
      JSXMemberExpressionObject::IdentifierReference(i) => self.name(i.name.as_str()),
      JSXMemberExpressionObject::MemberExpression(m) => self.jsx_member(m),
      JSXMemberExpressionObject::ThisExpression(_) => self.p("this"),
    }
    self.p(".");
    self.name(m.property.name.as_str());
  }

  fn jsx_namespaced_name(&mut self, n: &JSXNamespacedName<'_>) {
    self.name(n.namespace.name.as_str());
    self.p(":");
    self.name(n.name.name.as_str());
  }

  pub(crate) fn jsx_attr_item(&mut self, a: &JSXAttributeItem<'_>) -> R {
    match a {
      JSXAttributeItem::Attribute(a) => self.jsx_attr(a),
      JSXAttributeItem::SpreadAttribute(s) => {
        self.p("{");
        self.p("...");
        self.expr(&s.argument)?;
        self.p("}");
        Ok(())
      },
    }
  }

  fn jsx_attr(&mut self, a: &JSXAttribute<'_>) -> R {
    match &a.name {
      JSXAttributeName::Identifier(i) => self.name(i.name.as_str()),
      JSXAttributeName::NamespacedName(n) => self.jsx_namespaced_name(n),
    }
    if let Some(value) = &a.value {
      self.p("=");
      match value {
        JSXAttributeValue::StringLiteral(s) => self.str_lit(s),
        JSXAttributeValue::ExpressionContainer(c) => self.jsx_expr_container(c)?,
        JSXAttributeValue::Element(e) => self.jsx_element(e)?,
        JSXAttributeValue::Fragment(f) => self.jsx_fragment(f)?,
      }
    }
    Ok(())
  }

  fn jsx_expr_container(&mut self, c: &JSXExpressionContainer<'_>) -> R {
    self.p("{");
    match &c.expression {
      JSXExpression::EmptyExpression(_) => {},
      e => self.expr(e.to_expression())?,
    }
    self.p("}");
    Ok(())
  }

  fn jsx_child(&mut self, c: &JSXChild<'_>) -> R {
    match c {
      JSXChild::Element(e) => self.jsx_element(e),
      JSXChild::ExpressionContainer(c) => self.jsx_expr_container(c),
      JSXChild::Fragment(f) => self.jsx_fragment(f),
      JSXChild::Spread(s) => {
        self.p("{");
        self.p("...");
        self.expr(&s.expression)?;
        self.p("}");
        Ok(())
      },
      JSXChild::Text(t) => {
        match &t.raw {
          Some(raw) => self.p(raw.as_str()),
          None => self.p(t.value.as_str()),
        }
        Ok(())
      },
    }
  }
}
