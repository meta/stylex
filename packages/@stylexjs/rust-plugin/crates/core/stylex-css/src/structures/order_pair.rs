use std::borrow::Cow;

use crate::structures::raw_value::TRawValue;

// Names are static except those from CSS variable unwrapping, hence `Cow`.
#[derive(Debug, PartialEq, Clone)]
pub struct OrderPair(pub Cow<'static, str>, pub Option<TRawValue>);
