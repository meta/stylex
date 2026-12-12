#[cfg(test)]
mod normalize_css_property_value_tests {
  use crate::css::common::normalize_css_property_value;
  use crate::css::tests::support::{default_options, rem_enabled_options};

  /// The oxs fast paths (`var(--name)`, plain dimensions) against the full pipeline.
  #[test]
  fn plain_vars_and_dimensions_normalize_as_the_full_pipeline_does() {
    use crate::css::common::{is_plain_dimension, is_plain_var};
    use crate::css::normalize_value::normalize_value;

    let keys = [
      "color",
      "transitionProperty",
      "willChange",
      "fontSize",
      "transitionDuration",
      "animationDuration",
      "lineHeight",
      "margin",
      "width",
      "--custom",
    ];
    let mut vars: Vec<String> = vec![];
    for name in [
      "a",
      "x",
      "a-b",
      "a_b",
      "aB",
      "A",
      "a1",
      "1",
      "0",
      "0px",
      "1px",
      "10ms",
      "e1",
      "fooBar",
      "foo-bar-baz",
      "x1a2b3",
      "-",
      "--",
      "_",
      "a--",
      "colorRed",
      "important",
    ] {
      vars.push(format!("var(--{name})"));
    }
    let numbers = [
      "1", "2", "9", "10", "16", "100", "1000", "999999", "1.5", "1.0", "1.50", "2.25", "10.0001",
      "12.5",
    ];
    let units = [
      "", "px", "rem", "em", "%", "vh", "vw", "vmin", "s", "deg", "turn", "fr", "ch", "ex", "PX",
      "Px", "dvh", "cqw", "x", "in", "pt", "e", "E", "eM", "Em", "exa",
    ];
    let mut dims: Vec<String> = vec![];
    for n in numbers {
      for u in units {
        dims.push(format!("{n}{u}"));
      }
    }
    for opts in [default_options(), rem_enabled_options()] {
      for v in vars.iter().chain(dims.iter()) {
        for key in keys {
          let fast = is_plain_var(v) || is_plain_dimension(key, v, &opts);
          let excluded = (key == "fontSize" && opts.enable_font_size_px_to_rem)
            || key == "transitionProperty"
            || key == "willChange";
          assert!(fast || excluded, "{key}: {v}");
          assert_eq!(
            normalize_css_property_value(key, v, &opts),
            normalize_value(v, key, &opts),
            "{key}: {v}"
          );
        }
      }
    }
    let opts = default_options();
    for not_fast in [
      "var(--)",
      "var(foo)",
      "var(--a,b)",
      "var(--a )",
      "var( --a)",
      "var(--a)x",
      "VAR(--a)",
      "var(--é)",
      "0",
      "0px",
      "0.5px",
      ".5px",
      "01px",
      "1.px",
      "1e3",
      "1e3px",
      "1e-3",
      "1e+3px",
      "10ms",
      "10MS",
      "1px solid",
      "-1px",
      "+1px",
      "1.5.5px",
      "1px2",
      "1_px",
      "",
    ] {
      assert!(
        !(is_plain_var(not_fast) || is_plain_dimension("width", not_fast, &opts)),
        "{not_fast}"
      );
    }
  }
}
