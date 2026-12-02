//! The grammar a file is parsed with.
//!
//! With the SWC front end this is SWC's own `Syntax`. An oxc-only build has no
//! SWC parser, so it uses a copy of the part of that type the compiler reads:
//! the same variants and fields, which the oxc front end maps to its dialects.

#[cfg(feature = "frontend-swc")]
pub(crate) use swc_ecma_parser::Syntax;

#[cfg(not(feature = "frontend-swc"))]
pub(crate) use lite::{FlowSyntax, Syntax, TsSyntax};

#[cfg(not(feature = "frontend-swc"))]
mod lite {
    /// JavaScript (SWC's `EsSyntax`, the fields the compiler sets).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct EsSyntax {
        pub jsx: bool,
        pub decorators: bool,
        pub decorators_before_export: bool,
        pub explicit_resource_management: bool,
    }

    /// TypeScript (SWC's `TsSyntax`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct TsSyntax {
        pub tsx: bool,
        pub decorators: bool,
    }

    /// Flow (SWC's `FlowSyntax`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct FlowSyntax {
        pub jsx: bool,
        pub all: bool,
        pub decorators: bool,
        pub enums: bool,
        pub components: bool,
        pub pattern_matching: bool,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Syntax {
        Es(EsSyntax),
        Typescript(TsSyntax),
        Flow(FlowSyntax),
    }

    impl Default for Syntax {
        fn default() -> Self {
            Self::Es(EsSyntax::default())
        }
    }

    impl Syntax {
        pub(crate) fn flow(self) -> bool {
            matches!(self, Self::Flow(_))
        }
    }
}
