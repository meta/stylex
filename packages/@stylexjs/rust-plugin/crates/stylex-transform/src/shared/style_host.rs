//! What the style transformers need from the layer that calls them: answers
//! about the values they read ([`ValueHost`]) and the compiler state they file
//! rules and read options in.

use stylex_state::state_manager::StateManager;
use stylex_values::ValueHost;

pub(crate) trait StyleHost: ValueHost {
  fn state(&mut self) -> &mut StateManager;
}
