/*!
CSS type parsers, one module per value type.
*/

pub mod common_types;

pub mod length;

pub mod calc;
pub mod calc_constant;

#[cfg(test)]
#[path = "../tests/css_types/double_precision_test.rs"]
mod double_precision_test;
