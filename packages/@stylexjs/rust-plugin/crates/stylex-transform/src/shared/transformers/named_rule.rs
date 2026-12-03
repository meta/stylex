//! What `keyframes` and `positionTry` share: each makes one hash-named rule
//! and gives back the name it chose, so identical calls dedupe.

use stylex_types::enums::data_structures::injectable_style::InjectableStyleKind;
use stylex_values::Node;

use crate::shared::style_host::StyleHost;

/// A transformer that makes one rule and gives back the name it chose for it.
pub(crate) type NamedRuleTransformer =
  fn(&Node, &mut dyn StyleHost) -> (String, InjectableStyleKind);
