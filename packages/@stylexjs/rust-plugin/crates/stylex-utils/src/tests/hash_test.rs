//! Tests for the hashing helpers, with shared parsing, tower-building and byte-counting helpers.

#[cfg(test)]
use std::hash::Hasher;

#[cfg(test)]
use crate::test_support;
#[cfg(test)]
use stylex_oxc_ast::ast::Expression;

/// A [`Hasher`] that counts the bytes the walk feeds it and hashes nothing.
#[cfg(test)]
#[derive(Default)]
struct ByteCounter {
  bytes: u64,
}

#[cfg(test)]
impl Hasher for ByteCounter {
  fn write(&mut self, bytes: &[u8]) {
    self.bytes += bytes.len() as u64;
  }

  fn finish(&self) -> u64 {
    0
  }
}

/// The bytes one whole-subtree hash of `expr` spends; panics if the walk falls back.
#[cfg(test)]
fn key_cost(expr: &Expression<'_>) -> u64 {
  let mut counter = ByteCounter::default();

  assert!(
    super::hash_expr_unspanned(expr, &mut counter),
    "measuring the cost of a shape the in-place walk declines"
  );

  counter.bytes
}

/// Whether the in-place walk covered `expr` rather than handing it to the fallback.
#[cfg(test)]
fn hashed_in_place(expr: &Expression<'_>) -> bool {
  let mut counter = ByteCounter::default();

  super::hash_expr_unspanned(expr, &mut counter)
}

/// `MY_CONST` under `depth` levels of `+ 1`.
#[cfg(test)]
fn arithmetic_tower(depth: usize) -> Expression<'static> {
  parse_expr(&format!("MY_CONST{}", " + 1".repeat(depth)))
}

/// Parses one expression in the grammar the compiler reads.
#[cfg(test)]
fn parse_expr(source: &str) -> Expression<'static> {
  test_support::parse_expr(source, test_support::es_jsx())
}

#[cfg(test)]
mod stable_hash_tests {
  use crate::hash::stable_hash;

  #[test]
  fn returns_consistent_hash_for_same_value() {
    assert_eq!(stable_hash(&42u64), stable_hash(&42u64));
  }
}

#[cfg(test)]
mod unspanned_fast_path_tests {
  use stylex_oxc_ast::{
    ast::{Expression, Statement},
    testing::{bind, parse_program},
  };

  use super::super::{
    create_hash, stable_hash_unspanned, stable_hash_unspanned_call, stable_hash_unspanned_member,
    to_base36,
  };
  use super::{hashed_in_place, parse_expr};

  #[test]
  fn base36_handles_zero_directly() {
    assert_eq!(to_base36(0), "0");
    assert_eq!(create_hash("Button.root"), create_hash("Button.root"));
  }

  /// SWC's test built each shape by hand; these are the same shapes from source.
  #[test]
  fn unspanned_hash_fast_path_covers_supported_expression_shapes() {
    let sources = [
      "this",
      "[a, , ...b]",
      "({ a: 1, 'b': 2, 3: 3, 4n: 4, [c]: 5, d, ...e })",
      "-a",
      "!a",
      "a++",
      "--a.b",
      "a + b",
      "a && b",
      "a ?? b",
      "a.b",
      "a[b]",
      "a ? b : c",
      "f(a, ...b)",
      "new F(a)",
      "new F",
      "(a, b)",
      "a",
      "'str'",
      "true",
      "null",
      "1",
      "1n",
      "/a/g",
      "`text${a}text`",
      "tag`text`",
      "(a) => a",
      "async (a, b) => a + b",
      "import.meta",
      "await promise",
      "(inner)",
      "obj?.prop",
      "maybeFn?.(1)",
      "a?.b.c",
    ];

    for source in sources {
      let expr = parse_expr(source);
      assert!(hashed_in_place(&expr), "`{source}` was not hashed in place");
      assert_eq!(stable_hash_unspanned(&expr), stable_hash_unspanned(&expr));
    }
  }

  #[test]
  fn shapes_outside_the_walk_take_the_fallback() {
    for source in [
      "a = 1",
      "function () {}",
      "class {}",
      "<div />",
      "() => { return 1; }",
      "({ get a() { return 1; } })",
      "({ m() {} })",
      "import('a')",
    ] {
      let expr = parse_expr(source);
      assert!(!hashed_in_place(&expr), "`{source}` was hashed in place");
      assert_eq!(stable_hash_unspanned(&expr), stable_hash_unspanned(&expr));
    }
  }

  #[test]
  fn the_key_ignores_spans_and_layout() {
    for (left, right) in [
      ("a + 1", "  a +  1"),
      ("({ a: [1, 2] })", "({\n  a: [1, 2],\n})"),
      ("function () { return 1 }", "   function () {\n return 1\n}"),
    ] {
      assert_eq!(
        stable_hash_unspanned(&parse_expr(left)),
        stable_hash_unspanned(&parse_expr(right)),
        "`{left}` and `{right}` have different keys"
      );
    }
  }

  #[test]
  fn the_key_tells_different_code_apart() {
    let sources = [
      "a + 1",
      "a - 1",
      "a + 2",
      "b + 1",
      "a.b",
      "a[b]",
      "a?.b",
      "'a'",
      "\"a\"",
      "1",
      "1.0",
      "f(a)",
      "f?.(a)",
      "f(...a)",
      "[a]",
      "[...a]",
      "[a, ,]",
      "x => x",
      "async x => x",
      "function () {}",
      "function* () {}",
    ];
    let keys: Vec<u128> = sources
      .iter()
      .map(|source| stable_hash_unspanned(&parse_expr(source)))
      .collect();
    for (i, left) in keys.iter().enumerate() {
      for (j, right) in keys.iter().enumerate().skip(i + 1) {
        assert_ne!(
          left, right,
          "`{}` and `{}` share a key",
          sources[i], sources[j]
        );
      }
    }
  }

  /// Two bindings with one name are different code, as SWC's `ctxt` made them.
  #[test]
  fn the_key_tells_two_bindings_of_one_name_apart() {
    let program = parse_program("a; function f(a) { a; }", stylex_oxc_ast::testing::es_jsx());
    bind(&program);
    let Statement::ExpressionStatement(outer) = &program.body[0] else {
      panic!("not an expression")
    };
    let Statement::FunctionDeclaration(function) = &program.body[1] else {
      panic!("not a function")
    };
    let Statement::ExpressionStatement(inner) = &function.body.as_ref().unwrap().statements[0]
    else {
      panic!("not an expression")
    };
    assert_ne!(
      stable_hash_unspanned(&outer.expression),
      stable_hash_unspanned(&inner.expression)
    );
  }

  #[test]
  fn unspanned_member_hash_fallback_matches_whole_expr() {
    // A function-expression key forces the fallback, which must still match the whole expression.
    let expr = parse_expr("foo[function () {}]");
    let Some(member) = expr.as_member_expression() else {
      panic!("expected a member expression");
    };

    assert_eq!(
      stable_hash_unspanned_member(member),
      stable_hash_unspanned(&expr)
    );

    let shifted = parse_expr("      foo[function () {}]");
    let Some(shifted_member) = shifted.as_member_expression() else {
      panic!("expected a member expression");
    };
    assert_eq!(
      stable_hash_unspanned_member(member),
      stable_hash_unspanned_member(shifted_member)
    );

    let plain = parse_expr("foo.bar");
    assert_eq!(
      stable_hash_unspanned_member(plain.as_member_expression().unwrap()),
      stable_hash_unspanned(&plain)
    );
  }

  #[test]
  fn unspanned_call_hash_matches_whole_expr() {
    for source in ["f(1)", "f(function () {})", "a.b(c)"] {
      let expr = parse_expr(source);
      let Expression::CallExpression(call) = &expr else {
        panic!("expected a call");
      };
      assert_eq!(
        stable_hash_unspanned_call(call),
        stable_hash_unspanned(&expr),
        "`{source}`"
      );
    }
  }
}

#[cfg(test)]
mod wide_hasher_tests {
  use std::hash::Hasher;

  use super::super::WideHasher;

  #[test]
  fn finish_is_a_different_number_from_either_half_of_the_wide_one() {
    // xxh3's 64-bit digest is a separate construction from its 128-bit one.
    let mut hasher = WideHasher::new();
    hasher.write(b"stylex");

    let wide = hasher.finish_wide();
    let narrow = u128::from(hasher.finish());

    assert_ne!(narrow, wide & u128::from(u64::MAX));
    assert_ne!(narrow, wide >> 64);

    let mut again = WideHasher::new();
    again.write(b"stylex");

    assert_eq!(hasher.finish(), again.finish());
    assert_eq!(wide, again.finish_wide());
  }
}

/// Edge cases for the structural key: the fallback boundary and odd input.
#[cfg(test)]
mod key_edge_case_tests {
  use stylex_oxc_ast::ast::{Expression, ObjectPropertyKind};

  use super::super::{MAX_UNSPANNED_HASH_COLLECTION_LEN, stable_hash_unspanned};
  use super::{arithmetic_tower, hashed_in_place, key_cost, parse_expr};

  fn array_of(len: usize) -> Expression<'static> {
    let items: Vec<String> = (0..len).map(|index| index.to_string()).collect();
    parse_expr(&format!("[{}]", items.join(", ")))
  }

  fn object_source(len: usize, nested: Option<&str>) -> String {
    let mut items: Vec<String> = (0..len)
      .map(|index| format!("'key{index}': {index}"))
      .collect();
    if let Some(nested) = nested {
      items.push(format!("'nested': {nested}"));
    }
    format!("({{ {} }})", items.join(", "))
  }

  #[test]
  fn an_over_limit_collection_nested_pays_the_fallback_at_every_level() {
    // The fallback arm is chosen per level, so each over-limit level pays for it.
    let limit = MAX_UNSPANNED_HASH_COLLECTION_LEN;
    let mut source = object_source(limit + 1, None);

    for level in 0..4 {
      source = object_source(limit + 1, Some(&source));
      let chain = parse_expr(&source);

      let mut inner = &chain;
      let mut descended = 0;

      loop {
        let object = match inner {
          Expression::ObjectExpression(object) => object,
          Expression::ParenthesizedExpression(paren) => match &paren.expression {
            Expression::ObjectExpression(object) => object,
            _ => break,
          },
          _ => break,
        };
        assert!(
          !hashed_in_place(inner),
          "level {descended} of a {level}-deep chain was hashed in place"
        );

        let Some(ObjectPropertyKind::ObjectProperty(last)) = object.properties.last() else {
          break;
        };
        if !matches!(
          &last.value,
          Expression::ObjectExpression(_) | Expression::ParenthesizedExpression(_)
        ) {
          descended += 1;
          break;
        }

        inner = &last.value;
        descended += 1;
      }

      assert_eq!(
        descended,
        level + 2,
        "the chain should be one level deeper than the last iteration"
      );
    }
  }

  #[test]
  fn a_deep_expression_hashes_the_whole_depth_without_running_out_of_stack() {
    // A key one level shorter differs, which shows the walk reached the bottom.
    let deep = arithmetic_tower(1024);
    let shallower = arithmetic_tower(1023);

    assert_ne!(
      stable_hash_unspanned(&deep),
      stable_hash_unspanned(&shallower)
    );
    assert_eq!(
      key_cost(&deep) - key_cost(&shallower),
      key_cost(&arithmetic_tower(1)) - key_cost(&arithmetic_tower(0))
    );
  }

  #[test]
  fn width_costs_linearly_and_takes_the_arm_once() {
    // Over the limit, the fallback runs once for the whole collection, not once per element.
    let half = key_cost(&array_of(MAX_UNSPANNED_HASH_COLLECTION_LEN / 2));
    let full = key_cost(&array_of(MAX_UNSPANNED_HASH_COLLECTION_LEN));

    assert!(
      (1.9..2.1).contains(&((full - 2) as f64 / (half - 2) as f64)),
      "doubling the width cost {full} rather than about twice {half}"
    );

    let wide = array_of(100_000);
    assert!(!hashed_in_place(&wide));

    assert!(hashed_in_place(&parse_expr("0")));
    assert_eq!(stable_hash_unspanned(&wide), stable_hash_unspanned(&wide));
  }
}

#[cfg(test)]
mod wide_hasher {
  use super::super::{WIDE_HASHER_BUFFER, WideHasher};
  use std::hash::Hasher;
  use xxhash_rust::xxh3::Xxh3Default;

  /// The buffered hasher gives the streaming state's digests for any split of the same bytes,
  /// below, at and past the buffer.
  #[test]
  fn buffered_digests_match_the_streaming_state() {
    let bytes: Vec<u8> = (0..5000u32).map(|i| (i * 31 + i / 7) as u8).collect();
    let splits: &[&[usize]] = &[
      &[0],
      &[1],
      &[17, 3, 0, 9],
      &[WIDE_HASHER_BUFFER],
      &[WIDE_HASHER_BUFFER - 1, 1, 1],
      &[WIDE_HASHER_BUFFER + 1],
      &[200, 200, 200, 200],
      &[3000, 5, 1500],
      &[1; 700],
    ];
    for split in splits {
      let mut buffered = WideHasher::new();
      let mut streaming = Xxh3Default::new();
      let mut at = 0;
      for &n in split.iter() {
        buffered.write(&bytes[at..at + n]);
        streaming.update(&bytes[at..at + n]);
        at += n;
        assert_eq!(
          buffered.finish_wide(),
          streaming.digest128(),
          "{split:?} at {at}"
        );
        assert_eq!(buffered.finish(), streaming.digest(), "{split:?} at {at}");
      }
    }
  }
}

#[cfg(test)]
mod declarator_key_tests {
  use stylex_oxc_ast::{
    ast::{Expression, Statement},
    testing::{bind, parse_program},
  };

  use super::super::{
    stable_hash_unspanned, stable_hash_unspanned_call, stable_hash_unspanned_declarator,
    stable_hash_unspanned_declarator_with_init,
  };

  /// A call's expression key is its call key, on the walk and on the fallback (a function
  /// argument), so a declarator key can reuse the call index's key of a call initializer.
  #[test]
  fn a_call_initializer_key_is_the_call_key_and_reusable() {
    for source in [
      "const a = f(1, { b: 'c' });",
      "const a = stylex.create({ root: { color: 'red' } });",
      "const a = f(function () { return 1; });",
      "let a: T = f(x => <div />);",
      "const [a] = f();",
      "var a = (f()), b = 1, c;",
    ] {
      let program = parse_program(source, stylex_oxc_ast::span::SourceType::tsx());
      bind(&program);
      let Statement::VariableDeclaration(decl) = &program.body[0] else {
        panic!("{source}")
      };
      for declarator in &decl.declarations {
        if let Some(Expression::CallExpression(call)) = &declarator.init {
          let call_key = stable_hash_unspanned_call(call);
          assert_eq!(
            stable_hash_unspanned(declarator.init.as_ref().unwrap()),
            call_key,
            "{source}"
          );
          assert_eq!(
            stable_hash_unspanned_declarator_with_init(declarator, Some(call_key)),
            stable_hash_unspanned_declarator(declarator),
            "{source}"
          );
        }
        assert_eq!(
          stable_hash_unspanned_declarator_with_init(
            declarator,
            declarator.init.as_ref().map(stable_hash_unspanned)
          ),
          stable_hash_unspanned_declarator(declarator),
          "{source}"
        );
      }
    }
  }
}
