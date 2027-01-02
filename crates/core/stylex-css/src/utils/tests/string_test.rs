#[cfg(test)]
mod dashify_tests {
  use crate::utils::string::dashify;

  #[test]
  fn lowercases_a_trailing_sigma_to_its_final_form() {
    assert_eq!(dashify("aBΣ"), "a-bς");
  }
}
