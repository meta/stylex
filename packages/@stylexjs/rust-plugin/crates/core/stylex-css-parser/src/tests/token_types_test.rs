/*!
Token types tests.
*/

use crate::token_types::TokenList;

#[cfg(test)]
mod test_token_types {
  use super::*;

  #[test]
  fn test_token_list_restore_invalid_position() {
    let mut list = TokenList::new("a");
    let result = list.restore_position(999);
    assert!(result.is_err());
  }
}
