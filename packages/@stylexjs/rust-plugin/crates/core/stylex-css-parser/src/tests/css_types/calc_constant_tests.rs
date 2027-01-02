use super::*;

#[test]
fn test_calc_constant_display() {
  assert_eq!(CalcConstant::Pi.to_string(), "pi");
  assert_eq!(CalcConstant::E.to_string(), "e");
  assert_eq!(CalcConstant::Infinity.to_string(), "infinity");
  assert_eq!(CalcConstant::NegativeInfinity.to_string(), "-infinity");
  assert_eq!(CalcConstant::NaN.to_string(), "NaN");
}
