//! Unit tests of the oxc splice emitter (`stylex_frontend_oxc::emit`). The
//! parity check against today's IR emitter is the shadow run (the root
//! crate's `STYLEX_SHADOW_OXC_EMIT`).

use oxc_allocator::{Allocator, Vec as AVec};
use oxc_ast::ast::*;
use oxc_ast::builder::AstBuilder;
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, SPAN, SourceType, Span};
use oxc_syntax::number::NumberBase;
use stylex_frontend_oxc::emit::{self, Edit, EmitOptions, check_output};

fn parse<'a>(alloc: &'a Allocator, source: &'a str) -> Program<'a> {
  oxc_parser::Parser::new(alloc, source, SourceType::mjs().with_jsx(true))
    .with_options(oxc_parser::ParseOptions {
      enable_ident_hashes: true,
      ..stylex_frontend_oxc::testing::parse_options()
    })
    .parse()
    .program
}

/// The first expression in `program` whose source text is `text`.
fn find<'b, 'a>(program: &'b Program<'a>, text: &str) -> &'b Expression<'a> {
  struct F<'t, 'a> {
    source: &'a str,
    text: &'t str,
    found: Option<*const Expression<'a>>,
  }
  impl<'a> Visit<'a> for F<'_, 'a> {
    fn visit_expression(&mut self, it: &Expression<'a>) {
      let span = it.span();
      if self.found.is_none() && &self.source[span.start as usize..span.end as usize] == self.text {
        self.found = Some(std::ptr::from_ref(it));
        return;
      }
      walk::walk_expression(self, it);
    }
  }
  let mut f = F {
    source: program.source_text,
    text,
    found: None,
  };
  f.visit_program(program);
  unsafe { &*f.found.expect("expression") }
}

fn options() -> EmitOptions<'static> {
  EmitOptions {
    source_map: true,
    file_name: "a.js",
  }
}

fn string<'a>(ast: &AstBuilder<'a>, value: &'a str) -> Expression<'a> {
  Expression::new_string_literal(SPAN, value, None, ast)
}

#[test]
fn replaces_an_expression_and_maps_it() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const a = stylex.props(styles.root);\nfoo();\n";
  let program = parse(&alloc, source);
  let old = find(&program, "stylex.props(styles.root)");
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr {
      old,
      new: string(&ast, "x1"),
    }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const a = (\"x1\");\nfoo();\n");
  let map = out.map.unwrap();
  // Identity up to the edit, one segment for the inserted text, identity
  // again from the end of the replaced range.
  assert_eq!(
    map.mappings,
    "AAAA,CAAC,CAAC,CAAC,CAAC,CAAC,CAAC,CAAC,CAAC,CAAC,CAAC,MAAyB,CAAC;AACpC,CAAC,CAAC,CAAC,CAAC,CAAC,CAAC;AACN"
  );
  assert!(
    map
      .to_json()
      .starts_with("{\"version\":3,\"file\":\"a.js\",\"sources\":[\"a.js\"]")
  );
}

#[test]
fn keeps_authored_arguments_and_reuses_source() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  // The second argument is rewritten, the first kept: only it is printed.
  let source = "f(  a ,  b  );";
  let program = parse(&alloc, source);
  let old = find(&program, "f(  a ,  b  )");
  let Expression::CallExpression(call) = old else {
    panic!()
  };
  let mut args = AVec::new_in(&&alloc);
  args.push(Argument::from(oxc_allocator::CloneIn::clone_in(
    call.arguments[0].to_expression(),
    &alloc,
  )));
  args.push(Argument::from(Expression::new_numeric_literal(
    SPAN,
    2.0,
    None,
    NumberBase::Decimal,
    &ast,
  )));
  let new = Expression::new_call_expression(
    call.span,
    oxc_allocator::CloneIn::clone_in(&call.callee, &alloc),
    None,
    args,
    false,
    &ast,
  );
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "f(  a ,  (2)  );");

  // A generated wrapper around an authored subtree copies it.
  let old = find(&program, "f(  a ,  b  )");
  let inner = oxc_allocator::CloneIn::clone_in(old, &alloc);
  let mut wrap = AVec::new_in(&&alloc);
  wrap.push(Argument::from(inner));
  let new = Expression::new_call_expression(
    SPAN,
    Expression::new_identifier(SPAN, "g", &ast),
    None,
    wrap,
    false,
    &ast,
  );
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "(g(f(  a ,  b  )));");
}

#[test]
fn inserts_and_removes_statements_with_the_asi_guard() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "import x from 'x'\nconst a = 1\n// keep\nremoved()\nlast()\n";
  let program = parse(&alloc, source);
  let removed = program.body[2].span();
  let import = oxc_parser::Parser::new(
    &alloc,
    "import * as stylex from '@stylexjs/stylex';",
    SourceType::mjs(),
  )
  .parse()
  .program
  .body
  .into_iter()
  .next()
  .unwrap();
  // Generated (dummy span) copy of the import.
  let mut import = import;
  struct Dummy;
  impl<'a> oxc_ast_visit::VisitMut<'a> for Dummy {
    fn visit_span(&mut self, span: &mut Span) {
      *span = SPAN;
    }
    fn visit_string_literal(&mut self, it: &mut StringLiteral<'a>) {
      it.span = SPAN;
      it.raw = None;
    }
  }
  oxc_ast_visit::VisitMut::visit_statement(&mut Dummy, &mut import);
  let _ = &ast;
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![
      Edit::InsertItems {
        at: program.body[1].span().start,
        items: vec![import],
      },
      Edit::RemoveItem { span: removed },
    ],
    options(),
  )
  .unwrap();
  assert_eq!(
    out.code,
    "import x from 'x'\n\nimport * as stylex from \"@stylexjs/stylex\";\n\nconst a = 1\n// keep\n\nlast()\n"
  );
  assert!(!out.unguided);

  // A replacement that starts with `(` after a statement without `;`.
  let program = parse(&alloc, "a = b\nc.d\n");
  let old = find(&program, "c.d");
  let out = emit::emit(
    &alloc,
    program.source_text,
    &program,
    vec![Edit::ReplaceExpr {
      old,
      new: string(&ast, "x"),
    }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "a = b;\n(\"x\")\n");
}

#[test]
fn rewrites_jsx_attributes_in_place() {
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "<div id=\"a\" {...stylex.props(s.root)} />;";
  let program = parse(&alloc, source);
  struct O<'a>(Option<*const JSXOpeningElement<'a>>);
  impl<'a> Visit<'a> for O<'a> {
    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
      self.0 = Some(std::ptr::from_ref(it));
    }
  }
  let mut o = O(None);
  o.visit_program(&program);
  let old: &JSXOpeningElement = unsafe { &*o.0.unwrap() };
  let mut attrs = AVec::new_in(&&alloc);
  attrs.push(oxc_allocator::CloneIn::clone_in(&old.attributes[0], &alloc));
  attrs.push(JSXAttributeItem::Attribute(JSXAttribute::boxed(
    SPAN,
    JSXAttributeName::Identifier(oxc_allocator::Box::new_in(
      JSXIdentifier::new(SPAN, "className", &ast),
      &&alloc,
    )),
    Some(JSXAttributeValue::StringLiteral(
      oxc_allocator::Box::new_in(StringLiteral::new(SPAN, "x1", None, &ast), &&alloc),
    )),
    &ast,
  )));
  let new = JSXOpeningElement::new(
    old.span,
    oxc_allocator::CloneIn::clone_in(&old.name, &alloc),
    None,
    attrs,
    &ast,
  );
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceJsxOpening { old, new }],
    options(),
  )
  .unwrap();
  // The spread is removed in place; the new attribute goes before `/>`.
  assert_eq!(out.code, "<div id=\"a\"   className=\"x1\" />;");
}

#[test]
fn output_check_compares_ignoring_spans_and_parentheses() {
  let alloc = Allocator::default();
  let expected = parse(&alloc, "const a = (1 + 2) * 3; f(x);");
  check_output("const a = (1+2)*3\nf((x))", SourceType::mjs(), &expected).unwrap();
  assert!(check_output("const a = 1 + 2 * 3; f(x);", SourceType::mjs(), &expected).is_err());
  assert!(check_output("const a = (1 + 2) * 3;", SourceType::mjs(), &expected).is_err());
}

#[test]
fn source_map_matches_the_ir_writer() {
  // The writer's own cases: an identity chunk with CRLF and a surrogate pair,
  // and an insertion mapped to the start of the replaced range.
  let source = "a\r\nb😀c\n";
  // Replace the emoji (bytes 4..8).
  let edits = vec![emit::TextEdit {
    start: 4,
    end: 8,
    new_text: "XY\nZ".into(),
  }];
  let out = emit::apply_text_edits(source, "m.js", edits, true).unwrap();
  assert_eq!(out.code, "a\r\nbXY\nZc\n");
  // CR is a generated column; the split CRLF is one original line break.
  assert_eq!(
    out.map.unwrap().mappings,
    "AAAA,CAAC,CACD;AAAA,CAAC;AAAA,CAAE,CAAC;AACJ"
  );
}

/// `new` is `<copy of old> != null ? <copy of old> : undefined`, built from
/// clones of the authored node at `text` (spans and context cells kept).
fn guard_of<'a>(alloc: &'a Allocator, old: &Expression<'a>) -> Expression<'a> {
  use oxc_allocator::CloneIn;
  let ast = AstBuilder::new(alloc);
  let test = Expression::new_binary_expression(
    SPAN,
    old.clone_in_with_semantic_ids(alloc),
    oxc_syntax::operator::BinaryOperator::Inequality,
    Expression::new_null_literal(SPAN, &ast),
    &ast,
  );
  Expression::new_conditional_expression(
    SPAN,
    test,
    old.clone_in_with_semantic_ids(alloc),
    Expression::new_identifier(SPAN, "undefined", &ast),
    &ast,
  )
}

#[test]
fn a_copied_operand_keeps_its_parentheses() {
  // Found by the shadow run: a copied `a || b` on the left of `!=` was
  // printed as part of the binary chain, without parentheses.
  let alloc = Allocator::default();
  let source = "x = { c: color || 'red' };";
  let program = parse(&alloc, source);
  let old = find(&program, "color || 'red'");
  let new = guard_of(&alloc, old);
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new }],
    options(),
  )
  .unwrap();
  assert_eq!(
    out.code,
    "x = { c: ((color || 'red') != null ? color || 'red' : undefined) };"
  );
}

#[test]
fn a_shorthand_name_is_not_copied() {
  // The IR keeps `{ color }` as a shorthand property, not an expression,
  // so a copy of the name is printed.
  let alloc = Allocator::default();
  let source = "x = { color };";
  let program = parse(&alloc, source);
  let Statement::ExpressionStatement(stmt) = &program.body[0] else {
    panic!()
  };
  let Expression::AssignmentExpression(assign) = &stmt.expression else {
    panic!()
  };
  let old = &assign.right;
  let ObjectPropertyKind::ObjectProperty(prop) = &{
    let Expression::ObjectExpression(o) = old else {
      panic!()
    };
    o
  }
  .properties[0] else {
    panic!()
  };
  let new = guard_of(&alloc, &prop.value);
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "x = (color != null ? color : undefined);");
}

#[test]
fn identifiers_compare_by_context() {
  use oxc_allocator::CloneIn;
  use oxc_syntax::reference::ReferenceId;
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "f(width + 100);";
  let program = parse(&alloc, source);
  let set = |e: &Expression<'_>, ctxt: usize| {
    struct Cells(usize);
    impl<'a> Visit<'a> for Cells {
      fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        it.reference_id.set(Some(ReferenceId::from_usize(self.0)));
      }
    }
    Cells(ctxt).visit_expression(e);
  };
  let whole = find(&program, "f(width + 100)");
  set(whole, 3);
  let arg = find(&program, "width + 100");
  // `g(<copy of the argument>)` replaces the call.
  let wrap = |ctxt: Option<usize>| {
    let copy = arg.clone_in_with_semantic_ids(&alloc);
    if let Some(ctxt) = ctxt {
      set(&copy, ctxt);
    }
    let mut args = AVec::new_in(&&alloc);
    args.push(Argument::from(copy));
    Expression::new_call_expression(
      SPAN,
      Expression::new_identifier(SPAN, "g", &ast),
      None,
      args,
      false,
      &ast,
    )
  };
  // Same context: the authored text is copied (bare in an argument slot).
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr {
      old: whole,
      new: wrap(None),
    }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "(g(width + 100));");
  // Another context: the name is printed, the literal still copied.
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr {
      old: whole,
      new: wrap(Some(7)),
    }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "(g(width + (100)));");
}
