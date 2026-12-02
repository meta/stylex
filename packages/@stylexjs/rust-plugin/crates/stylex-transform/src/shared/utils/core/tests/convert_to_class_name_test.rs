#[cfg(test)]
mod convert_style_to_class_name {
  use crate::shared::utils::core::convert_style_to_class_name::convert_style_to_class_name;

  use stylex_state::state_manager::StateManager;
  use stylex_structures::pre_rule_value::PreRuleValue;

  fn convert(styles: (&str, &PreRuleValue)) -> String {
    match try_convert(styles) {
      Some(declaration) => declaration,
      None => panic!("expected `{}` to compile to a declaration", styles.0),
    }
  }

  /// `None` when the pair carries no CSS text and is left undeclared.
  fn try_convert(styles: (&str, &PreRuleValue)) -> Option<String> {
    convert_style_to_class_name(
      styles,
      &mut [],
      &mut [],
      &mut [],
      &mut StateManager::leaked_default(),
    )
    .map(|(_, _, rule)| extract_body(rule.ltr))
  }

  fn extract_body(s: String) -> String {
    let start = s.find('{').unwrap_or(0) + 1;
    let end = s.len() - 1;
    s[start..end].to_string()
  }

  /// The reference implementation crashes in its value parser here, so there is no answer to match.
  #[test]
  fn declares_nothing_for_a_control_character() {
    assert_eq!(try_convert(("color", &PreRuleValue::string("\u{1}"))), None);
  }

  #[test]
  #[should_panic(expected = "A style value can only contain an array, string or number.")]
  fn refuses_an_absent_value() {
    convert(("color", &PreRuleValue::Null));
  }
}

#[cfg(test)]
mod rule_memo {
  use crate::shared::utils::core::convert_style_to_class_name::{
    compile_style_class_name, convert_style_to_class_name, rule_cache,
  };

  use stylex_enums::style_resolution::StyleResolution;
  use stylex_state::state_manager::StateManager;
  use stylex_structures::{pre_rule_value::PreRuleValue, raw_value::TRawValue};

  fn inputs() -> Vec<(&'static str, PreRuleValue, Vec<String>, Vec<String>)> {
    let s = |v: &str| v.to_string();
    vec![
      ("marginLeft", PreRuleValue::number(10.0), vec![], vec![]),
      ("marginLeft", PreRuleValue::string("10"), vec![], vec![]),
      ("marginLeft", PreRuleValue::number(-0.0), vec![], vec![]),
      ("fontSize", PreRuleValue::string("16px"), vec![s(":hover")], vec![]),
      ("float", PreRuleValue::string("left"), vec![], vec![s("@media (max-width: 600px)")]),
      ("boxShadow", PreRuleValue::string("1px 2px 3px red"), vec![s("::before")], vec![]),
      ("insetInlineStart", PreRuleValue::number(4.0), vec![s(":focus"), s(":hover")], vec![]),
      ("color", PreRuleValue::string(""), vec![], vec![]),
      (
        "position",
        PreRuleValue::Vec(vec![
          TRawValue::String(s("sticky")),
          TRawValue::String(s("-webkit-sticky")),
        ]),
        vec![],
        vec![],
      ),
      (
        "color",
        PreRuleValue::Vec(vec![TRawValue::String(s("var(--a)")), TRawValue::String(s("red"))]),
        vec![],
        vec![],
      ),
    ]
  }

  fn states() -> Vec<StateManager<'static>> {
    let mut out = vec![];
    for prefix in ["x", "y"] {
      for resolution in [
        StyleResolution::ApplicationOrder,
        StyleResolution::PropertySpecificity,
        StyleResolution::LegacyExpandShorthands,
      ] {
        for bits in 0..8u8 {
          let mut state = StateManager::leaked_default();
          state.options.class_name_prefix = prefix.into();
          state.options.style_resolution = resolution.clone();
          state.options.enable_logical_styles_polyfill = bits & 1 != 0;
          state.options.enable_legacy_value_flipping = bits & 2 != 0;
          state.options.enable_font_size_px_to_rem = bits & 4 != 0;
          out.push(state);
        }
      }
    }
    out
  }

  /// Interleaving every option the compile reads, the memo answers what a fresh compile
  /// answers, the first time and from the memo.
  #[test]
  fn the_memo_answers_what_a_fresh_compile_answers() {
    let mut states = states();
    for round in 0..2 {
      for state in states.iter_mut() {
        for (property, value, pseudos, at_rules) in inputs() {
          let (mut p1, mut a1) = (pseudos.clone(), at_rules.clone());
          let fresh = compile_style_class_name((property, &value), &mut p1, &mut a1, &mut [], state);
          let (mut p2, mut a2) = (pseudos.clone(), at_rules.clone());
          let memo = convert_style_to_class_name((property, &value), &mut p2, &mut a2, &mut [], state);
          assert_eq!(memo, fresh, "round {round}: {property} {value:?} {pseudos:?} {at_rules:?}");
          assert_eq!((p1, a1), (p2, a2));
        }
      }
    }
    assert!(rule_cache::len() > 0);
  }

  /// A refusal is not kept: the same input refuses again.
  #[test]
  fn a_refusal_is_not_kept() {
    let mut state = StateManager::leaked_default();
    let value = PreRuleValue::string("calc(1px");
    for _ in 0..2 {
      let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        convert_style_to_class_name(("width", &value), &mut [], &mut [], &mut [], &mut state)
      }));
      assert!(refused.is_err());
    }
  }
}
