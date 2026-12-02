//! The compiler's nesting budgets over a parsed program.
//!
//! The parse is bounded by stack, but the core walks the tree recursively, so
//! the compiler refuses trees nested past fixed budgets, before the core runs.
//! The budgets and what counts toward them are the ones the SWC front end
//! enforced (statement depth, recursive expression and delimiter depth, and
//! a combined complexity), so the same inputs fail with the same message.

use stylex_oxc_ast::{
    ast::{
        ArrayAssignmentTarget, BindingPattern, BlockStatement, Class, Expression, FunctionBody,
        JSXElement, JSXFragment, JSXMemberExpression, ObjectAssignmentTarget, Statement,
        TSModuleBlock, TSNamespaceDeclarationBody, TSQualifiedName, TSType,
    },
    span::{GetSpan, Span},
    visit::{walk, Visit},
};

pub(crate) const MAX_SYNTAX_COMPLEXITY: usize = 2048;
pub(crate) const MAX_RECURSIVE_DEPTH: usize = 1024;
pub(crate) const MAX_STATEMENT_DEPTH: usize = 8192;

/// A tree over one of the budgets: where, and the message.
pub(crate) struct NestingExceeded {
    pub span: Span,
    budget: &'static str,
    limit: usize,
}

impl NestingExceeded {
    pub(crate) fn message(&self) -> String {
        format!(
            "Unexpected token `compiler {} exceeds {}`. Expected bounded syntax (split deeply \
             nested statements or chained expressions)",
            self.budget, self.limit
        )
    }
}

/// The first place `program` exceeds a budget, if any.
pub(crate) fn check(program: &stylex_oxc_ast::ast::Program<'_>) -> Option<NestingExceeded> {
    let mut check = NestingCheck::default();
    check.visit_program(program);
    check.exceeded
}

#[derive(Default)]
struct NestingCheck {
    statements: usize,
    expressions: usize,
    complexity: usize,
    exceeded: Option<NestingExceeded>,
}

impl NestingCheck {
    /// Enters one level; `None` when a budget is now exceeded and the subtree is skipped.
    fn enter(
        &mut self,
        span: Span,
        statements: usize,
        expressions: usize,
        complexity: usize,
    ) -> Option<(usize, usize, usize)> {
        if self.exceeded.is_some() {
            return None;
        }
        let saved = (self.statements, self.expressions, self.complexity);
        self.statements += statements;
        self.expressions += expressions;
        self.complexity += complexity;
        let exceeded = if self.statements > MAX_STATEMENT_DEPTH {
            Some(("statement/block nesting", MAX_STATEMENT_DEPTH))
        } else if self.expressions > MAX_RECURSIVE_DEPTH {
            Some((
                "recursive expression/delimiter nesting",
                MAX_RECURSIVE_DEPTH,
            ))
        } else if self.complexity > MAX_SYNTAX_COMPLEXITY {
            Some(("syntax nesting/complexity", MAX_SYNTAX_COMPLEXITY))
        } else {
            None
        };
        if let Some((budget, limit)) = exceeded {
            self.exceeded = Some(NestingExceeded {
                span,
                budget,
                limit,
            });
            return None;
        }
        Some(saved)
    }

    fn nest(
        &mut self,
        span: Span,
        statements: usize,
        expressions: usize,
        complexity: usize,
        children: impl FnOnce(&mut Self),
    ) {
        if let Some(saved) = self.enter(span, statements, expressions, complexity) {
            children(self);
            (self.statements, self.expressions, self.complexity) = saved;
        }
    }
}

impl<'a> Visit<'a> for NestingCheck {
    fn visit_statement(&mut self, node: &Statement<'a>) {
        // Try blocks count only as blocks; a switch also has its body.
        let statements = match node {
            Statement::IfStatement(_)
            | Statement::WhileStatement(_)
            | Statement::DoWhileStatement(_)
            | Statement::ForStatement(_)
            | Statement::ForInStatement(_)
            | Statement::ForOfStatement(_)
            | Statement::LabeledStatement(_)
            | Statement::WithStatement(_) => 1,
            Statement::SwitchStatement(_) => 2,
            _ => 0,
        };
        self.nest(node.span(), statements, 0, 0, |this| {
            walk::walk_statement(this, node)
        });
    }

    fn visit_block_statement(&mut self, node: &BlockStatement<'a>) {
        self.nest(node.span, 1, 0, 0, |this| {
            walk::walk_block_statement(this, node)
        });
    }

    fn visit_function_body(&mut self, node: &FunctionBody<'a>) {
        self.nest(node.span, 1, 0, 0, |this| {
            walk::walk_function_body(this, node)
        });
    }

    fn visit_ts_module_block(&mut self, node: &TSModuleBlock<'a>) {
        self.nest(node.span, 1, 0, 0, |this| {
            walk::walk_ts_module_block(this, node)
        });
    }

    fn visit_ts_namespace_declaration_body(&mut self, node: &TSNamespaceDeclarationBody<'a>) {
        // Each dot of `namespace a.b.c`: the inner declarations.
        let dotted = matches!(node, TSNamespaceDeclarationBody::TSNamespaceDeclaration(_));
        self.nest(node.span(), 0, 0, usize::from(dotted), |this| {
            walk::walk_ts_namespace_declaration_body(this, node)
        });
    }

    fn visit_class(&mut self, node: &Class<'a>) {
        self.nest(node.span, 0, 1, 1, |this| walk::walk_class(this, node));
    }

    fn visit_expression(&mut self, node: &Expression<'a>) {
        use Expression as E;
        let (expressions, complexity) = match node {
            // Leaves, and functions and classes, which count through their bodies.
            E::Identifier(_)
            | E::BooleanLiteral(_)
            | E::NullLiteral(_)
            | E::NumericLiteral(_)
            | E::BigIntLiteral(_)
            | E::RegExpLiteral(_)
            | E::StringLiteral(_)
            | E::ThisExpression(_)
            | E::Super(_)
            | E::ImportMeta(_)
            | E::NewTarget(_)
            | E::FunctionExpression(_)
            | E::ClassExpression(_) => (0, 0),
            E::TemplateLiteral(tpl) if tpl.expressions.is_empty() => (0, 0),
            // A prefix operator on a parenthesized operand counts through the parentheses.
            E::UnaryExpression(unary)
                if matches!(unary.argument, E::ParenthesizedExpression(_)) =>
            {
                (0, 0)
            }
            E::AwaitExpression(unary)
                if matches!(unary.argument, E::ParenthesizedExpression(_)) =>
            {
                (0, 0)
            }
            // Operator chains count only toward complexity.
            E::StaticMemberExpression(_)
            | E::ComputedMemberExpression(_)
            | E::PrivateFieldExpression(_)
            | E::CallExpression(_)
            | E::ImportExpression(_)
            | E::NewExpression(_)
            | E::BinaryExpression(_)
            | E::LogicalExpression(_)
            | E::PrivateInExpression(_)
            | E::AssignmentExpression(_)
            | E::ConditionalExpression(_)
            | E::TaggedTemplateExpression(_)
            | E::ChainExpression(_)
            | E::TSAsExpression(_)
            | E::TSSatisfiesExpression(_)
            | E::TSNonNullExpression(_)
            | E::TSTypeAssertion(_)
            | E::TSInstantiationExpression(_) => (0, 1),
            _ => (1, 1),
        };
        self.nest(node.span(), 0, expressions, complexity, |this| {
            walk::walk_expression(this, node)
        });
    }

    fn visit_ts_type(&mut self, node: &TSType<'a>) {
        let leaf = match node {
            TSType::TSThisType(_) | TSType::TSLiteralType(_) => true,
            TSType::TSTypeReference(reference) => reference.type_arguments.is_none(),
            _ => node.is_keyword(),
        };
        self.nest(node.span(), 0, usize::from(!leaf), 0, |this| {
            walk::walk_ts_type(this, node)
        });
    }

    fn visit_binding_pattern(&mut self, node: &BindingPattern<'a>) {
        let identifier = matches!(node, BindingPattern::BindingIdentifier(_));
        self.nest(node.span(), 0, usize::from(!identifier), 0, |this| {
            walk::walk_binding_pattern(this, node)
        });
    }

    fn visit_array_assignment_target(&mut self, node: &ArrayAssignmentTarget<'a>) {
        self.nest(node.span, 0, 1, 0, |this| {
            walk::walk_array_assignment_target(this, node)
        });
    }

    fn visit_object_assignment_target(&mut self, node: &ObjectAssignmentTarget<'a>) {
        self.nest(node.span, 0, 1, 0, |this| {
            walk::walk_object_assignment_target(this, node)
        });
    }

    fn visit_jsx_element(&mut self, node: &JSXElement<'a>) {
        self.nest(node.span, 0, 0, 1, |this| {
            walk::walk_jsx_element(this, node)
        });
    }

    fn visit_jsx_fragment(&mut self, node: &JSXFragment<'a>) {
        self.nest(node.span, 0, 0, 1, |this| {
            walk::walk_jsx_fragment(this, node)
        });
    }

    fn visit_jsx_member_expression(&mut self, node: &JSXMemberExpression<'a>) {
        self.nest(node.span, 0, 0, 1, |this| {
            walk::walk_jsx_member_expression(this, node)
        });
    }

    fn visit_ts_qualified_name(&mut self, node: &TSQualifiedName<'a>) {
        self.nest(node.span, 0, 0, 1, |this| {
            walk::walk_ts_qualified_name(this, node)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stylex_oxc_ast::allocator::Allocator;

    fn exceeded(source: &str) -> Option<String> {
        let source = source.to_owned();
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || {
                let allocator = Allocator::default();
                let parsed = stylex_frontend_oxc::parse_program(
                    &allocator,
                    &source,
                    stylex_frontend_oxc::Dialect::JavaScript,
                    stylex_frontend_oxc::SourceType::Module,
                )
                .expect("parses");
                check(&parsed.program).map(|error| error.message())
            })
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn deep_arrays_exceed_the_delimiter_budget() {
        let deep = format!("{}1{}", "[".repeat(1025), "]".repeat(1025));
        let message = exceeded(&format!("x = {deep};")).expect("over the budget");
        assert!(
            message.contains("recursive expression/delimiter nesting exceeds 1024"),
            "{message}"
        );
        let shallow = format!("{}1{}", "[".repeat(1000), "]".repeat(1000));
        assert!(exceeded(&format!("x = {shallow};")).is_none());
    }

    #[test]
    fn deep_statements_exceed_the_statement_budget() {
        let source = format!("function f(a) {{ {} return 1; }}", "if (a) ".repeat(9000));
        let message = exceeded(&source).expect("over the budget");
        assert!(
            message.contains("statement/block nesting exceeds 8192"),
            "{message}"
        );
        let source = format!("function f(a) {{ {} return 1; }}", "if (a) ".repeat(1000));
        assert!(exceeded(&source).is_none());
    }

    #[test]
    fn long_chains_count_toward_complexity_only() {
        let chain = format!("a{}", ".b".repeat(2100));
        let message = exceeded(&format!("x = {chain};")).expect("over the budget");
        assert!(
            message.contains("syntax nesting/complexity exceeds 2048"),
            "{message}"
        );
    }
}
