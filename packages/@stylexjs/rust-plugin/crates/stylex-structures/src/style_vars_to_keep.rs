use stylex_oxc_ast::Id;

use stylex_enums::style_vars_to_keep::{NonNullProp, NonNullProps};

#[derive(Debug, PartialEq, Eq, Clone, Hash)]
pub struct StyleVarsToKeep<'a>(pub Id<'a>, pub NonNullProp, pub NonNullProps);
