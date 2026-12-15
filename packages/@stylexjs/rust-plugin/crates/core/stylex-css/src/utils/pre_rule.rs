use crate::utils::compare_strings::{compare_strings, compare_strings_with_default_first};
use crate::utils::pseudo::is_pseudo_element;

/// One run of the pseudo list as [`sort_pseudos`] partitions it.
enum PseudoRun {
  /// A pseudo element, left where it was written.
  Element(String),
  /// Consecutive keys that sort among themselves.
  Sortable(Vec<String>),
}

/// Order a selector's pseudo keys for the class-name hash, like upstream's `sortPseudos`.
///
/// Each run between pseudo elements is sorted with `compareStringsWithDefaultFirst` (UTF-16
/// code units, #2066). A pseudo element pins its position.
pub fn sort_pseudos(pseudos: &[String]) -> Vec<String> {
  if pseudos.len() < 2 {
    return pseudos.to_owned();
  }

  // Fast path: no pseudo element means one run covering every key.
  if !pseudos.iter().any(|pseudo| is_pseudo_element(pseudo)) {
    let mut sorted = pseudos.to_owned();

    sorted.sort_by(|a, b| pseudo_comparator(a, b));

    return sorted;
  }

  let mut runs: Vec<PseudoRun> = Vec::new();

  for pseudo in pseudos {
    if is_pseudo_element(pseudo) {
      runs.push(PseudoRun::Element(pseudo.clone()));
    } else if let Some(PseudoRun::Sortable(run)) = runs.last_mut() {
      run.push(pseudo.clone());
    } else {
      runs.push(PseudoRun::Sortable(vec![pseudo.clone()]));
    }
  }

  let mut sorted = Vec::with_capacity(pseudos.len());

  for run in runs {
    match run {
      PseudoRun::Element(pseudo) => sorted.push(pseudo),
      PseudoRun::Sortable(mut run) => {
        run.sort_by(|a, b| pseudo_comparator(a, b));
        sorted.extend(run);
      },
    }
  }

  sorted
}

/// Upstream's pseudo comparator, `compareStringsWithDefaultFirst`.
#[inline]
pub(crate) fn pseudo_comparator(a: &str, b: &str) -> std::cmp::Ordering {
  compare_strings_with_default_first(a, b)
}

/// Order at-rules like upstream's `sortAtRules`, a bare `.sort()` (UTF-16 code units).
pub fn sort_at_rules(at_rules: &[String]) -> Vec<String> {
  let mut sorted = at_rules.to_vec();

  sorted.sort_by(|a, b| at_rule_comparator(a, b));

  sorted
}

/// A bare `.sort()` comparator. `default` gets no special place here, as in upstream.
#[inline]
pub(super) fn at_rule_comparator(a: &str, b: &str) -> std::cmp::Ordering {
  compare_strings(a, b)
}
