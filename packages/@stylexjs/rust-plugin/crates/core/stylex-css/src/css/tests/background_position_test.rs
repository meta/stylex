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
