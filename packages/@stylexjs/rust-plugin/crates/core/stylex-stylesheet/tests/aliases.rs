use serde_json::Value;
use stylex_stylesheet::{RuleEntry, RuleFields, process_stylex_rules_checked};

fn alias(i: usize, value: Value) -> RuleEntry {
  RuleEntry(
    format!("k{i}"),
    RuleFields {
      const_key: Some(format!("k{i}")),
      const_val: Some(value),
      ..Default::default()
    },
    0.0,
  )
}

#[test]
fn long_forward_references_resolve_without_recursing_per_token() {
  let mut rules: Vec<_> = (0..4096)
    .map(|i| alias(i, Value::String(format!("var(--k{})", i + 1))))
    .collect();
  rules.push(alias(4096, Value::from(12)));
  rules.push(RuleEntry(
    "x".to_string(),
    RuleFields {
      ltr: ".x{width:var(--k0)px;height:var(--k123)px}".to_string(),
      ..Default::default()
    },
    3000.0,
  ));
  assert_eq!(
    process_stylex_rules_checked(&rules, None).unwrap(),
    ".x{width:12px;height:12px}"
  );
}

#[test]
fn cycles_report_the_first_repeated_reference_in_input_order() {
  let rules = [
    alias(0, Value::from("var(--k1)")),
    alias(1, Value::from("var(--k2)")),
    alias(2, Value::from("var(--k0)")),
  ];
  assert_eq!(
    process_stylex_rules_checked(&rules, None).unwrap_err(),
    "circular reference detected for constant --k1"
  );
}
