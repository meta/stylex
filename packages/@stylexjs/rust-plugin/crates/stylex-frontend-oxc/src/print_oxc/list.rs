//! SWC's `ListFormat` flags (`swc_ecma_ast::list`, Apache-2.0), only the
//! ones the layout rules read, as a plain `u32` set.

#![allow(non_upper_case_globals)]

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListFormat(u32);

impl ListFormat {
  pub(crate) const MultiLine: Self = Self(1 << 0);
  pub(crate) const PreserveLines: Self = Self(1 << 1);
  pub(crate) const BarDelimited: Self = Self(1 << 2);
  pub(crate) const AmpersandDelimited: Self = Self(1 << 3);
  pub(crate) const CommaDelimited: Self = Self(1 << 4);
  pub(crate) const DelimitersMask: Self = Self((1 << 2) | (1 << 3) | (1 << 4));
  pub(crate) const AllowTrailingComma: Self = Self(1 << 5);
  pub(crate) const Indented: Self = Self(1 << 6);
  pub(crate) const SpaceBetweenBraces: Self = Self(1 << 7);
  pub(crate) const SpaceBetweenSiblings: Self = Self(1 << 8);
  pub(crate) const Braces: Self = Self(1 << 9);
  pub(crate) const Parenthesis: Self = Self(1 << 10);
  pub(crate) const AngleBrackets: Self = Self(1 << 11);
  pub(crate) const SquareBrackets: Self = Self(1 << 12);
  pub(crate) const OptionalIfUndefined: Self = Self(1 << 13);
  pub(crate) const OptionalIfEmpty: Self = Self(1 << 14);
  pub(crate) const NoTrailingNewLine: Self = Self(1 << 16);
  pub(crate) const NoInterveningComments: Self = Self(1 << 17);
  pub(crate) const NoSpaceIfEmpty: Self = Self(1 << 18);
  pub(crate) const ForceTrailingComma: Self = Self(1 << 20);
  pub(crate) const CanSkipTrailingComma: Self = Self(1 << 21);

  const fn or(self, other: Self) -> Self {
    Self(self.0 | other.0)
  }

  const fn all(items: &[Self]) -> Self {
    let mut out = Self(0);
    let mut i = 0;
    while i < items.len() {
      out = out.or(items[i]);
      i += 1;
    }
    out
  }

  pub(crate) const Optional: Self = Self::all(&[Self::OptionalIfUndefined, Self::OptionalIfEmpty]);
  pub(crate) const MultiLineTypeLiteralMembers: Self =
    Self::all(&[Self::MultiLine, Self::Indented]);
  pub(crate) const TupleTypeElements: Self = Self::all(&[
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::Indented,
  ]);
  pub(crate) const UnionTypeConstituents: Self =
    Self::all(&[Self::BarDelimited, Self::SpaceBetweenSiblings]);
  pub(crate) const IntersectionTypeConstituents: Self =
    Self::all(&[Self::AmpersandDelimited, Self::SpaceBetweenSiblings]);
  pub(crate) const ObjectBindingPatternElements: Self = Self::all(&[
    Self::SpaceBetweenBraces,
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::NoSpaceIfEmpty,
  ]);
  pub(crate) const ArrayBindingPatternElements: Self = Self::all(&[
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::NoSpaceIfEmpty,
  ]);
  pub(crate) const ObjectLiteralExpressionProperties: Self = Self::all(&[
    Self::MultiLine,
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::SpaceBetweenBraces,
    Self::Indented,
    Self::Braces,
    Self::NoSpaceIfEmpty,
  ]);
  pub(crate) const ArrayLiteralExpressionElements: Self = Self::all(&[
    Self::PreserveLines,
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::Indented,
    Self::SquareBrackets,
  ]);
  pub(crate) const CommaListElements: Self =
    Self::all(&[Self::CommaDelimited, Self::SpaceBetweenSiblings]);
  pub(crate) const CallExpressionArguments: Self = Self::all(&[
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::Parenthesis,
  ]);
  pub(crate) const NewExpressionArguments: Self = Self::all(&[
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::Parenthesis,
    Self::OptionalIfUndefined,
  ]);
  pub(crate) const MultiLineBlockStatements: Self = Self::all(&[Self::Indented, Self::MultiLine]);
  pub(crate) const VariableDeclarationList: Self =
    Self::all(&[Self::CommaDelimited, Self::SpaceBetweenSiblings]);
  pub(crate) const ClassHeritageClauses: Self =
    Self::all(&[Self::CommaDelimited, Self::SpaceBetweenSiblings]);
  pub(crate) const ClassMembers: Self = Self::all(&[Self::Indented, Self::MultiLine]);
  pub(crate) const InterfaceMembers: Self = Self::all(&[Self::Indented, Self::MultiLine]);
  pub(crate) const EnumMembers: Self =
    Self::all(&[Self::CommaDelimited, Self::Indented, Self::MultiLine]);
  pub(crate) const CaseBlockClauses: Self = Self::all(&[Self::Indented, Self::MultiLine]);
  pub(crate) const NamedImportsOrExportsElements: Self = Self::all(&[
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::AllowTrailingComma,
    Self::SpaceBetweenBraces,
  ]);
  pub(crate) const JsxElementOrFragmentChildren: Self = Self::all(&[Self::NoInterveningComments]);
  pub(crate) const JsxElementAttributes: Self =
    Self::all(&[Self::SpaceBetweenSiblings, Self::NoInterveningComments]);
  pub(crate) const CaseOrDefaultClauseStatements: Self = Self::all(&[
    Self::Indented,
    Self::MultiLine,
    Self::NoTrailingNewLine,
    Self::OptionalIfEmpty,
  ]);
  pub(crate) const HeritageClauseTypes: Self =
    Self::all(&[Self::CommaDelimited, Self::SpaceBetweenSiblings]);
  pub(crate) const SourceFileStatements: Self =
    Self::all(&[Self::MultiLine, Self::NoTrailingNewLine]);
  pub(crate) const Decorators: Self = Self::all(&[Self::MultiLine, Self::Optional]);
  pub(crate) const TypeArguments: Self = Self::all(&[
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::AngleBrackets,
    Self::Optional,
  ]);
  pub(crate) const TypeParameters: Self = Self::all(&[
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::AngleBrackets,
    Self::Optional,
  ]);
  pub(crate) const Parameters: Self = Self::all(&[
    Self::CommaDelimited,
    Self::SpaceBetweenSiblings,
    Self::Parenthesis,
  ]);

  #[inline]
  pub(crate) fn contains(self, other: Self) -> bool {
    self.0 & other.0 == other.0
  }

  #[inline]
  pub(crate) fn intersects(self, other: Self) -> bool {
    self.0 & other.0 != 0
  }
}

impl std::ops::BitOr for ListFormat {
  type Output = Self;
  fn bitor(self, other: Self) -> Self {
    Self(self.0 | other.0)
  }
}

impl std::ops::BitOrAssign for ListFormat {
  fn bitor_assign(&mut self, other: Self) {
    self.0 |= other.0;
  }
}

impl std::ops::BitAnd for ListFormat {
  type Output = Self;
  fn bitand(self, other: Self) -> Self {
    Self(self.0 & other.0)
  }
}

impl std::ops::SubAssign for ListFormat {
  fn sub_assign(&mut self, other: Self) {
    self.0 &= !other.0;
  }
}
