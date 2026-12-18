//! Media query parse trees from style-value-parser's tests (input, `Debug` form, printed form).

use crate::at_queries::media_query::MediaQuery;

const PARSED: &[(&str, &str, &str)] = &[
  (
    "@media not ((min-width: 600px) and (max-width: 900px))",
    r#"Not(MediaNotRule { rule: And(MediaAndRules { rules: [Pair(MediaRulePair { key: "min-width", value: Length(Length { value: 600.0, unit: "px" }) }), Pair(MediaRulePair { key: "max-width", value: Length(Length { value: 900.0, unit: "px" }) })] }) })"#,
    "@media (not ((min-width: 600px) and (max-width: 900px)))",
  ),
  (
    "@media not (not (min-width: 400px))",
    r#"Pair(MediaRulePair { key: "min-width", value: Length(Length { value: 400.0, unit: "px" }) })"#,
    "@media (min-width: 400px)",
  ),
  (
    "@media (min-aspect-ratio: 3/2) and (max-aspect-ratio: 16/9)",
    r#"And(MediaAndRules { rules: [Pair(MediaRulePair { key: "min-aspect-ratio", value: Fraction(Fraction { numerator: 3.0, denominator: 2.0 }) }), Pair(MediaRulePair { key: "max-aspect-ratio", value: Fraction(Fraction { numerator: 16.0, denominator: 9.0 }) })] })"#,
    "@media (min-aspect-ratio: 3 / 2) and (max-aspect-ratio: 16 / 9)",
  ),
  (
    "@media (min-width: calc(100px + 2em)) and (max-width: 500px)",
    r#"And(MediaAndRules { rules: [Pair(MediaRulePair { key: "min-width", value: String("calc(100px + 2em)") }), Pair(MediaRulePair { key: "max-width", value: Length(Length { value: 500.0, unit: "px" }) })] })"#,
    "@media (min-width: calc(100px + 2em)) and (max-width: 500px)",
  ),
  (
    "@media (1000px > width)",
    r#"Pair(MediaRulePair { key: "max-width", value: Length(Length { value: 999.99, unit: "px" }) })"#,
    "@media (max-width: 999.99px)",
  ),
  (
    "@media (1000px > width > 700px)",
    r#"And(MediaAndRules { rules: [Pair(MediaRulePair { key: "min-width", value: Length(Length { value: 700.01, unit: "px" }) }), Pair(MediaRulePair { key: "max-width", value: Length(Length { value: 999.99, unit: "px" }) })] })"#,
    "@media (min-width: 700.01px) and (max-width: 999.99px)",
  ),
  (
    "@media (1000px <= width)",
    r#"Pair(MediaRulePair { key: "min-width", value: Length(Length { value: 1000.0, unit: "px" }) })"#,
    "@media (min-width: 1000px)",
  ),
  (
    "@media (1000px < width)",
    r#"Pair(MediaRulePair { key: "min-width", value: Length(Length { value: 1000.01, unit: "px" }) })"#,
    "@media (min-width: 1000.01px)",
  ),
  (
    "@media (width > 400px)",
    r#"Pair(MediaRulePair { key: "min-width", value: Length(Length { value: 400.01, unit: "px" }) })"#,
    "@media (min-width: 400.01px)",
  ),
  (
    "@media (width < 400px)",
    r#"Pair(MediaRulePair { key: "max-width", value: Length(Length { value: 399.99, unit: "px" }) })"#,
    "@media (max-width: 399.99px)",
  ),
  (
    "@media not ((min-width: 500px) and (max-width: 600px) and (max-width: 400px))",
    r#"MediaKeyword(MediaKeyword { key: "all", not: false, only: false })"#,
    "@media all",
  ),
  (
    "@media (width: 500px), (height: 400px)",
    r#"Or(MediaOrRules { rules: [Pair(MediaRulePair { key: "width", value: Length(Length { value: 500.0, unit: "px" }) }), Pair(MediaRulePair { key: "height", value: Length(Length { value: 400.0, unit: "px" }) })] })"#,
    "@media (width: 500px), (height: 400px)",
  ),
  (
    "@media (min-width: 900px) and (max-width: 1000px) and (not ((min-width: 500px) and (max-width: 1500px)))",
    r#"And(MediaAndRules { rules: [Or(MediaOrRules { rules: [] })] })"#,
    "@media not all",
  ),
];

#[test]
fn parses_each_query_to_its_tree_and_prints_it_back() {
  for (input, tree, printed) in PARSED {
    let parsed = MediaQuery::parser()
      .parse_to_end(input)
      .unwrap_or_else(|error| panic!("{input}: {error}"));
    assert_eq!(format!("{:?}", parsed.queries), *tree, "{input}");
    assert_eq!(parsed.to_string(), *printed, "{input}");
  }
}

#[test]
fn parses_boolean_context_media_features() {
  for query in [
    "(prefers-reduced-motion)",
    "(prefers-contrast)",
    "(hover)",
    "(any-pointer)",
    "(forced-colors)",
    "(hover) and (prefers-reduced-motion)",
  ] {
    let input = format!("@media {query}");
    let parsed = MediaQuery::parser()
      .parse_to_end(&input)
      .unwrap_or_else(|error| panic!("{input}: {error}"));
    assert_eq!(parsed.to_string(), input);
  }
}
