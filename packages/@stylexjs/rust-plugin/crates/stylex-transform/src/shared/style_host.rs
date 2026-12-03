//! What the style transformers need from the layer that calls them: answers
//! about the values they read ([`ValueHost`]) and the compiler state they read
//! options from and keep caches in ([`StyleState`]).

use std::rc::Rc;

use rustc_hash::FxHashMap;
use stylex_state::{state_manager::StateManager, types::FlatCompiledStyles};
use stylex_structures::stylex_state_options::StyleXStateOptions;
use stylex_values::ValueHost;

/// The compiler state the style transformers read, without the front end's
/// declarations and bindings.
pub(crate) trait StyleState {
  fn options(&self) -> &StyleXStateOptions;
  /// The `fileName//exportName` a variable group is named from, once known.
  fn export_id(&self) -> Option<&str>;
  /// CSS values already normalized, by property and authored value.
  fn css_property_seen(&self) -> &FxHashMap<String, String>;
  fn css_property_seen_mut(&mut self) -> &mut FxHashMap<String, String>;
  /// This file's default marker, once built.
  fn cached_default_marker_values(&self) -> Option<&Rc<FlatCompiledStyles>>;
  fn insert_cached_default_marker_values(&mut self, values: Rc<FlatCompiledStyles>);
}

impl StyleState for StateManager<'_> {
  fn options(&self) -> &StyleXStateOptions {
    &self.options
  }

  fn export_id(&self) -> Option<&str> {
    self.export_id.as_deref()
  }

  fn css_property_seen(&self) -> &FxHashMap<String, String> {
    StateManager::css_property_seen(self)
  }

  fn css_property_seen_mut(&mut self) -> &mut FxHashMap<String, String> {
    StateManager::css_property_seen_mut(self)
  }

  fn cached_default_marker_values(&self) -> Option<&Rc<FlatCompiledStyles>> {
    StateManager::cached_default_marker_values(self)
  }

  fn insert_cached_default_marker_values(&mut self, values: Rc<FlatCompiledStyles>) {
    StateManager::insert_cached_default_marker_values(self, values)
  }
}

pub(crate) trait StyleHost: ValueHost {
  fn state(&mut self) -> &mut dyn StyleState;
}
