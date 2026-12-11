use std::borrow::Cow;

use crate::structures::raw_value::TRawValue;

// `Cow<'static, str>`: almost every site uses a static property name; owned names come only
// from CSS variable unwrapping.
#[derive(Debug, PartialEq, Clone)]
pub struct OrderPair(pub Cow<'static, str>, pub Option<TRawValue>);
