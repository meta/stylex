//! SWC's operator enums, with the variant names and strings the core's code
//! and messages use, converted from oxc's.
//!
//! oxc splits SWC's `BinaryOp` into `BinaryOperator` and `LogicalOperator`
//! and names variants differently. Translated code matches on these instead,
//! so its arms and its messages (`as_str`, `Debug`) stay as they were.

use oxc_syntax::operator::{
  AssignmentOperator, BinaryOperator, LogicalOperator, UnaryOperator, UpdateOperator,
};

macro_rules! string_enum {
  ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal,)* }) => {
    $(#[$meta])*
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum $name {
      $(#[doc = concat!("`", $text, "`")] $variant,)*
    }

    impl $name {
      /// The operator as JavaScript spells it.
      pub fn as_str(self) -> &'static str {
        match self {
          $($name::$variant => $text,)*
        }
      }
    }

    /// As SWC's `StringEnum`: the quoted spelling.
    impl std::fmt::Debug for $name {
      fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
      }
    }

    impl std::fmt::Display for $name {
      fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self.as_str(), f)
      }
    }
  };
}

string_enum!(
  /// SWC's `BinaryOp`: arithmetic, comparison, bitwise and logical operators.
  BinaryOp {
    EqEq => "==",
    NotEq => "!=",
    EqEqEq => "===",
    NotEqEq => "!==",
    Lt => "<",
    LtEq => "<=",
    Gt => ">",
    GtEq => ">=",
    LShift => "<<",
    RShift => ">>",
    ZeroFillRShift => ">>>",
    Add => "+",
    Sub => "-",
    Mul => "*",
    Div => "/",
    Mod => "%",
    BitOr => "|",
    BitXor => "^",
    BitAnd => "&",
    LogicalOr => "||",
    LogicalAnd => "&&",
    In => "in",
    InstanceOf => "instanceof",
    Exp => "**",
    NullishCoalescing => "??",
  }
);

string_enum!(
  /// SWC's `UnaryOp`.
  UnaryOp {
    Minus => "-",
    Plus => "+",
    Bang => "!",
    Tilde => "~",
    TypeOf => "typeof",
    Void => "void",
    Delete => "delete",
  }
);

string_enum!(
  /// SWC's `UpdateOp`.
  UpdateOp {
    PlusPlus => "++",
    MinusMinus => "--",
  }
);

string_enum!(
  /// SWC's `AssignOp`.
  AssignOp {
    Assign => "=",
    AddAssign => "+=",
    SubAssign => "-=",
    MulAssign => "*=",
    DivAssign => "/=",
    ModAssign => "%=",
    LShiftAssign => "<<=",
    RShiftAssign => ">>=",
    ZeroFillRShiftAssign => ">>>=",
    BitOrAssign => "|=",
    BitXorAssign => "^=",
    BitAndAssign => "&=",
    ExpAssign => "**=",
    AndAssign => "&&=",
    OrAssign => "||=",
    NullishAssign => "??=",
  }
);

impl From<BinaryOperator> for BinaryOp {
  fn from(op: BinaryOperator) -> Self {
    match op {
      BinaryOperator::Equality => BinaryOp::EqEq,
      BinaryOperator::Inequality => BinaryOp::NotEq,
      BinaryOperator::StrictEquality => BinaryOp::EqEqEq,
      BinaryOperator::StrictInequality => BinaryOp::NotEqEq,
      BinaryOperator::LessThan => BinaryOp::Lt,
      BinaryOperator::LessEqualThan => BinaryOp::LtEq,
      BinaryOperator::GreaterThan => BinaryOp::Gt,
      BinaryOperator::GreaterEqualThan => BinaryOp::GtEq,
      BinaryOperator::Addition => BinaryOp::Add,
      BinaryOperator::Subtraction => BinaryOp::Sub,
      BinaryOperator::Multiplication => BinaryOp::Mul,
      BinaryOperator::Division => BinaryOp::Div,
      BinaryOperator::Remainder => BinaryOp::Mod,
      BinaryOperator::Exponential => BinaryOp::Exp,
      BinaryOperator::ShiftLeft => BinaryOp::LShift,
      BinaryOperator::ShiftRight => BinaryOp::RShift,
      BinaryOperator::ShiftRightZeroFill => BinaryOp::ZeroFillRShift,
      BinaryOperator::BitwiseOR => BinaryOp::BitOr,
      BinaryOperator::BitwiseXOR => BinaryOp::BitXor,
      BinaryOperator::BitwiseAnd => BinaryOp::BitAnd,
      BinaryOperator::In => BinaryOp::In,
      BinaryOperator::Instanceof => BinaryOp::InstanceOf,
    }
  }
}

impl From<LogicalOperator> for BinaryOp {
  fn from(op: LogicalOperator) -> Self {
    match op {
      LogicalOperator::Or => BinaryOp::LogicalOr,
      LogicalOperator::And => BinaryOp::LogicalAnd,
      LogicalOperator::Coalesce => BinaryOp::NullishCoalescing,
    }
  }
}

/// Where a [`BinaryOp`] lives in oxc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OxcBinary {
  Binary(BinaryOperator),
  Logical(LogicalOperator),
}

impl BinaryOp {
  /// The oxc operator, binary or logical.
  pub fn to_oxc(self) -> OxcBinary {
    match self {
      BinaryOp::EqEq => OxcBinary::Binary(BinaryOperator::Equality),
      BinaryOp::NotEq => OxcBinary::Binary(BinaryOperator::Inequality),
      BinaryOp::EqEqEq => OxcBinary::Binary(BinaryOperator::StrictEquality),
      BinaryOp::NotEqEq => OxcBinary::Binary(BinaryOperator::StrictInequality),
      BinaryOp::Lt => OxcBinary::Binary(BinaryOperator::LessThan),
      BinaryOp::LtEq => OxcBinary::Binary(BinaryOperator::LessEqualThan),
      BinaryOp::Gt => OxcBinary::Binary(BinaryOperator::GreaterThan),
      BinaryOp::GtEq => OxcBinary::Binary(BinaryOperator::GreaterEqualThan),
      BinaryOp::LShift => OxcBinary::Binary(BinaryOperator::ShiftLeft),
      BinaryOp::RShift => OxcBinary::Binary(BinaryOperator::ShiftRight),
      BinaryOp::ZeroFillRShift => OxcBinary::Binary(BinaryOperator::ShiftRightZeroFill),
      BinaryOp::Add => OxcBinary::Binary(BinaryOperator::Addition),
      BinaryOp::Sub => OxcBinary::Binary(BinaryOperator::Subtraction),
      BinaryOp::Mul => OxcBinary::Binary(BinaryOperator::Multiplication),
      BinaryOp::Div => OxcBinary::Binary(BinaryOperator::Division),
      BinaryOp::Mod => OxcBinary::Binary(BinaryOperator::Remainder),
      BinaryOp::BitOr => OxcBinary::Binary(BinaryOperator::BitwiseOR),
      BinaryOp::BitXor => OxcBinary::Binary(BinaryOperator::BitwiseXOR),
      BinaryOp::BitAnd => OxcBinary::Binary(BinaryOperator::BitwiseAnd),
      BinaryOp::In => OxcBinary::Binary(BinaryOperator::In),
      BinaryOp::InstanceOf => OxcBinary::Binary(BinaryOperator::Instanceof),
      BinaryOp::Exp => OxcBinary::Binary(BinaryOperator::Exponential),
      BinaryOp::LogicalOr => OxcBinary::Logical(LogicalOperator::Or),
      BinaryOp::LogicalAnd => OxcBinary::Logical(LogicalOperator::And),
      BinaryOp::NullishCoalescing => OxcBinary::Logical(LogicalOperator::Coalesce),
    }
  }
}

impl From<UnaryOperator> for UnaryOp {
  fn from(op: UnaryOperator) -> Self {
    match op {
      UnaryOperator::UnaryPlus => UnaryOp::Plus,
      UnaryOperator::UnaryNegation => UnaryOp::Minus,
      UnaryOperator::LogicalNot => UnaryOp::Bang,
      UnaryOperator::BitwiseNot => UnaryOp::Tilde,
      UnaryOperator::Typeof => UnaryOp::TypeOf,
      UnaryOperator::Void => UnaryOp::Void,
      UnaryOperator::Delete => UnaryOp::Delete,
    }
  }
}

impl From<UnaryOp> for UnaryOperator {
  fn from(op: UnaryOp) -> Self {
    match op {
      UnaryOp::Plus => UnaryOperator::UnaryPlus,
      UnaryOp::Minus => UnaryOperator::UnaryNegation,
      UnaryOp::Bang => UnaryOperator::LogicalNot,
      UnaryOp::Tilde => UnaryOperator::BitwiseNot,
      UnaryOp::TypeOf => UnaryOperator::Typeof,
      UnaryOp::Void => UnaryOperator::Void,
      UnaryOp::Delete => UnaryOperator::Delete,
    }
  }
}

impl From<UpdateOperator> for UpdateOp {
  fn from(op: UpdateOperator) -> Self {
    match op {
      UpdateOperator::Increment => UpdateOp::PlusPlus,
      UpdateOperator::Decrement => UpdateOp::MinusMinus,
    }
  }
}

impl From<AssignmentOperator> for AssignOp {
  fn from(op: AssignmentOperator) -> Self {
    match op {
      AssignmentOperator::Assign => AssignOp::Assign,
      AssignmentOperator::Addition => AssignOp::AddAssign,
      AssignmentOperator::Subtraction => AssignOp::SubAssign,
      AssignmentOperator::Multiplication => AssignOp::MulAssign,
      AssignmentOperator::Division => AssignOp::DivAssign,
      AssignmentOperator::Remainder => AssignOp::ModAssign,
      AssignmentOperator::Exponential => AssignOp::ExpAssign,
      AssignmentOperator::ShiftLeft => AssignOp::LShiftAssign,
      AssignmentOperator::ShiftRight => AssignOp::RShiftAssign,
      AssignmentOperator::ShiftRightZeroFill => AssignOp::ZeroFillRShiftAssign,
      AssignmentOperator::BitwiseOR => AssignOp::BitOrAssign,
      AssignmentOperator::BitwiseXOR => AssignOp::BitXorAssign,
      AssignmentOperator::BitwiseAnd => AssignOp::BitAndAssign,
      AssignmentOperator::LogicalOr => AssignOp::OrAssign,
      AssignmentOperator::LogicalAnd => AssignOp::AndAssign,
      AssignmentOperator::LogicalNullish => AssignOp::NullishAssign,
    }
  }
}
