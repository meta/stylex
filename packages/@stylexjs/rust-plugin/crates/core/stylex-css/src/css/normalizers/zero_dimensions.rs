use crate::postcss_value_parser::{NodeKind, ValueParser, unit};

const ANGLES: [&str; 4] = ["deg", "grad", "turn", "rad"];
const TIMINGS: [&str; 2] = ["ms", "s"];
const FRACTION: &str = "fr";
const PERCENTAGE: &str = "%";

/// Canonicalizes a zero with a unit (`0deg`, `0s`, or no unit outside functions).
/// `flex` keeps the unit as written.
///
/// The window extends at every function (#1750). URL bodies (#1983) and custom properties skip.
pub fn normalize_zero_dimensions(ast: &mut ValueParser, key: &str) {
  if key.starts_with("--") {
    return;
  }

  let mut end_function = 0;

  ast.walk(
    |node, _| {
      if node.kind == NodeKind::Function {
        end_function = end_function.max(node.source_end_index);
      }

      if end_function > 0 && node.source_index > end_function {
        end_function = 0;
      }
      if node.kind == NodeKind::Function && node.value.eq_ignore_ascii_case("url") {
        return false;
      }

      if node.kind != NodeKind::Word {
        return true;
      }

      let dimension = match unit(&node.value) {
        Some(dimension) => dimension,
        None => return true,
      };

      if dimension.number != "0" {
        return true;
      }

      // Units are ASCII case-insensitive (#2000). Dropping the unit of `0MS` or `0FR` changes it.
      let unit = dimension.unit.to_lowercase();
      if ANGLES.contains(&unit.as_str()) {
        node.value = "0deg".to_owned();
      } else if TIMINGS.contains(&unit.as_str()) {
        node.value = "0s".to_owned();
      } else if unit == FRACTION {
        node.value = "0fr".to_owned();
      } else if unit == PERCENTAGE {
        node.value = "0%".to_owned();
      } else if end_function == 0 && key != "flex" {
        // In `flex`, a unitless zero can be read as a grow or shrink factor: `flex: 0px` is
        // `1 1 0px`, but `flex: 0` is `0 1 0%`.
        node.value = "0".to_owned();
      }

      true
    },
    false,
  );
}
