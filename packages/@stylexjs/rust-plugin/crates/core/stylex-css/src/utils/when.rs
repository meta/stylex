use crate::utils::pseudo::{is_pseudo_element, is_pseudo_selector};

/// The second argument of a `when.*` call, as the compiler evaluated it, or the StyleX options
/// when there is none.
#[derive(Default)]
pub struct Marker {
  /// A string: the marker class name, used as it is.
  pub literal: Option<String>,
  /// An import proxy's resolved name.
  pub proxy: Option<String>,
  /// The first key of a compiled style object (`$$css`) other than `$$css`.
  pub first_key: Option<String>,
  /// The options' `classNamePrefix`. Markers have none.
  pub class_name_prefix: Option<String>,
}

/// The marker class name: a literal as it is, else one derived from the value, else the
/// default marker.
fn resolve_marker(marker: &Marker) -> String {
  if let Some(literal) = &marker.literal {
    return literal.clone();
  }
  marker
    .proxy
    .clone()
    .or_else(|| marker.first_key.clone())
    .unwrap_or_else(|| match &marker.class_name_prefix {
      Some(prefix) => format!("{prefix}-default-marker"),
      None => "default-marker".to_string(),
    })
}

/// Validates that a selector opens with ':' or '[', and is not a pseudo element.
fn validate_pseudo_selector(pseudo: &str) -> Result<(), String> {
  // Single colon on purpose: pseudo elements get their own message below.
  if !is_pseudo_selector(pseudo) && !pseudo.starts_with('[') {
    return Err("Pseudo selector must start with \":\" or \"[\"".to_string());
  }

  if is_pseudo_element(pseudo) {
    return Err(
      "Pseudo selector cannot start with \"::\" (pseudo-elements are not supported)".to_string(),
    );
  }

  if pseudo.starts_with('[') {
    if !pseudo.ends_with(']') {
      return Err("Attribute selector must end with \"]\"".to_string());
    }

    if !is_valid_attribute_selector(pseudo) {
      return Err(
        "Attribute selector has invalid format (mismatched brackets or quotes)".to_string(),
      );
    }
  }

  Ok(())
}

/// Validates that an attribute selector has proper bracket and quote matching.
fn is_valid_attribute_selector(selector: &str) -> bool {
  if !selector.starts_with('[') || !selector.ends_with(']') {
    return false;
  }

  let mut in_single_quote = false;
  let mut in_double_quote = false;
  let mut bracket_count: i32 = 1;
  let mut prev = '[';

  for c in selector[1..].chars() {
    match c {
      '\'' if prev != '\\' && !in_double_quote => in_single_quote = !in_single_quote,
      '"' if prev != '\\' && !in_single_quote => in_double_quote = !in_double_quote,
      '[' if !in_single_quote && !in_double_quote => {
        bracket_count += 1;
        // CSS attribute selectors can only have one opening bracket (at the start)
        if bracket_count > 1 {
          return false;
        }
      },
      ']' if !in_single_quote && !in_double_quote => {
        bracket_count -= 1;
        if bracket_count < 0 {
          return false;
        }
      },
      _ => {},
    }
    prev = c;
  }

  bracket_count == 0 && !in_single_quote && !in_double_quote
}

/// Selector matching when `pseudo` is active on an ancestor with the default marker.
pub fn ancestor(pseudo: &str, marker: &Marker) -> Result<String, String> {
  validate_pseudo_selector(pseudo)?;
  let default_marker = resolve_marker(marker);
  Ok(format!(":where(.{}{} *)", default_marker, pseudo))
}

/// Selector matching when `pseudo` is active on a descendant with the default marker.
pub fn descendant(pseudo: &str, marker: &Marker) -> Result<String, String> {
  validate_pseudo_selector(pseudo)?;
  let default_marker = resolve_marker(marker);
  Ok(format!(":where(:has(.{}{}))", default_marker, pseudo))
}

/// Selector matching when `pseudo` is active on a previous sibling with the default marker.
pub fn sibling_before(pseudo: &str, marker: &Marker) -> Result<String, String> {
  validate_pseudo_selector(pseudo)?;
  let default_marker = resolve_marker(marker);
  Ok(format!(":where(.{}{} ~ *)", default_marker, pseudo))
}

/// Selector matching when `pseudo` is active on a next sibling with the default marker.
pub fn sibling_after(pseudo: &str, marker: &Marker) -> Result<String, String> {
  validate_pseudo_selector(pseudo)?;
  let default_marker = resolve_marker(marker);
  Ok(format!(":where(:has(~ .{}{}))", default_marker, pseudo))
}

/// Selector matching when `pseudo` is active on any sibling with the default marker.
pub fn any_sibling(pseudo: &str, marker: &Marker) -> Result<String, String> {
  validate_pseudo_selector(pseudo)?;
  let default_marker = resolve_marker(marker);
  Ok(format!(
    ":where(.{}{} ~ *, :has(~ .{}{}))",
    default_marker, pseudo, default_marker, pseudo
  ))
}

#[cfg(test)]
#[path = "../tests/when_tests.rs"]
mod tests;
