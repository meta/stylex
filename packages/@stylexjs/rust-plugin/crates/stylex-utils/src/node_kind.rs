use std::path::Path;

use stylex_oxc_ast::{
  ast::{
    ChainElement, Declaration, Expression, Statement, TSType, TSTypeName, VariableDeclarationKind,
  },
  span::SourceType,
};

/// Returns the ESTree node kind of an expression for diagnostics, e.g. `"CallExpression"`.
/// Logical operators, optional chains and `super.x` follow Babel's names; nodes oxc splits or
/// joins differently from SWC keep the name SWC's node had (`import(x)` is a call, `<const>x`
/// is the `as` form, `#x in o` is a binary expression).
pub fn get_expr_node_kind(expr: &Expression<'_>) -> &'static str {
  match expr {
    Expression::ThisExpression(_) => "ThisExpression",
    Expression::ArrayExpression(_) => "ArrayExpression",
    Expression::ObjectExpression(_) => "ObjectExpression",
    Expression::FunctionExpression(_) => "FunctionExpression",
    Expression::UnaryExpression(_) => "UnaryExpression",
    Expression::UpdateExpression(_) => "UpdateExpression",
    Expression::LogicalExpression(_) => "LogicalExpression",
    Expression::BinaryExpression(_) | Expression::PrivateInExpression(_) => "BinaryExpression",
    Expression::AssignmentExpression(_) => "AssignmentExpression",
    Expression::StaticMemberExpression(_)
    | Expression::ComputedMemberExpression(_)
    | Expression::PrivateFieldExpression(_) => "MemberExpression",
    Expression::ConditionalExpression(_) => "ConditionalExpression",
    Expression::CallExpression(_) | Expression::ImportExpression(_) => "CallExpression",
    Expression::NewExpression(_) => "NewExpression",
    Expression::SequenceExpression(_) => "SequenceExpression",
    Expression::Identifier(_) => "Identifier",
    Expression::StringLiteral(_) => "StringLiteral",
    Expression::BooleanLiteral(_) => "BooleanLiteral",
    Expression::NullLiteral(_) => "NullLiteral",
    Expression::NumericLiteral(_) => "NumericLiteral",
    Expression::BigIntLiteral(_) => "BigIntLiteral",
    Expression::RegExpLiteral(_) => "RegExpLiteral",
    Expression::TemplateLiteral(_) => "TemplateLiteral",
    Expression::TaggedTemplateExpression(_) => "TaggedTemplateExpression",
    Expression::ArrowFunctionExpression(_) => "ArrowFunctionExpression",
    Expression::ClassExpression(_) => "ClassExpression",
    Expression::YieldExpression(_) => "YieldExpression",
    Expression::ImportMeta(_) | Expression::NewTarget(_) => "MetaProperty",
    Expression::AwaitExpression(_) => "AwaitExpression",
    Expression::ParenthesizedExpression(_) => "ParenthesizedExpression",
    Expression::JSXElement(_) => "JSXElement",
    Expression::JSXFragment(_) => "JSXFragment",
    Expression::TSTypeAssertion(assertion) => match is_const_type(&assertion.type_annotation) {
      true => "TSAsExpression",
      false => "TSTypeAssertion",
    },
    Expression::TSNonNullExpression(_) => "TSNonNullExpression",
    Expression::TSAsExpression(_) => "TSAsExpression",
    Expression::TSInstantiationExpression(_) => "TSInstantiationExpression",
    Expression::TSSatisfiesExpression(_) => "TSSatisfiesExpression",
    Expression::ChainExpression(chain) => match &chain.expression {
      ChainElement::CallExpression(_) => "OptionalCallExpression",
      ChainElement::TSNonNullExpression(_) => "TSNonNullExpression",
      _ => "OptionalMemberExpression",
    },
    // `super` alone is only ever a callee or a member object in SWC.
    Expression::Super(_) => "Super",
    Expression::V8IntrinsicExpression(_) => "Invalid",
  }
}

/// Whether a type is the `const` of `<const>x` and `x as const`.
fn is_const_type(ty: &TSType<'_>) -> bool {
  matches!(
    ty,
    TSType::TSTypeReference(reference)
      if reference.type_arguments.is_none()
        && matches!(&reference.type_name, TSTypeName::IdentifierReference(name) if name.name == "const")
  )
}

/// Returns the ESTree node kind of a statement for diagnostics, e.g. `"ForStatement"`.
pub fn get_stmt_node_kind(stmt: &Statement<'_>) -> &'static str {
  match stmt {
    Statement::BlockStatement(_) => "BlockStatement",
    Statement::EmptyStatement(_) => "EmptyStatement",
    Statement::DebuggerStatement(_) => "DebuggerStatement",
    Statement::WithStatement(_) => "WithStatement",
    Statement::ReturnStatement(_) => "ReturnStatement",
    Statement::LabeledStatement(_) => "LabeledStatement",
    Statement::BreakStatement(_) => "BreakStatement",
    Statement::ContinueStatement(_) => "ContinueStatement",
    Statement::IfStatement(_) => "IfStatement",
    Statement::SwitchStatement(_) => "SwitchStatement",
    Statement::ThrowStatement(_) => "ThrowStatement",
    Statement::TryStatement(_) => "TryStatement",
    Statement::WhileStatement(_) => "WhileStatement",
    Statement::DoWhileStatement(_) => "DoWhileStatement",
    Statement::ForStatement(_) => "ForStatement",
    Statement::ForInStatement(_) => "ForInStatement",
    Statement::ForOfStatement(_) => "ForOfStatement",
    Statement::ExpressionStatement(_) => "ExpressionStatement",
    Statement::ClassDeclaration(_) => "ClassDeclaration",
    Statement::FunctionDeclaration(_) => "FunctionDeclaration",
    // `using` declarations are a `VariableDeclaration` in ESTree too.
    Statement::VariableDeclaration(declaration) => match declaration.kind {
      VariableDeclarationKind::Var
      | VariableDeclarationKind::Let
      | VariableDeclarationKind::Const
      | VariableDeclarationKind::Using
      | VariableDeclarationKind::AwaitUsing => "VariableDeclaration",
    },
    Statement::TSInterfaceDeclaration(_) => "TSInterfaceDeclaration",
    Statement::TSTypeAliasDeclaration(_) => "TSTypeAliasDeclaration",
    Statement::TSEnumDeclaration(_) => "TSEnumDeclaration",
    Statement::TSExternalModuleDeclaration(_)
    | Statement::TSNamespaceDeclaration(_)
    | Statement::TSGlobalDeclaration(_) => "TSModuleDeclaration",
    Statement::TSImportEqualsDeclaration(_) => "TSImportEqualsDeclaration",
    Statement::ImportDeclaration(_) => "ImportDeclaration",
    Statement::ExportAllDeclaration(_) => "ExportAllDeclaration",
    Statement::ExportDefaultDeclaration(_) => "ExportDefaultDeclaration",
    Statement::ExportDeclaration(_)
    | Statement::ExportNamedDeclaration(_)
    | Statement::ExportFromDeclaration(_) => "ExportNamedDeclaration",
    Statement::TSExportAssignment(_) => "TSExportAssignment",
    Statement::TSNamespaceExportDeclaration(_) => "TSNamespaceExportDeclaration",
  }
}

/// The ESTree kind of a declaration, as [`get_stmt_node_kind`] names its statement.
pub fn get_decl_node_kind(decl: &Declaration<'_>) -> &'static str {
  match decl {
    Declaration::VariableDeclaration(_) => "VariableDeclaration",
    Declaration::FunctionDeclaration(_) => "FunctionDeclaration",
    Declaration::ClassDeclaration(_) => "ClassDeclaration",
    Declaration::TSTypeAliasDeclaration(_) => "TSTypeAliasDeclaration",
    Declaration::TSInterfaceDeclaration(_) => "TSInterfaceDeclaration",
    Declaration::TSEnumDeclaration(_) => "TSEnumDeclaration",
    Declaration::TSExternalModuleDeclaration(_)
    | Declaration::TSNamespaceDeclaration(_)
    | Declaration::TSGlobalDeclaration(_) => "TSModuleDeclaration",
    Declaration::TSImportEqualsDeclaration(_) => "TSImportEqualsDeclaration",
  }
}

/// Extensions where TypeScript disallows JSX, so `<T>` is a type parameter or assertion.
const TYPESCRIPT_WITHOUT_JSX_EXTENSIONS: [&str; 3] = ["ts", "mts", "cts"];

/// The grammar a module at `path` is read with: TypeScript, with JSX unless the extension is
/// TS-only. Matches `tsc`, Babel and Next.js; extensions are matched case-insensitively.
/// Replaces SWC's `syntax_for_file`.
pub fn source_type_for_file(path: &Path) -> SourceType {
  SourceType::ts().with_jsx(admits_jsx(path))
}

/// Whether an angle bracket in a module at `path` may open a JSX element.
pub fn admits_jsx(path: &Path) -> bool {
  !path
    .extension()
    .and_then(|extension| extension.to_str())
    .is_some_and(|extension| {
      TYPESCRIPT_WITHOUT_JSX_EXTENSIONS
        .iter()
        .any(|typescript| typescript.eq_ignore_ascii_case(extension))
    })
}

#[cfg(test)]
#[path = "tests/node_kind_test.rs"]
mod tests;
