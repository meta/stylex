//! JSX.

use anyhow::bail;
use swc_core::ecma::ast::*;

use super::{Emitter, R};

impl Emitter {
  pub(crate) fn jsx_element(&mut self, n: &JSXElement) -> R {
    let o = &n.opening;
    self.p("<");
    self.jsx_element_name(&o.name)?;
    if let Some(args) = &o.type_args {
      self.ts_type_args(args, ListFormat::TypeParameters)?;
    }
    if !o.attrs.is_empty() {
      self.sp();
      self.list(&o.attrs, ListFormat::JsxElementAttributes, |e, a| {
        e.jsx_attr_or_spread(a)
      })?;
    }
    if o.self_closing {
      self.p("/");
    }
    self.p(">");
    self.list(
      &n.children,
      ListFormat::JsxElementOrFragmentChildren,
      |e, c| e.jsx_child(c),
    )?;
    if let Some(closing) = &n.closing {
      self.p("</");
      self.jsx_element_name(&closing.name)?;
      self.p(">");
    }
    Ok(())
  }

  pub(crate) fn jsx_fragment(&mut self, n: &JSXFragment) -> R {
    self.p("<>");
    self.list(
      &n.children,
      ListFormat::JsxElementOrFragmentChildren,
      |e, c| e.jsx_child(c),
    )?;
    self.p("</>");
    Ok(())
  }

  fn jsx_element_name(&mut self, n: &JSXElementName) -> R {
    match n {
      JSXElementName::Ident(i) => self.ident(i),
      JSXElementName::JSXMemberExpr(m) => self.jsx_member(m)?,
      JSXElementName::JSXNamespacedName(n) => self.jsx_namespaced_name(n),
      #[allow(unreachable_patterns)]
      _ => bail!("unknown JSX element name"),
    }
    Ok(())
  }

  pub(crate) fn jsx_member(&mut self, m: &JSXMemberExpr) -> R {
    match &m.obj {
      JSXObject::Ident(i) => self.ident(i),
      JSXObject::JSXMemberExpr(m) => self.jsx_member(m)?,
      #[allow(unreachable_patterns)]
      _ => bail!("unknown JSX object"),
    }
    self.p(".");
    self.ident_name(&m.prop);
    Ok(())
  }

  pub(crate) fn jsx_namespaced_name(&mut self, n: &JSXNamespacedName) {
    self.ident_name(&n.ns);
    self.p(":");
    self.ident_name(&n.name);
  }

  pub(crate) fn jsx_attr_or_spread(&mut self, a: &JSXAttrOrSpread) -> R {
    match a {
      JSXAttrOrSpread::JSXAttr(a) => self.jsx_attr(a),
      JSXAttrOrSpread::SpreadElement(s) => {
        self.p("{");
        self.p("...");
        self.expr(&s.expr)?;
        self.p("}");
        Ok(())
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown JSX attribute"),
    }
  }

  pub(crate) fn jsx_attr(&mut self, a: &JSXAttr) -> R {
    match &a.name {
      JSXAttrName::Ident(i) => self.ident_name(i),
      JSXAttrName::JSXNamespacedName(n) => self.jsx_namespaced_name(n),
      #[allow(unreachable_patterns)]
      _ => bail!("unknown JSX attribute name"),
    }
    if let Some(value) = &a.value {
      self.p("=");
      match value {
        JSXAttrValue::Str(s) => self.str_lit(s),
        JSXAttrValue::JSXExprContainer(c) => self.jsx_expr_container(c)?,
        JSXAttrValue::JSXElement(e) => self.jsx_element(e)?,
        JSXAttrValue::JSXFragment(f) => self.jsx_fragment(f)?,
        #[allow(unreachable_patterns)]
        _ => bail!("unknown JSX attribute value"),
      }
    }
    Ok(())
  }

  fn jsx_expr_container(&mut self, c: &JSXExprContainer) -> R {
    self.p("{");
    match &c.expr {
      JSXExpr::Expr(e) => self.expr(e)?,
      JSXExpr::JSXEmptyExpr(_) => {},
      #[allow(unreachable_patterns)]
      _ => bail!("unknown JSX expression"),
    }
    self.p("}");
    Ok(())
  }

  fn jsx_child(&mut self, c: &JSXElementChild) -> R {
    match c {
      JSXElementChild::JSXElement(e) => self.jsx_element(e),
      JSXElementChild::JSXExprContainer(c) => self.jsx_expr_container(c),
      JSXElementChild::JSXFragment(f) => self.jsx_fragment(f),
      JSXElementChild::JSXSpreadChild(s) => {
        self.p("{");
        self.p("...");
        self.expr(&s.expr)?;
        self.p("}");
        Ok(())
      },
      JSXElementChild::JSXText(t) => {
        self.p(&t.raw);
        Ok(())
      },
      #[allow(unreachable_patterns)]
      _ => bail!("unknown JSX child"),
    }
  }
}
