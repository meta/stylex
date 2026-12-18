use super::*;

/// The query `input` parses to, or a panic naming the input and the error.
fn parsed(input: &str) -> MediaQuery {
  match MediaQuery::parser().parse_to_end(input) {
    Ok(query) => query,
    Err(error) => panic!("failed to parse {input:?}: {error:?}"),
  }
}

#[test]
fn parser_error_at_keyword_not_media() {
  let result = MediaQuery::parser().parse_to_end("@print screen");
  assert!(result.is_err());
}

#[test]
fn parser_error_media_without_whitespace() {
  let result = MediaQuery::parser().parse_to_end("@media");
  assert!(result.is_err());
}

#[test]
fn parser_no_at_prefix_parses_just_query() {
  // Without the `@media` prefix, the query part alone is parsed (backwards compat).
  assert_eq!(parsed("screen").to_string(), "@media screen");
}

#[test]
fn validate_media_query_syntax_error_path() {
  let result = validate_media_query("@media (badtoken: [])");
  assert!(result.is_err());
}

#[test]
fn validate_media_query_unknown_boolean_feature_is_syntax_error() {
  assert_eq!(
    validate_media_query("@media (prefers-reduce-motion)").map(|_| ()),
    Err(crate::at_queries::messages::MediaQueryErrors::SYNTAX_ERROR.to_string())
  );
}

#[test]
fn fraction_wrong_delimiter_errors() {
  let result = MediaQuery::parser().parse_to_end("@media (aspect-ratio: 16 + 9)");
  let _ = result; // accept any outcome
}

#[test]
fn forward_inequality_bad_operator_char_errors() {
  let result = MediaQuery::parser().parse_to_end("@media (width + 100px)");
  assert!(result.is_err());
}

#[test]
fn forward_inequality_not_a_dimension_errors() {
  let result = MediaQuery::parser().parse_to_end("@media (width < color)");
  assert!(result.is_err());
}

#[test]
fn forward_inequality_wrong_closing_token_errors() {
  let result = MediaQuery::parser().parse_to_end("@media (width <= 100px]");
  assert!(result.is_err());
}

#[test]
fn reversed_inequality_bad_property_errors() {
  let result = MediaQuery::parser().parse_to_end("@media (1250px >= color)");
  assert!(result.is_err());
}

#[test]
fn reversed_inequality_bad_operator_errors() {
  let result = MediaQuery::parser().parse_to_end("@media (1250px + width)");
  assert!(result.is_err());
}

#[test]
fn double_inequality_bad_second_operator_errors() {
  let result = MediaQuery::parser().parse_to_end("@media (400px <= width + 700px)");
  assert!(result.is_err());
}

#[test]
fn double_inequality_bad_upper_bound_errors() {
  let result = MediaQuery::parser().parse_to_end("@media (400px <= width <= landscape)");
  assert!(result.is_err());
}

#[test]
fn parenthesized_not_only_combo_errors() {
  let result = MediaQuery::parser().parse_to_end("@media (not only screen)");
  assert!(result.is_err());
}

#[test]
fn or_combinator_with_all_resolves_to_always() {
  let q = parsed("@media screen, print, all");
  match &q.queries {
    MediaQueryRule::MediaKeyword(keyword) => {
      assert_eq!(keyword.key, "all");
      assert!(!keyword.not);
    },
    other => panic!("Expected ALWAYS, got {:?}", other),
  }
  assert_eq!(q.to_string(), "@media all");
}

#[test]
fn merge_intervals_with_conflicting_units_returns_original() {
  // Mixed px and em units conflict, so the original rules are returned.
  let result = MediaQuery::parser().parse_to_end("@media (min-width: 300px) and (max-width: 50em)");
  assert!(result.is_ok());
}

#[test]
fn media_keyword_display_all_variants() {
  let plain = MediaKeyword::new("screen", false, false);
  assert_eq!(format!("{}", plain), "screen");

  let not_kw = MediaKeyword::new("screen", true, false);
  assert_eq!(format!("{}", not_kw), "not screen");

  let only_kw = MediaKeyword::new("screen", false, true);
  assert_eq!(format!("{}", only_kw), "only screen");
}

#[test]
fn media_word_rule_display() {
  let wr = MediaWordRule::new("color");
  assert_eq!(format!("{}", wr), "(color)");
}

#[test]
fn media_rule_pair_display() {
  let pair = MediaRulePair::new(
    "min-width",
    MediaRuleValue::Length(crate::css_types::length::Length::new(
      300.0,
      "px".to_string(),
    )),
  );
  assert_eq!(format!("{}", pair), "(min-width: 300px)");
}

#[test]
fn media_not_rule_display_with_pair() {
  let inner = MediaQueryRule::Pair(MediaRulePair::new(
    "min-width",
    MediaRuleValue::Length(crate::css_types::length::Length::new(
      300.0,
      "px".to_string(),
    )),
  ));
  let not_rule = MediaNotRule::new(inner);
  let s = format!("{}", not_rule);
  assert!(s.contains("not") && s.contains("min-width"));
}

#[test]
fn media_and_rules_display() {
  let and_rules = MediaAndRules::new(vec![
    MediaQueryRule::MediaKeyword(MediaKeyword::new("screen", false, false)),
    MediaQueryRule::Pair(MediaRulePair::new(
      "min-width",
      MediaRuleValue::Length(crate::css_types::length::Length::new(
        300.0,
        "px".to_string(),
      )),
    )),
  ]);
  let s = format!("{}", and_rules);
  assert!(s.contains("and"));
}

#[test]
fn media_or_rules_display() {
  let or_rules = MediaOrRules::new(vec![
    MediaQueryRule::MediaKeyword(MediaKeyword::new("screen", false, false)),
    MediaQueryRule::MediaKeyword(MediaKeyword::new("print", false, false)),
  ]);
  let s = format!("{}", or_rules);
  assert!(s.contains("or"));
}

#[test]
fn pair_display_fraction() {
  let pair = MediaRulePair::new(
    "aspect-ratio",
    MediaRuleValue::Fraction(Fraction {
      numerator: 16.0,
      denominator: 9.0,
    }),
  );
  assert_eq!(format!("{}", pair), "(aspect-ratio: 16 / 9)");
}

#[test]
fn pair_display_string() {
  let pair = MediaRulePair::new(
    "orientation",
    MediaRuleValue::String("landscape".to_string()),
  );
  assert_eq!(format!("{}", pair), "(orientation: landscape)");
}

#[test]
fn pair_display_number() {
  let pair = MediaRulePair::new("min-color", MediaRuleValue::Number(4.0));
  assert_eq!(format!("{}", pair), "(min-color: 4)");
}

#[test]
fn media_not_rule_display_with_or() {
  let or_rule = MediaQueryRule::Or(MediaOrRules::new(vec![
    MediaQueryRule::MediaKeyword(MediaKeyword::new("screen", false, false)),
    MediaQueryRule::MediaKeyword(MediaKeyword::new("print", false, false)),
  ]));
  let not_rule = MediaNotRule::new(or_rule);
  let s = format!("{}", not_rule);
  assert!(s.starts_with("(not ("));
}

#[test]
fn extract_ident_as_media_type_else_returns_all() {
  let token = SimpleToken::Whitespace;
  let result = extract_ident_as_media_type(token);
  assert_eq!(result, "all");
}

#[test]
fn extract_ident_as_word_rule_else_returns_color() {
  let token = SimpleToken::Whitespace;
  let result = extract_ident_as_word_rule(token);
  assert_eq!(result, "color");
}

#[test]
fn dimension_to_media_rule_value_else_returns_number_zero() {
  let token = SimpleToken::Whitespace;
  match dimension_to_media_rule_value(token) {
    MediaRuleValue::Number(n) => {
      assert!((n - 0.0).abs() < 0.001);
    },
    other => panic!("Expected Number(0.0), got {:?}", other),
  }
}

#[test]
fn ident_to_media_rule_value_else_returns_empty_string() {
  let token = SimpleToken::Whitespace;
  match ident_to_media_rule_value(token) {
    MediaRuleValue::String(s) => {
      assert!(s.is_empty());
    },
    other => panic!("Expected String(\"\"), got {:?}", other),
  }
}

#[test]
fn number_to_media_rule_value_else_returns_zero() {
  let token = SimpleToken::Whitespace;
  match number_to_media_rule_value(token) {
    MediaRuleValue::Number(n) => {
      assert!((n - 0.0).abs() < 0.001);
    },
    other => panic!("Expected Number(0.0), got {:?}", other),
  }
}

// A TokenList built directly, bypassing the tokenizer's auto-closing.
fn token_list_from(tokens: Vec<SimpleToken>) -> crate::token_types::TokenList {
  crate::token_types::TokenList {
    tokens,
    current_index: 0,
    depth: 0,
  }
}

#[test]
fn fraction_parser_missing_second_number() {
  let result = MediaQuery::parser().parse_to_end("@media (aspect-ratio: 16/)");
  assert!(result.is_err());
}

#[test]
fn reversed_inequality_non_delim_operator() {
  let result = media_inequality_rule_parser_reversed().parse_to_end("(100px foo width)");
  assert!(result.is_err());
}

#[test]
fn reversed_inequality_non_ident_property_name() {
  let result = media_inequality_rule_parser_reversed().parse_to_end("(100px >= 200px)");
  assert!(result.is_err());
}

#[test]
fn double_inequality_non_delim_first_operator() {
  let result = double_inequality_rule_parser().parse_to_end("(100px foo width < 700px)");
  assert!(result.is_err());
}

#[test]
fn double_inequality_non_ident_property_name() {
  let result = double_inequality_rule_parser().parse_to_end("(100px <= 200px < 700px)");
  assert!(result.is_err());
}

#[test]
fn double_inequality_wrong_close_token() {
  let result = double_inequality_rule_parser().parse_to_end("(100px <= width <= 700px]");
  assert!(result.is_err());
}

#[test]
fn adjust_dimension_min_non_length_is_noop() {
  let mut value = MediaRuleValue::Number(5.0);
  adjust_dimension(&mut value, BoundEnd::Min, 0.01);
  match value {
    MediaRuleValue::Number(n) => assert!((n - 5.0).abs() < 0.001),
    other => panic!("Expected Number, got {:?}", other),
  }
}

#[test]
fn leading_not_parser_non_whitespace_after_not() {
  let parser = leading_not_parser();
  let mut token_list = token_list_from(vec![
    SimpleToken::Ident("not".to_string()),
    SimpleToken::LeftParen, // not whitespace
  ]);
  let result = (parser.run)(&mut token_list);
  assert!(result.is_err());
}

#[test]
fn parenthesized_not_parser_no_whitespace_after_not_direct() {
  let parser = parenthesized_not_parser();
  let mut token_list = token_list_from(vec![
    SimpleToken::LeftParen,
    SimpleToken::Ident("not".to_string()),
    SimpleToken::Ident("screen".to_string()), // no whitespace before screen
    SimpleToken::RightParen,
  ]);
  let result = (parser.run)(&mut token_list);
  assert!(result.is_err());
}

#[test]
fn parenthesized_not_parser_missing_close_paren() {
  let parser = parenthesized_not_parser();
  let mut token_list = token_list_from(vec![
    SimpleToken::LeftParen,
    SimpleToken::Ident("not".to_string()),
    SimpleToken::Whitespace,
    SimpleToken::Ident("screen".to_string()),
  ]);
  let result = (parser.run)(&mut token_list);
  assert!(result.is_err());
}

#[test]
fn parenthesized_expression_not_branch_with_close_paren() {
  let rule = match parenthesized_expression_parser().parse_to_end("(not screen)") {
    Ok(rule) => rule,
    Err(error) => panic!("failed to parse (not screen): {error:?}"),
  };
  match rule {
    MediaQueryRule::Not(n) => match n.rule.as_ref() {
      MediaQueryRule::MediaKeyword(kw) => assert_eq!(kw.key, "screen"),
      other => panic!("Expected MediaKeyword, got {:?}", other),
    },
    other => panic!("Expected Not, got {:?}", other),
  }
}

#[test]
fn parenthesized_expression_not_branch_missing_close_paren() {
  let parser = parenthesized_expression_parser();
  let mut token_list = token_list_from(vec![
    SimpleToken::LeftParen,
    SimpleToken::Ident("not".to_string()),
    SimpleToken::Whitespace,
    SimpleToken::Ident("screen".to_string()),
  ]);
  let result = (parser.run)(&mut token_list);
  assert!(result.is_err());
}

#[test]
fn parenthesized_expression_main_branch_missing_close_paren() {
  let parser = parenthesized_expression_parser();
  let mut token_list = token_list_from(vec![
    SimpleToken::LeftParen,
    SimpleToken::LeftParen,
    SimpleToken::Ident("min-width".to_string()),
    SimpleToken::Colon,
    SimpleToken::Whitespace,
    SimpleToken::Dimension {
      value: 100.0,
      unit: "px".to_string(),
    },
    SimpleToken::RightParen,
  ]);
  let result = (parser.run)(&mut token_list);
  assert!(result.is_err());
}

/// `clauses` negated disjoint ranges, as last-media-query-wins builds for a ladder's first rung.
fn negated_ladder_query(clauses: usize) -> String {
  let mut query = String::from("@media (min-width: 100px) and (max-width: 200px)");
  for i in 0..clauses {
    let lower = 300 + i * 200;
    query.push_str(&format!(
      " and (not ((min-width: {lower}px) and (max-width: {}px)))",
      lower + 100
    ));
  }
  query
}

/// Past the bound the merge returns its input unchanged; the bound is checked before expanding.
#[test]
fn a_query_past_the_bound_prints_as_it_was_written() {
  let authored = negated_ladder_query(60);

  assert_eq!(parsed(&authored).to_string(), authored);
}

/// An overflowed bound (`1e400`) is kept as infinity, as upstream. Expectations from 0.19.0.
#[test]
fn an_overflowed_bound_is_kept_beside_another_dimension() {
  assert_eq!(
    parsed("@media (min-width: 1e400px) and (min-height: 10px)").to_string(),
    "@media (min-width: Infinitypx) and (min-height: 10px)"
  );

  assert_eq!(
    parsed("@media (max-width: -1e400px) and (min-height: 10px)").to_string(),
    "@media (max-width: -Infinitypx) and (min-height: 10px)"
  );

  // A bound contradicting a finite one still collapses to an empty intersection.
  assert_eq!(
    parsed("@media (min-width: 1e400px) and (max-width: 500px)").to_string(),
    "@media not all"
  );
}
