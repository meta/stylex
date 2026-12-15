use stylex_stylesheet::{
  ProcessStylexRulesConfig, RuleEntry, RuleFields, process_stylex_rules_checked,
};

fn rule(name: &str, rtl: &str, priority: f64) -> RuleEntry {
  RuleEntry(
    name.into(),
    RuleFields {
      ltr: format!(".{name}{{float:left}}"),
      rtl: Some(format!(".{name}{{float:{rtl}}}")),
      ..Default::default()
    },
    priority,
  )
}

#[test]
fn repeated_names_keep_the_last_payload_in_each_priority_group() {
  let a = rule("a", "right", 3000.0);
  let b = rule("b", "right", 3000.0);
  let changed = rule("a", "none", 3000.0);
  let other = rule("a", "right", 4000.0);
  let mut rules = vec![a.clone(); 256];
  rules.push(b.clone());
  rules.extend([changed, a.clone(), other.clone()]);
  let expected = [a, b, other];
  for legacy in [false, true] {
    let config = ProcessStylexRulesConfig {
      use_legacy_classnames_sort: legacy,
      ..Default::default()
    };
    assert_eq!(
      process_stylex_rules_checked(&rules, Some(&config)).unwrap(),
      process_stylex_rules_checked(&expected, Some(&config)).unwrap()
    );
  }
}

#[test]
fn repeated_nan_priorities_still_start_separate_groups() {
  let rules = vec![rule("x", "right", f64::NAN); 256];
  let css = process_stylex_rules_checked(&rules, None).unwrap();
  assert_eq!(css.matches("float:left").count(), rules.len());
}
