use std::cmp::Ordering;

use crate::utils::{
  compare_strings::{compare_strings, compare_strings_with_default_first},
  pseudo::is_pseudo_element,
};

/// One run of the pseudo list as [`sort_pseudos`] partitions it.
enum PseudoRun {
  /// A pseudo element, left where it was written.
  Element(String),
  /// Consecutive keys that sort among themselves.
  Sortable(Vec<String>),
}

/// Order a selector's pseudo keys for the class-name hash.
///
/// Each run between pseudo elements is sorted whole with [`pseudo_comparator`]; a pseudo
/// element pins its position.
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

/// Order pseudo keys like upstream's `compareStringsWithDefaultFirst` (UTF-16 code units).
pub(crate) fn pseudo_comparator(a: &str, b: &str) -> Ordering {
  compare_strings_with_default_first(a, b)
}

/// [`sort_pseudos`] of a list the caller owns, sorted in place where it can be.
pub fn sorted_pseudos(mut pseudos: Vec<String>) -> Vec<String> {
  if pseudos.len() < 2 {
    return pseudos;
  }

  if !pseudos.iter().any(|pseudo| is_pseudo_element(pseudo)) {
    pseudos.sort_by(|a, b| pseudo_comparator(a, b));

    return pseudos;
  }

  sort_pseudos(&pseudos)
}

/// [`sort_at_rules`] of a list the caller owns, in place.
pub fn sorted_at_rules(mut at_rules: Vec<String>) -> Vec<String> {
  at_rules.sort_unstable_by(|a, b| at_rule_comparator(a, b));

  at_rules
}

pub fn sort_at_rules(at_rules: &[String]) -> Vec<String> {
  let mut unsorted_at_rules = at_rules.to_vec();

  unsorted_at_rules.sort_unstable_by(|a, b| at_rule_comparator(a, b));

  unsorted_at_rules
}

/// Order at-rules like upstream's bare `.sort()` in `sortAtRules`: by UTF-16 code unit.
pub(super) fn at_rule_comparator(a: &str, b: &str) -> Ordering {
  compare_strings(a, b)
}
