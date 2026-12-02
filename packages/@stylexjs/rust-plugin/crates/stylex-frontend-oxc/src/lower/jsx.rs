//! Lowering: JSX.

use oxc_ast::ast;
use swc_core::ecma::ast as ir;
use swc_core::ecma::atoms::{
  AtomStoreCell, Wtf8Atom,
  wtf8::{CodePoint, Wtf8, Wtf8Buf},
};

use super::{LResult, Lowerer};

/// Decodes the JSX character reference at the start of `input`, as SWC's
/// lexer does. Returns the code point and the bytes consumed.
fn decode_entity(input: &str) -> Option<(CodePoint, usize)> {
  let word = input.strip_prefix('&')?;
  if let Some(number) = word.strip_prefix('#') {
    let (digits, radix, prefix_len) = match number.strip_prefix('x') {
      Some(hex) => (hex, 16, 3),
      None => (number, 10, 2),
    };
    let mut value = 0u32;
    for (index, byte) in digits.bytes().enumerate() {
      let digit = match byte {
        b';' if index != 0 => {
          let code_point = CodePoint::from_u32(value)?;
          return Some((code_point, prefix_len + index + 1));
        },
        b'0'..=b'9' => u32::from(byte - b'0'),
        b'a'..=b'f' if radix == 16 => u32::from(byte - b'a') + 10,
        b'A'..=b'F' if radix == 16 => u32::from(byte - b'A') + 10,
        _ => return None,
      };
      value = value.checked_mul(radix)?;
      value = value.checked_add(digit)?;
    }
    return None;
  }
  let end = word
    .bytes()
    .position(|byte| !byte.is_ascii_alphanumeric())?;
  if word.as_bytes()[end] != b';' {
    return None;
  }
  let value = *oxc_syntax::xml_entities::XML_ENTITIES.get(&word[..end])?;
  Some((CodePoint::from_char(value), end + 2))
}

/// JSX text or attribute value with character references decoded.
pub(crate) fn decode_jsx(atoms: &AtomStoreCell, text: &str) -> Wtf8Atom {
  if !text.contains('&') {
    return atoms.wtf8_atom(Wtf8::from_str(text));
  }
  let mut out = Wtf8Buf::new();
  let mut rest = text;
  while let Some(index) = rest.find('&') {
    out.push_str(&rest[..index]);
    rest = &rest[index..];
    match decode_entity(rest) {
      Some((code_point, len)) => {
        out.push(code_point);
        rest = &rest[len..];
      },
      None => {
        out.push_char('&');
        rest = &rest[1..];
      },
    }
  }
  out.push_str(rest);
  atoms.wtf8_atom(&*out)
}

impl Lowerer<'_> {
  fn jsx_ident(&self, id: &ast::JSXIdentifier<'_>) -> ir::IdentName {
    ir::IdentName {
      span: self.span(id.span),
      sym: self.atom(id.name.as_str()),
    }
  }

  fn jsx_namespaced(&self, name: &ast::JSXNamespacedName<'_>) -> ir::JSXNamespacedName {
    ir::JSXNamespacedName {
      span: self.span(name.span),
      ns: self.jsx_ident(&name.namespace),
      name: self.jsx_ident(&name.name),
    }
  }

  fn jsx_member(&self, member: &ast::JSXMemberExpression<'_>) -> ir::JSXMemberExpr {
    let obj = match &member.object {
      ast::JSXMemberExpressionObject::IdentifierReference(id) => {
        ir::JSXObject::Ident(self.ident_ref(id))
      },
      ast::JSXMemberExpressionObject::MemberExpression(inner) => {
        ir::JSXObject::JSXMemberExpr(Box::new(self.jsx_member(inner)))
      },
      ast::JSXMemberExpressionObject::ThisExpression(this) => {
        ir::JSXObject::Ident(self.ident_plain(this.span, "this"))
      },
    };
    ir::JSXMemberExpr {
      span: self.span(member.span),
      obj,
      prop: self.jsx_ident(&member.property),
    }
  }

  fn jsx_element_name(&self, name: &ast::JSXElementName<'_>) -> ir::JSXElementName {
    match name {
      ast::JSXElementName::Identifier(id) => {
        ir::JSXElementName::Ident(self.ident_plain(id.span, id.name.as_str()))
      },
      ast::JSXElementName::IdentifierReference(id) => ir::JSXElementName::Ident(self.ident_ref(id)),
      ast::JSXElementName::NamespacedName(name) => {
        ir::JSXElementName::JSXNamespacedName(self.jsx_namespaced(name))
      },
      ast::JSXElementName::MemberExpression(member) => {
        ir::JSXElementName::JSXMemberExpr(self.jsx_member(member))
      },
      ast::JSXElementName::ThisExpression(this) => {
        ir::JSXElementName::Ident(self.ident_plain(this.span, "this"))
      },
    }
  }

  pub(crate) fn lower_jsx_element(
    &mut self,
    element: &ast::JSXElement<'_>,
  ) -> LResult<ir::JSXElement> {
    let opening = &element.opening_element;
    let mut attrs = Vec::with_capacity(opening.attributes.len());
    for attr in &opening.attributes {
      attrs.push(match attr {
        ast::JSXAttributeItem::Attribute(attr) => ir::JSXAttrOrSpread::JSXAttr(ir::JSXAttr {
          span: self.span(attr.span),
          name: match &attr.name {
            ast::JSXAttributeName::Identifier(id) => ir::JSXAttrName::Ident(self.jsx_ident(id)),
            ast::JSXAttributeName::NamespacedName(name) => {
              ir::JSXAttrName::JSXNamespacedName(self.jsx_namespaced(name))
            },
          },
          value: match &attr.value {
            None => None,
            Some(value) => Some(self.lower_jsx_attr_value(value)?),
          },
        }),
        ast::JSXAttributeItem::SpreadAttribute(spread) => {
          let dots = self.expect_token_after(spread.span.start + 1, "...", spread.span)?;
          ir::JSXAttrOrSpread::SpreadElement(ir::SpreadElement {
            dot3_token: self.span(dots),
            expr: self.lower_box_expr(&spread.argument)?,
          })
        },
      });
    }
    let opening_ir = ir::JSXOpeningElement {
      name: self.jsx_element_name(&opening.name),
      span: self.span(opening.span),
      attrs,
      self_closing: element.closing_element.is_none(),
      type_args: match self.lower_type_args_opt(opening.type_arguments.as_deref())? {
        Some(args) => Some(args),
        None => self.flow_type_args_after(oxc_span::GetSpan::span(&opening.name).end),
      },
    };
    let children = self.lower_jsx_children(&element.children)?;
    let closing = element
      .closing_element
      .as_ref()
      .map(|closing| ir::JSXClosingElement {
        span: self.span(closing.span),
        name: self.jsx_element_name(&closing.name),
      });
    Ok(ir::JSXElement {
      span: self.span(element.span),
      opening: opening_ir,
      children,
      closing,
    })
  }

  fn lower_jsx_attr_value(
    &mut self,
    value: &ast::JSXAttributeValue<'_>,
  ) -> LResult<ir::JSXAttrValue> {
    Ok(match value {
      ast::JSXAttributeValue::StringLiteral(lit) => {
        self.jsx_string_ends.borrow_mut().insert(lit.span.end);
        let raw = self.text(lit.span);
        let inner = &raw[1..raw.len().saturating_sub(1).max(1)];
        // SWC's `read_jsx_str` appends `\r\n` for a CRLF and then reads the
        // `\n` again, so its value holds `\r\n\n`.
        let inner: std::borrow::Cow<'_, str> = if inner.contains("\r\n") {
          inner.replace("\r\n", "\r\n\n").into()
        } else {
          inner.into()
        };
        ir::JSXAttrValue::Str(ir::Str {
          span: self.span(lit.span),
          value: decode_jsx(&self.atoms, &inner),
          raw: Some(self.atom(raw)),
        })
      },
      ast::JSXAttributeValue::ExpressionContainer(container) => {
        ir::JSXAttrValue::JSXExprContainer(self.lower_jsx_container(container)?)
      },
      ast::JSXAttributeValue::Element(element) => {
        ir::JSXAttrValue::JSXElement(Box::new(self.lower_jsx_element(element)?))
      },
      ast::JSXAttributeValue::Fragment(fragment) => {
        ir::JSXAttrValue::JSXFragment(self.lower_jsx_fragment(fragment)?)
      },
    })
  }

  fn lower_jsx_container(
    &mut self,
    container: &ast::JSXExpressionContainer<'_>,
  ) -> LResult<ir::JSXExprContainer> {
    Ok(ir::JSXExprContainer {
      span: self.span(container.span),
      expr: match &container.expression {
        // SWC places the empty expression at the closing `}`.
        ast::JSXExpression::EmptyExpression(_) => ir::JSXExpr::JSXEmptyExpr(ir::JSXEmptyExpr {
          span: self.span_of(container.span.end - 1, container.span.end - 1),
        }),
        expr => ir::JSXExpr::Expr(self.lower_box_expr(expr.to_expression())?),
      },
    })
  }

  fn lower_jsx_children(
    &mut self,
    children: &[ast::JSXChild<'_>],
  ) -> LResult<Vec<ir::JSXElementChild>> {
    let mut out = Vec::with_capacity(children.len());
    for child in children {
      out.push(match child {
        ast::JSXChild::Text(text) => {
          let raw = self.text(text.span);
          ir::JSXElementChild::JSXText(ir::JSXText {
            span: self.span(text.span),
            value: decode_jsx(&self.atoms, raw),
            raw: self.atom(raw),
          })
        },
        ast::JSXChild::Element(element) => {
          ir::JSXElementChild::JSXElement(Box::new(self.lower_jsx_element(element)?))
        },
        ast::JSXChild::Fragment(fragment) => {
          ir::JSXElementChild::JSXFragment(self.lower_jsx_fragment(fragment)?)
        },
        ast::JSXChild::ExpressionContainer(container) => {
          ir::JSXElementChild::JSXExprContainer(self.lower_jsx_container(container)?)
        },
        ast::JSXChild::Spread(spread) => ir::JSXElementChild::JSXSpreadChild(ir::JSXSpreadChild {
          span: self.span(spread.span),
          expr: self.lower_box_expr(&spread.expression)?,
        }),
      });
    }
    Ok(out)
  }

  pub(crate) fn lower_jsx_fragment(
    &mut self,
    fragment: &ast::JSXFragment<'_>,
  ) -> LResult<ir::JSXFragment> {
    Ok(ir::JSXFragment {
      span: self.span(fragment.span),
      opening: ir::JSXOpeningFragment {
        span: self.span(fragment.opening_fragment.span),
      },
      children: self.lower_jsx_children(&fragment.children)?,
      closing: ir::JSXClosingFragment {
        span: self.span(fragment.closing_fragment.span),
      },
    })
  }
}
