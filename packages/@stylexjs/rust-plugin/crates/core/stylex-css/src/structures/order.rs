use crate::structures::{order_pair::OrderPair, raw_value::TRawValue};
use crate::values::common::split_value_required;

/// Expands one shorthand value into ordered longhand pairs.
pub type ExpansionFn = fn(Option<TRawValue>) -> Result<Vec<OrderPair>, String>;

/// How a property expands under a style resolution.
#[derive(Clone, Copy)]
pub enum Expansion {
  /// The first property takes the value, the rest are reset (null).
  Resets(&'static [&'static str]),
  /// Every property takes the value.
  Copies(&'static [&'static str]),
  /// The properties take the value's sides in CSS order (top, right, bottom, left), a missing
  /// side repeating its opposite, as Babel's `splitValue`.
  Splits(&'static [&'static str]),
  /// The property is not supported, with this error.
  Unsupported(&'static str),
  /// A function of the value.
  Computed(ExpansionFn),
}

impl Expansion {
  pub fn apply(self, value: Option<TRawValue>) -> Result<Vec<OrderPair>, String> {
    match self {
      Expansion::Resets(properties) => {
        let mut out = Vec::with_capacity(properties.len());
        out.push(OrderPair(properties[0].into(), value));
        out.extend(properties[1..].iter().map(|p| OrderPair((*p).into(), None)));
        Ok(out)
      },
      Expansion::Copies(properties) => Ok(
        properties
          .iter()
          .map(|p| OrderPair((*p).into(), value.clone()))
          .collect(),
      ),
      Expansion::Splits(properties) => {
        let (top, right, bottom, left) = split_value_required(value.as_ref());
        Ok(
          properties
            .iter()
            .zip([top, right, bottom, left])
            .map(|(p, v)| OrderPair((*p).into(), Some(v)))
            .collect(),
        )
      },
      Expansion::Unsupported(error) => Err(error.into()),
      Expansion::Computed(f) => f(value),
    }
  }
}
