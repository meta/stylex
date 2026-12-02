//! `swc_core`'s module paths over the SWC crates the StyleX compiler uses.
//!
//! The compiler core consumes `swc_ecma_ast` as its IR (see
//! `docs/oxc-front-end.md`). This crate is what the workspace calls
//! `swc_core`: it re-exports the IR crates directly, and the SWC parser,
//! codegen and transforms from the real `swc_core` only when a library feature
//! asks for them. An oxc-only build therefore links the IR and no SWC library
//! code.

#[cfg(feature = "swc_atoms")]
pub use swc_atoms as atoms;

#[cfg(feature = "common")]
pub mod common {
  pub use swc_common::*;
}

#[cfg(feature = "ecma_ast")]
pub mod ecma {
  pub mod ast {
    pub use swc_ecma_ast::*;
  }

  pub mod atoms {
    pub use swc_atoms::*;
  }

  #[cfg(feature = "ecma_visit")]
  pub mod visit {
    pub use swc_ecma_visit::*;
  }

  #[cfg(feature = "ecma_utils")]
  pub mod utils {
    pub use swc_ecma_utils::*;
  }

  #[cfg(feature = "ecma_parser")]
  pub mod parser {
    pub use swc_core_lib::ecma::parser::*;
  }

  #[cfg(feature = "ecma_codegen")]
  pub mod codegen {
    pub use swc_core_lib::ecma::codegen::*;
  }

  #[cfg(any(feature = "ecma_transforms", feature = "testing_transform"))]
  pub mod transforms {
    pub use swc_core_lib::ecma::transforms::*;
  }
}

#[cfg(feature = "ecma_plugin_transform")]
pub mod plugin {
  pub use swc_core_lib::plugin::*;
}
