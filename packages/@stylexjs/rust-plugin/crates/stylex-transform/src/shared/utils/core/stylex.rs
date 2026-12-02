use crate::shared::enums::data_structures::fn_result::FnResult;

use super::{parse_nullable_style::ResolvedArg, styleq::styleq};

/// The merged class name string a `stylex(...)` call is replaced by.
pub(crate) fn stylex<'a>(values: &[ResolvedArg<'a>]) -> FnResult<'a> {
  FnResult::ClassName(styleq(values).class_name)
}
