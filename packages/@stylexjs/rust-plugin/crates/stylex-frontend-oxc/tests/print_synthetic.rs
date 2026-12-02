//! Node shapes only the core generates (no parser makes them), printed by
//! SWC's codegen and by the oxc front end's printer.

use stylex_frontend_oxc::print::{Mode, print_expr_with};
use swc_core::atoms::{Atom, Wtf8Atom};
use swc_core::common::{DUMMY_SP, FileName, SourceMap, sync::Lrc};
use swc_core::ecma::ast::*;
use swc_core::ecma::codegen::{Config, Emitter, Node, text_writer::JsWriter};
use swc_core::ecma::visit::{VisitMut, VisitMutWith};
use swc_ecma_parser::{EsSyntax, Lexer, Parser, StringInput, Syntax};

fn swc_print<N: Node>(node: &N) -> String {
  let cm = Lrc::new(SourceMap::default());
  let mut out = Vec::new();
  {
    let mut emitter = Emitter {
      cfg: Config::default(),
      cm: cm.clone(),
      comments: None,
      wr: JsWriter::new(cm, "\n", &mut out, None),
    };
    node.emit_with(&mut emitter).unwrap();
  }
  String::from_utf8(out).unwrap()
}

fn parse_expr(source: &str) -> Box<Expr> {
  let cm: Lrc<SourceMap> = Default::default();
  let fm = cm.new_source_file(Lrc::new(FileName::Anon), source.to_owned());
  let syntax = Syntax::Es(EsSyntax {
    jsx: true,
    ..Default::default()
  });
  let lexer = Lexer::new(syntax, EsVersion::latest(), StringInput::from(&*fm), None);
  Parser::new_from(lexer).parse_expr().unwrap()
}

/// Replaces identifiers named `$0`, `$1`, ... with the given expressions.
struct Holes(Vec<Expr>);

impl VisitMut for Holes {
  fn visit_mut_expr(&mut self, e: &mut Expr) {
    if let Expr::Ident(i) = e
      && let Some(index) = i
        .sym
        .strip_prefix('$')
        .and_then(|n| n.parse::<usize>().ok())
    {
      *e = self.0[index].clone();
      return;
    }
    e.visit_mut_children_with(self);
  }
}

fn num(value: f64) -> Expr {
  Expr::Lit(Lit::Num(Number {
    span: DUMMY_SP,
    value,
    raw: None,
  }))
}

fn string(value: Wtf8Atom) -> Expr {
  Expr::Lit(Lit::Str(Str {
    span: DUMMY_SP,
    value,
    raw: None,
  }))
}

fn check(template: &str, holes: Vec<Expr>) {
  let mut expr = parse_expr(template);
  expr.visit_mut_with(&mut Holes(holes));
  let expected = swc_print(&*expr);
  for mode in [Mode::Oxc, Mode::Layout] {
    let ours = print_expr_with(&expr, mode).unwrap();
    assert_eq!(ours, expected, "{template} ({mode:?})");
  }
}

const TEMPLATES: &[&str] = &[
  "$0",
  "a * $0",
  "$0 * a",
  "a + $0",
  "$0 ** a",
  "a ** $0",
  "-$0",
  "+$0",
  "!$0",
  "typeof $0",
  "$0.toString()",
  "$0[a]",
  "$0()",
  "new $0()",
  "[$0, a]",
  "({ k: $0 })",
  "f($0)",
  "f(...$0)",
  "x = $0",
  "c ? $0 : a",
  "$0 ? a : b",
  "a, $0",
  "`${$0}`",
  "() => $0",
  "a - $0",
  "a && $0",
  "($0)",
];

#[test]
fn non_finite_numbers() {
  for value in [
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NAN,
    -1.0,
    -0.0,
    0.0,
    1e21,
    1.5e-7,
    -2.5,
  ] {
    for template in TEMPLATES {
      check(template, vec![num(value)]);
    }
  }
}

#[test]
fn strings_without_raw() {
  let values: Vec<Wtf8Atom> = vec![
    "plain".into(),
    "it's".into(),
    "say \"hi\"".into(),
    "both ' and \"\"".into(),
    "\0".into(),
    "\u{0}1".into(),
    "tab\there\nnew\rline\u{b}\u{c}\u{8}".into(),
    "\u{1}\u{1f}\u{7f}\u{a0}é".into(),
    "\u{2028}\u{2029}\u{feff}".into(),
    "😀 back\\slash".into(),
    Wtf8Atom::from(swc_core::atoms::wtf8::Wtf8Buf::from_ill_formed_utf16(&[
      0xd83d, 0x41,
    ])),
    Wtf8Atom::from(swc_core::atoms::wtf8::Wtf8Buf::from_ill_formed_utf16(&[
      0xdc00,
    ])),
  ];
  for value in values {
    for template in TEMPLATES {
      check(template, vec![string(value.clone())]);
    }
  }
}

#[test]
fn generated_shapes() {
  let seq = Expr::Seq(SeqExpr {
    span: DUMMY_SP,
    exprs: vec![parse_expr("a"), parse_expr("b")],
  });
  let object = *parse_expr("({ k: 1 })");
  let object = match object {
    Expr::Paren(p) => *p.expr,
    other => other,
  };
  let optional = Expr::Ident(Ident {
    optional: true,
    ..Ident::new_no_ctxt(Atom::from("x"), DUMMY_SP)
  });
  let new_no_args = Expr::New(NewExpr {
    span: DUMMY_SP,
    ctxt: Default::default(),
    callee: parse_expr("Foo"),
    args: None,
    type_args: None,
  });
  let bigint = Expr::Lit(Lit::BigInt(BigInt {
    span: DUMMY_SP,
    value: Box::new((-5i64).into()),
    raw: None,
  }));
  for hole in [seq, object, optional, new_no_args, bigint] {
    for template in TEMPLATES {
      check(template, vec![hole.clone()]);
    }
  }
}

#[test]
fn long_binary_chains() {
  // Generated string concatenations can be far deeper than parsed code.
  std::thread::Builder::new()
    .stack_size(256 * 1024 * 1024)
    .spawn(|| {
      let mut expr = string("a".into());
      for i in 0..20_000 {
        let right = if i % 3 == 0 {
          num(i as f64)
        } else {
          string("b".into())
        };
        expr = Expr::Bin(BinExpr {
          span: DUMMY_SP,
          op: if i % 2 == 0 {
            BinaryOp::Add
          } else {
            BinaryOp::Sub
          },
          left: Box::new(expr),
          right: Box::new(right),
        });
      }
      let expected = swc_print(&expr);
      for mode in [Mode::Oxc, Mode::Layout] {
        assert_eq!(print_expr_with(&expr, mode).unwrap(), expected);
      }
      // The IR's own drop recurses; leak it like the core's arena would.
      std::mem::forget(expr);
    })
    .unwrap()
    .join()
    .unwrap();
}

#[test]
fn member_names_with_lone_surrogate_markers() {
  // Names SWC's lexer read from `\uD800` escapes carry a `\` + NUL marker;
  // the printer writes the escape back, in raised and emitted code alike.
  let object = || parse_expr("a");
  let member = |prop: MemberProp| {
    Expr::Member(MemberExpr {
      span: DUMMY_SP,
      obj: object(),
      prop,
    })
  };
  let name = "x\\\0ud800";
  let holes = [
    member(MemberProp::Ident(IdentName::new(
      Atom::from(name),
      DUMMY_SP,
    ))),
    member(MemberProp::PrivateName(PrivateName {
      span: DUMMY_SP,
      name: Atom::from(name),
    })),
  ];
  for hole in holes {
    for template in TEMPLATES {
      check(template, vec![hole.clone()]);
    }
  }
}
