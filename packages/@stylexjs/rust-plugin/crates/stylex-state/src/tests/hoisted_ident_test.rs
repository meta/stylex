use crate::tests::prelude::test_state as state;

#[test]
fn gives_the_first_name_without_a_number() {
  let mut state = state();

  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp");
  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp2");
  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp3");
}

#[test]
fn counts_each_stem_on_its_own() {
  let mut state = state();

  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp");
  assert_eq!(state.next_hoisted_ident("styles").name.as_str(), "_styles");
  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp2");
  assert_eq!(state.next_hoisted_ident("styles").name.as_str(), "_styles2");
}

#[test]
fn starts_again_for_the_next_file() {
  let mut first = state();
  let mut second = state();

  for _ in 0..40 {
    first.next_hoisted_ident("temp");
  }

  assert_eq!(second.next_hoisted_ident("temp").name.as_str(), "_temp");
}

#[test]
fn passes_over_a_name_the_module_already_uses() {
  let mut state = state();
  state.bound_names.insert("_temp".to_string());

  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp2");
}

#[test]
fn passes_over_a_run_of_names_the_module_already_uses() {
  let mut state = state();

  for name in ["_temp", "_temp2", "_temp3"] {
    state.bound_names.insert(name.to_string());
  }

  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp4");
  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp5");
}

#[test]
fn passes_over_a_name_taken_in_the_middle_of_the_run() {
  let mut state = state();
  state.bound_names.insert("_temp2".to_string());

  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp");
  assert_eq!(state.next_hoisted_ident("temp").name.as_str(), "_temp3");
}

#[test]
fn gives_a_unique_name_for_every_one_of_many_expressions() {
  let mut state = state();

  let names: Vec<String> = (0..5_000)
    .map(|_| state.next_hoisted_ident("temp").name.to_string())
    .collect();

  let unique: std::collections::BTreeSet<&String> = names.iter().collect();

  assert_eq!(unique.len(), names.len());
  assert_eq!(names[0], "_temp");
  // Babel's UID generator visits _temp0 and _temp1 after _temp9.
  assert_eq!(names[4_999], "_temp4998");
}

#[test]
fn records_the_name_it_gave_as_a_binding() {
  let mut state = state();
  let name = state.next_hoisted_ident("temp").name.to_string();

  assert_eq!(name, "_temp");
  assert!(state.has_binding("_temp"));
}
