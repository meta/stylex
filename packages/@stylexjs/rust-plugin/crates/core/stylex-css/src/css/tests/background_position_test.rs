use crate::css::generate_ltr::generate_ltr;
use crate::css::generate_rtl::generate_rtl;
use crate::css::tests::support::default_options;
use crate::structures::pair::Pair;

/// `(value, ltr, rtl)`, each value as the normalizer writes it.
const CASES: &[(&str, &str, Option<&str>)] = &[
  (
    "start 10px top 0,center,end",
    "left 10px top 0,center,right",
    Some("right 10px top 0,center,left"),
  ),
  (
    "var(--end,top end)!important",
    "var(--end,top right)!important",
    Some("var(--end,top left)!important"),
  ),
  ("attr(end px,0px)", "attr(end px,0px)", None),
  (r"var(--a\,end)", r"var(--a\,end)", None),
  (r"var(--a\2c end)", r"var(--a\2c end)", None),
  (
    r"if(style(--x : end) and style(--a\ b : end) : top end)",
    r"if(style(--x : end) and style(--a\ b : end) : top right)",
    Some(r"if(style(--x : end) and style(--a\ b : end) : top left)"),
  ),
  (
    "if(style(--x : var(--y) end) : left)",
    "if(style(--x : var(--y) end) : left)",
    None,
  ),
  (
    r#"if(not style(--x : f(g(1) end) end) and STYLE(--y : ")" end) : top end),end"#,
    r#"if(not style(--x : f(g(1) end) end) and STYLE(--y : ")" end) : top right),right"#,
    Some(r#"if(not style(--x : f(g(1) end) end) and STYLE(--y : ")" end) : top left),left"#),
  ),
  (
    "if(supports(text-align : end) : top end)",
    "if(supports(text-align : end) : top right)",
    Some("if(supports(text-align : end) : top left)"),
  ),
  (
    "if(style(--x : 1) : top end;style(--y : end) : start; else : end)",
    "if(style(--x : 1) : top right;style(--y : end) : left; else : right)",
    Some("if(style(--x : 1) : top left;style(--y : end) : right; else : left)"),
  ),
  (
    r"--f(end) --f(top,end) --a\;f(top,end)",
    r"--f(end) --f(top,end) --a\;f(top,end)",
    None,
  ),
];

#[test]
fn logical_keywords_flip_in_every_layer() {
  let options = default_options();
  for &(value, ltr, rtl) in CASES {
    let pair = Pair::new("background-position", value);
    assert_eq!(generate_ltr(&pair, &options).value, ltr);
    let flipped = generate_rtl(&pair, &options);
    assert_eq!(flipped.as_ref().map(|pair| pair.value.as_ref()), rtl);
  }
}
