// Tests for pseudo-selector observer helpers and marker generation.
// Source: crates/stylex-css/src/utils/when.rs

use super::*;

#[test]
fn test_validate_pseudo_selector_invalid_attribute_nested_bracket() {
  let result = validate_pseudo_selector("[data-[nested]=\"open\"]");
  assert!(result.is_err());
  assert!(result.unwrap_err().contains("invalid format"));
}

/// `[a][b]`: covers the `bracket_count <= 1` branch of the nesting guard.
#[test]
fn test_validate_pseudo_selector_sequential_attribute_selectors() {
  let result = validate_pseudo_selector("[a][b]");
  assert!(result.is_ok());
}

// --- Validate attribute selectors with functions ---

#[test]
fn ancestor_with_attribute_value_selector() {
  let options = Marker {
    class_name_prefix: Some("x".into()),
    ..Marker::default()
  };
  let result = ancestor("[data-theme='dark']", &options).unwrap();
  assert_eq!(result, ":where(.x-default-marker[data-theme='dark'] *)");
}

// --- is_valid_attribute_selector edge cases ---

#[test]
fn is_valid_attribute_selector_empty() {
  assert!(!is_valid_attribute_selector(""));
}

#[test]
fn is_valid_attribute_selector_close_bracket_mid_string() {
  assert!(!is_valid_attribute_selector("[a]b]"));
}

// --- custom marker resolution ---

#[test]
fn descendant_with_string_marker() {
  let marker = Marker {
    literal: Some("myMarker".into()),
    ..Marker::default()
  };
  let result = descendant(":focus", &marker).unwrap();
  assert_eq!(result, ":where(:has(.myMarker:focus))");
}

/// Markers carry no `classNamePrefix`, so the fallback is unprefixed.
#[test]
fn ancestor_with_unresolvable_marker_falls_back_unprefixed() {
  let result = ancestor(":hover", &Marker::default()).unwrap();
  assert_eq!(result, ":where(.default-marker:hover *)");
}
