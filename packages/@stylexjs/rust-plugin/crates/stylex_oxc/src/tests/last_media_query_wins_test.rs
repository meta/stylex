//! The last-media-query-wins rewrite (`last_media_query_wins`). Ported from the core's former
//! copy of the transform, whose tests these were.

use serde_json::{Value, json};

use super::last_media_query_wins;
use crate::value::Val;

/// Runs the transform over `original` and compares its JSON with `expected`, key order included.
fn assert_transform(original: Value, expected: Value) {
  assert_eq!(
    serde_json::to_string(&transformed_styles(original)).unwrap(),
    serde_json::to_string(&expected).unwrap()
  );
}

#[cfg(test)]
mod media_query_transformer {
  use super::*;

  #[test]
  fn handles_and_media_queries() {
    let original_styles = json!({
      "width": {
        "default": "100%",
        "@media (min-width: 900px)": "80%",
        "@media (min-width: 500px) and (max-width: 899px) and (max-height: 300px)": "50%"
      }
    });

    let expected_styles = json!({
      "width": {
        "default": "100%",
        "@media (min-width: 900px) and (not ((min-width: 500px) and (max-width: 899px) and (max-height: 300px)))": "80%",
        "@media (min-width: 500px) and (max-width: 899px) and (max-height: 300px)": "50%"
      }
    });

    assert_transform(original_styles, expected_styles);
  }

  #[test]
  fn handles_only_screen_media_queries_without_parenthesizing_the_media_type() {
    let original_styles = json!({
      "color": {
        "default": null,
        "@media only screen and (max-width: 600px)": "red",
        "@media only screen and (max-width: 400px)": "blue"
      }
    });

    let result_json = transformed_styles(original_styles);
    let result_str = serde_json::to_string(&result_json).unwrap();

    assert!(!result_str.contains("only (screen)"));
    assert!(result_str.contains("only screen"));
  }
}

// Computed bounds at double precision: https://github.com/Dwlad90/stylex-swc-plugin/issues/1267

/// The whole transformed object, keys and values both. A refusal panics with its message.
fn transformed_styles(styles: Value) -> Value {
  let Val::Obj(obj) = crate::value::from_bridge_json(&styles) else {
    panic!("expected an object, got {styles:?}");
  };
  match last_media_query_wins(&obj, 0) {
    Ok(out) => Val::Obj(out.into()).to_bridge_json(),
    Err(e) => panic!("{e:?}"),
  }
}

/// The single property's entries in order, as pairs, since order is part of what is asserted.
fn transformed_entries(styles: Value) -> Vec<(String, Value)> {
  match transformed_styles(styles) {
    Value::Object(obj) => match obj.into_iter().next() {
      Some((_, Value::Object(inner))) => inner.into_iter().collect(),
      other => panic!("expected one property holding an object, got {other:?}"),
    },
    other => panic!("expected an object, got {other:?}"),
  }
}

/// The rewritten text of one `@media` key, with a later key after it so the rewrite runs.
fn rewritten_first_key(query: &str) -> String {
  transformed_keys(json!({
    "color": { "default": "black", query: "red", "@media (max-width: 50px)": "blue" }
  }))[1]
    .clone()
}

/// Whether the transform refuses `query`, judged by the refusal's panic message.
fn refuses_query(query: &str) -> bool {
  let styles = json!({
    "color": { "default": "black", query: "red", "@media (max-width: 50px)": "blue" }
  });

  match std::panic::catch_unwind(|| transformed_keys(styles)) {
    Ok(_) => false,
    Err(payload) => match payload.downcast_ref::<String>() {
      Some(message) => message.contains("Invalid media query"),
      None => match payload.downcast_ref::<&str>() {
        Some(message) => message.contains("Invalid media query"),
        None => false,
      },
    },
  }
}

/// The keys of the single property in the transformed `styles`, in order.
fn transformed_keys(styles: Value) -> Vec<String> {
  transformed_entries(styles)
    .into_iter()
    .map(|(key, _)| key)
    .collect()
}

/// What happens when two rewritten query keys land on the same text.
#[cfg(test)]
mod colliding_rewritten_keys {
  use super::*;

  /// Two entries canonicalizing to one query leave one: the later value takes the earlier
  /// position, as babel-plugin 0.19.0 does.
  #[test]
  fn a_collision_keeps_the_earlier_position_and_the_later_value() {
    let entries = transformed_entries(json!({
      "color": {
        "default": "black",
        "@media (min-width: 200px)": "red",
        "@media (min-height: 100px)": "green",
        "@media (min-width: 300px)": "blue",
        "@media (min-width: 100px)": "purple"
      }
    }));

    assert_eq!(
      entries,
      vec![
        ("default".to_string(), json!("black")),
        // `red` is gone; `blue` took its key, and its place.
        ("@media not all".to_string(), json!("blue")),
        (
          "@media (max-width: 99.98px) and (min-height: 100px)".to_string(),
          json!("green")
        ),
        ("@media (min-width: 100px)".to_string(), json!("purple")),
      ]
    );
  }
}

/// Queries the transform refuses and ones it must accept; checked against babel-plugin 0.19.0.
#[cfg(test)]
mod malformed_queries {
  use super::*;

  /// The tokenizer synthesizes a missing `)` at end of input; only the balance check refuses these.
  #[test]
  fn an_unbalanced_parenthesis_is_refused() {
    assert!(refuses_query("@media (min-width: 100px"));
    assert!(refuses_query("@media ((min-width: 100px)"));
    assert!(refuses_query("@media (width: calc(100px)"));
    assert!(refuses_query("@media min-width: 100px)"));
    assert!(refuses_query("@media (min-width: 100px))"));
  }

  /// An unclosed string swallows the closing parenthesis, so it is unbalanced.
  #[test]
  fn an_unclosed_quote_is_refused() {
    assert!(refuses_query("@media (min-width: \"100px)"));
    assert!(refuses_query("@media (min-width: '100px)"));
  }

  /// A parenthesis that is a character, not syntax, does not count toward the balance, matching
  /// upstream.
  #[test]
  fn a_parenthesis_that_is_not_syntax_does_not_count() {
    // An escaped open parenthesis, which prints as the bare character.
    assert!(!refuses_query("@media (min-width: 100px) and (\\(: 1)"));
    // Inside a closed string the grammar refuses, as upstream does.
    assert!(refuses_query("@media (min-width: 100px) and (foo: \"(\")"));
  }

  /// A bare `@media` key, and one with a stray space, are media keys that parse to no query.
  #[test]
  fn a_key_that_is_only_the_at_rule_is_refused() {
    assert!(refuses_query("@media "));
    assert!(refuses_query("@media (min-width: 100px) "));
  }

  /// One level past the budget is refused before parsing: a stack overflow cannot become a
  /// diagnostic.
  #[test]
  fn nesting_past_the_budget_is_refused_rather_than_fatal() {
    let past = format!(
      "@media {}min-width: 100px{}",
      "(".repeat(65),
      ")".repeat(65)
    );
    assert!(refuses_query(&past));

    let far_past = format!(
      "@media {}min-width: 100px{}",
      "(".repeat(5000),
      ")".repeat(5000)
    );
    assert!(refuses_query(&far_past));
  }

  /// The escaped `n\6ft` decodes to `not` and costs the same frame.
  #[test]
  fn an_escaped_not_chain_is_refused_like_a_plain_one() {
    let past = format!("@media {}(min-width: 1px)", "n\\6ft ".repeat(64));

    assert!(refuses_query(&past));
  }
}

/// `or` groups inside one comma segment and segments group above it; an `or` under an `and`
/// keeps its parentheses (upstream #2001).
#[cfg(test)]
mod a_comma_binds_more_loosely_than_or {
  use super::*;

  /// A media-type segment beside one holding an `or`; the type blocks the merge on its side.
  #[test]
  fn a_media_type_segment_sits_beside_an_or_segment() {
    assert_eq!(
      rewritten_first_key("@media screen, (min-width: 1px) or (min-width: 2px)"),
      "@media screen and (not (max-width: 50px)), (min-width: 50.01px), (min-width: 50.01px)"
    );
  }
}

/// One condition takes `and`s or `or`s, never both, and a bare `not` is a whole condition;
/// babel-plugin 0.19.0 refuses each refused spelling.
#[cfg(test)]
mod combinators_css_does_not_define {
  use super::*;

  /// Mixing the two combinators at one level, in either order.
  #[test]
  fn an_unparenthesized_mix_of_and_and_or_is_refused() {
    assert!(refuses_query(
      "@media (min-width: 1px) and (min-width: 2px) or (min-width: 3px)"
    ));
    assert!(refuses_query(
      "@media (min-width: 1px) or (min-width: 2px) and (min-width: 3px)"
    ));
  }

  /// A bare `not` beside anything inside a condition, on either side.
  #[test]
  fn a_bare_negation_cannot_be_combined() {
    assert!(refuses_query(
      "@media not (min-width: 1px) and (min-width: 2px)"
    ));
    assert!(refuses_query(
      "@media not (min-width: 1px) or (min-width: 2px)"
    ));
    assert!(refuses_query(
      "@media (min-width: 2px) and not (min-width: 1px)"
    ));
    assert!(refuses_query(
      "@media (min-width: 2px) or not (min-width: 1px)"
    ));
    assert!(refuses_query(
      "@media not (min-width: 1px) or not (min-width: 2px)"
    ));
  }

  /// A leading `not` before a media type is a media query and combines with `and` as before.
  #[test]
  fn a_negated_media_type_still_takes_an_and() {
    // Every media type: the parsed rule (keyword, not negation) is what tells them apart.
    for media_type in ["screen", "print", "all"] {
      assert!(!refuses_query(&format!("@media not {media_type}")));
      assert!(!refuses_query(&format!(
        "@media not {media_type} and (min-width: 1px)"
      )));
      assert!(!refuses_query(&format!(
        "@media only {media_type} and (min-width: 1px)"
      )));
    }
  }
}

/// A leading `not` negates the whole query (upstream #2001, media-query-transform-test.js).
/// Upstream's snapshots list keys alphabetically, so these compare keys and values, not order.
#[cfg(test)]
mod a_leading_not {
  use super::*;

  #[test]
  fn an_or_condition_inside_an_and_keeps_its_parentheses() {
    let query = "@media (min-width: 1px) and ((max-width: 200px) or (max-height: 600px))";
    assert_eq!(
      transformed_styles(json!({ "color": { "default": "black", query: "blue" } })),
      json!({ "color": { "default": "black", query: "blue" } })
    );
  }

  #[test]
  fn a_media_type_from_a_negated_later_query_is_moved_to_the_front() {
    assert_eq!(
      transformed_styles(json!({
        "color": {
          "default": "black",
          "@media (max-width: 900px)": "red",
          "@media not print, (max-width: 100px)": "blue"
        }
      })),
      json!({
        "color": {
          "default": "black",
          "@media print and (max-width: 900px) and (not (max-width: 100px))": "red",
          "@media not print, (max-width: 100px)": "blue"
        }
      })
    );
  }
}
