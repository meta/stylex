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
    gaps: None,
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

#[test]
fn a_key_that_becomes_computed_is_printed() {
  // Review: `{ "__proto__": p }` and `{ ["__proto__"]: p }` differ; the
  // value-only rule must not apply when `computed` changes.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let source = "const x = { \"__proto__\": p };";
  let program = parse(&alloc, source);
  let old = find(&program, "{ \"__proto__\": p }");
  let mut new = old.clone_in_with_semantic_ids(&alloc);
  let Expression::ObjectExpression(object) = &mut new else {
    panic!()
  };
  let ObjectPropertyKind::ObjectProperty(prop) = &mut object.properties[0] else {
    panic!()
  };
  prop.computed = true;
  let expected = new.clone_in(&alloc);
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new }],
    options(),
  )
  .unwrap();
  assert!(out.code.contains('['), "{}", out.code);
  let mut rewritten = parse(&alloc, source);
  let Statement::VariableDeclaration(decl) = &mut rewritten.body[0] else {
    panic!()
  };
  decl.declarations[0].init = Some(expected);
  check_output(&out.code, SourceType::mjs(), &rewritten).unwrap();
}

#[test]
fn copied_operands_of_members_and_new_match_the_ir() {
  // Review: a copied `a + b` as a member object was grouped twice, and as a
  // `new` argument it lost the argument-slot rule.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const x = a + b;";
  let program = parse(&alloc, source);
  let old = find(&program, "a + b");
  let member = Expression::StaticMemberExpression(oxc_allocator::Box::new_in(
    StaticMemberExpression::new(
      SPAN,
      old.clone_in_with_semantic_ids(&alloc),
      IdentifierName::new(SPAN, "x", &ast),
      false,
      &ast,
    ),
    &&alloc,
  ));
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new: member }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const x = ((a + b).x);");
  let mut args = AVec::new_in(&&alloc);
  args.push(Argument::from(old.clone_in_with_semantic_ids(&alloc)));
  let new = Expression::new_new_expression(
    SPAN,
    Expression::new_identifier(SPAN, "C", &ast),
    None,
    args,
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
  assert_eq!(out.code, "const x = (new C(a + b));");
}

#[test]
fn list_edits_keep_the_directive_prologue() {
  // Review: inserting before or removing a directive changes strict mode;
  // the IR planner refuses both.
  let alloc = Allocator::default();
  let source = "\"use strict\"; foo();";
  let program = parse(&alloc, source);
  let stmt = oxc_parser::Parser::new(&alloc, "const inserted = 1;", SourceType::mjs())
    .parse()
    .program
    .body
    .into_iter()
    .next()
    .unwrap();
  let insert = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::InsertItems {
      at: 0,
      items: vec![stmt],
    }],
    options(),
  );
  assert!(insert.is_err());
  let remove = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::RemoveItem {
      span: program.directives[0].span,
    }],
    options(),
  );
  assert!(remove.is_err());
  // Removing the statements before a string would make it a directive.
  let source = "foo(); 'x';";
  let program = parse(&alloc, source);
  let remove = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::RemoveItem {
      span: program.body[0].span(),
    }],
    options(),
  );
  assert!(remove.is_err());
}

#[test]
fn annotations_away_from_the_edits_stay() {
  // Review: an unrelated `/*#__PURE__*/` must not block an edit.
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const keep = /*#__PURE__*/ f(); const x = old();";
  let program = parse(&alloc, source);
  let old = find(&program, "old()");
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr {
      old,
      new: string(&ast, "v"),
    }],
    options(),
  )
  .unwrap();
  assert_eq!(
    out.code,
    "const keep = /*#__PURE__*/ f(); const x = (\"v\");"
  );
}

#[test]
fn an_edited_target_loses_its_annotation() {
  // The IR rule: an annotation whose target an edit touches loses its
  // marker (the comment goes when nothing else is in it).
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const a = /*#__PURE__*/ f(x); const b = /* keep #__PURE__ */ g(y);";
  let program = parse(&alloc, source);
  let x = find(&program, "x");
  let y = find(&program, "y");
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![
      Edit::ReplaceExpr {
        old: x,
        new: string(&ast, "v"),
      },
      Edit::ReplaceExpr {
        old: y,
        new: string(&ast, "w"),
      },
    ],
    options(),
  )
  .unwrap();
  assert_eq!(
    out.code,
    "const a =  f((\"v\")); const b = /* keep  */ g((\"w\"));"
  );
}

#[test]
fn a_copied_new_keeps_its_parentheses() {
  // Re-review: a copied `new C` as a member object or callee was printed
  // through the `new` path, without the copy's parentheses.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const x = new C;";
  let program = parse(&alloc, source);
  let old = find(&program, "new C");
  let member = Expression::StaticMemberExpression(oxc_allocator::Box::new_in(
    StaticMemberExpression::new(
      SPAN,
      old.clone_in_with_semantic_ids(&alloc),
      IdentifierName::new(SPAN, "x", &ast),
      false,
      &ast,
    ),
    &&alloc,
  ));
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new: member }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const x = ((new C).x);");
  let call = Expression::new_call_expression(
    SPAN,
    old.clone_in_with_semantic_ids(&alloc),
    None,
    AVec::new_in(&&alloc),
    false,
    &ast,
  );
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new: call }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const x = ((new C)());");
}

#[test]
fn bodies_with_comments_are_planned_by_statement() {
  // Re-review: the IR plans a retained function or block-arrow body with
  // comments statement by statement.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  for source in [
    "const f = function() { /* keep */ return old(); };",
    "const f = () => { /* keep */ return old(); };",
  ] {
    let program = parse(&alloc, source);
    let Statement::VariableDeclaration(decl) = &program.body[0] else {
      panic!()
    };
    let old = decl.declarations[0].init.as_ref().unwrap();
    let mut new = old.clone_in_with_semantic_ids(&alloc);
    let body: &mut FunctionBody = match &mut new {
      Expression::FunctionExpression(f) => f.body.as_mut().unwrap(),
      Expression::ArrowFunctionExpression(a) => match &mut a.body {
        ArrowFunctionBody::FunctionBody(body) => body,
        _ => panic!(),
      },
      _ => panic!(),
    };
    let Statement::ReturnStatement(ret) = &mut body.statements[0] else {
      panic!()
    };
    ret.argument = Some(string(&ast, "v"));
    let out = emit::emit(
      &alloc,
      source,
      &program,
      vec![Edit::ReplaceExpr { old, new }],
      options(),
    )
    .unwrap();
    assert_eq!(out.code, source.replace("old()", "(\"v\")"));
  }
}

#[test]
fn optional_calls_are_not_annotation_targets() {
  // Re-review: the IR targets `CallExpr`, not optional calls (`OptCall`).
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const x = /*#__PURE__*/ f?.(old());";
  let program = parse(&alloc, source);
  let old = find(&program, "old()");
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr {
      old,
      new: string(&ast, "v"),
    }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const x = /*#__PURE__*/ f?.((\"v\"));");
}

#[test]
fn a_call_before_the_optional_link_is_a_target() {
  // Re-review 3: in `f(old())?.y` the call is an ordinary IR `CallExpr`.
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const x = /*#__PURE__*/ f(old())?.y;";
  let program = parse(&alloc, source);
  let old = find(&program, "old()");
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr {
      old,
      new: string(&ast, "v"),
    }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const x =  f((\"v\"))?.y;");
}

#[test]
fn a_changed_this_parameter_is_refused() {
  // Re-review 3: the header guard must cover `this` parameters.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let source = "const f = function(this: A) { /* keep */ return x; };";
  let program = oxc_parser::Parser::new(&alloc, source, SourceType::ts())
    .with_options(oxc_parser::ParseOptions {
      enable_ident_hashes: true,
      ..stylex_frontend_oxc::testing::parse_options()
    })
    .parse()
    .program;
  let Statement::VariableDeclaration(decl) = &program.body[0] else {
    panic!()
  };
  let old = decl.declarations[0].init.as_ref().unwrap();
  let mut new = old.clone_in_with_semantic_ids(&alloc);
  let Expression::FunctionExpression(f) = &mut new else {
    panic!()
  };
  let this = f.this_param.as_mut().unwrap();
  let TSType::TSTypeReference(r) = &mut this.type_annotation.as_mut().unwrap().type_annotation
  else {
    panic!()
  };
  let TSTypeName::IdentifierReference(id) = &mut r.type_name else {
    panic!()
  };
  id.name = "B".into();
  assert!(
    emit::emit(
      &alloc,
      source,
      &program,
      vec![Edit::ReplaceExpr { old, new }],
      options()
    )
    .is_err()
  );
}

#[test]
fn optional_links_are_not_copied_as_prefixes() {
  // Review 4: `obj?.foo` inside a chain is an optional link (the IR's
  // `OptChain`); copying it as `(obj?.foo)` would stop short-circuiting.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let source = "const x = obj?.foo.bar;";
  let program = parse(&alloc, source);
  let old = find(&program, "obj?.foo.bar");
  let mut new = old.clone_in_with_semantic_ids(&alloc);
  let Expression::ChainExpression(chain) = &mut new else {
    panic!()
  };
  let ChainElement::StaticMemberExpression(member) = &mut chain.expression else {
    panic!()
  };
  member.property.name = "baz".into();
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const x = ((obj)?.foo.baz);");
}

#[test]
fn a_raw_only_change_is_printed() {
  // Review 4: the IR compares `raw`; a new spelling is printed.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let source = "const x = 'a';";
  let program = parse(&alloc, source);
  let old = find(&program, "'a'");
  let mut new = old.clone_in_with_semantic_ids(&alloc);
  let Expression::StringLiteral(s) = &mut new else {
    panic!()
  };
  s.raw = Some("\"a\"".into());
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const x = (\"a\");");
}

#[test]
fn an_optional_parameter_keeps_its_mark() {
  // Review 5: the IR's range of an optional parameter covers its `?`.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const f = (x?) => old();";
  let program = oxc_parser::Parser::new(&alloc, source, SourceType::ts())
    .with_options(oxc_parser::ParseOptions {
      enable_ident_hashes: true,
      ..stylex_frontend_oxc::testing::parse_options()
    })
    .parse()
    .program;
  let Statement::VariableDeclaration(decl) = &program.body[0] else {
    panic!()
  };
  let old = decl.declarations[0].init.as_ref().unwrap();
  let mut new = old.clone_in_with_semantic_ids(&alloc);
  let Expression::ArrowFunctionExpression(arrow) = &mut new else {
    panic!()
  };
  arrow.span = SPAN;
  arrow.body = ArrowFunctionBody::from(Expression::new_numeric_literal(
    SPAN,
    1.0,
    None,
    NumberBase::Decimal,
    &ast,
  ));
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const f = ((x?)=>1);");
}

#[test]
fn an_optional_parameter_keeps_its_mark_past_comments() {
  // Review 6: the lowering finds the `?` token past comments.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const f = (x /* optional */ ?) => old();";
  let program = oxc_parser::Parser::new(&alloc, source, SourceType::ts())
    .with_options(oxc_parser::ParseOptions {
      enable_ident_hashes: true,
      ..stylex_frontend_oxc::testing::parse_options()
    })
    .parse()
    .program;
  let Statement::VariableDeclaration(decl) = &program.body[0] else {
    panic!()
  };
  let old = decl.declarations[0].init.as_ref().unwrap();
  let mut new = old.clone_in_with_semantic_ids(&alloc);
  let Expression::ArrowFunctionExpression(arrow) = &mut new else {
    panic!()
  };
  arrow.span = SPAN;
  arrow.body = ArrowFunctionBody::from(Expression::new_numeric_literal(
    SPAN,
    1.0,
    None,
    NumberBase::Decimal,
    &ast,
  ));
  let out = emit::emit(
    &alloc,
    source,
    &program,
    vec![Edit::ReplaceExpr { old, new }],
    options(),
  )
  .unwrap();
  assert_eq!(out.code, "const f = ((x /* optional */ ?)=>1);");
}

#[test]
fn the_output_check_ignores_optimizer_hints() {
  // Review 6 (NIT): reparsing sets `pife` on a parenthesized function.
  let alloc = Allocator::default();
  let expected = parse(&alloc, "const f = (x) => 1;");
  check_output("const f = ((x)=>1);", SourceType::mjs(), &expected).unwrap();
}

#[test]
fn optimizer_hints_are_not_part_of_equality() {
  // Review 5: oxc's `pure`/`pife` flags have no IR counterpart.
  use oxc_allocator::CloneIn;
  let alloc = Allocator::default();
  let ast = AstBuilder::new(&alloc);
  let source = "const x = f(a);";
  let mut program = parse(&alloc, source);
  let copy = find(&program, "f(a)").clone_in_with_semantic_ids(&alloc);
  // The authored call carries the flag a `/*#__PURE__*/` would set, set
  // through a mutable borrow before the shared ones below.
  let Statement::VariableDeclaration(declaration) = &mut program.body[0] else {
    panic!()
  };
  let Some(Expression::CallExpression(call)) = &mut declaration.declarations[0].init else {
    panic!()
  };
  call.pure = true;
  let old = find(&program, "f(a)");
  let mut args = AVec::new_in(&&alloc);
  args.push(Argument::from(copy));
  let new = Expression::new_call_expression(
    SPAN,
    Expression::new_identifier(SPAN, "g", &ast),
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
  assert_eq!(out.code, "const x = (g(f(a)));");
}

#[test]
fn output_check_reads_generated_jsx_strings_as_written() {
  // A generated JSX attribute string is spelled with JavaScript escapes, as
  // Babel spells it; JSX reads the backslashes back literally.
  let alloc = Allocator::default();
  let mut expected = parse(&alloc, "<div a=\"zz\" />;");
  let ast = AstBuilder::new(&alloc);
  let Statement::ExpressionStatement(statement) = &mut expected.body[0] else {
    unreachable!()
  };
  let Expression::JSXElement(element) = &mut statement.expression else {
    unreachable!()
  };
  let JSXAttributeItem::Attribute(attribute) = &mut element.opening_element.attributes[0] else {
    unreachable!()
  };
  attribute.value = Some(JSXAttributeValue::StringLiteral(
    oxc_allocator::Box::new_in(StringLiteral::new(SPAN, "a\\nb", None, &ast), &&alloc),
  ));
  check_output("<div a=\"a\\\\nb\" />;", SourceType::jsx(), &expected).unwrap();
  assert!(check_output("<div a=\"a\\nb\" />;", SourceType::jsx(), &expected).is_err());
}
