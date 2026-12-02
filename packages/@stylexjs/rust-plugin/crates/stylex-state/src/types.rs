use std::cell::OnceCell;
use std::rc::Rc;
use std::sync::Arc;

use stylex_utils::collections::FxIndexMap as IndexMap;
use rustc_hash::FxHashMap;
use stylex_oxc_ast::{
  Atom, Id, SourceFile,
  ast::{ArrowFunctionExpression, IdentifierReference, Program},
  span::Span,
};
use stylex_utils::collections::FxIndexMap;

use crate::{
  evaluate_result_value::EvaluateResultValue, flat_compiled_styles_value::FlatCompiledStylesValue,
};
use stylex_types::enums::data_structures::injectable_style::InjectableStyleKind;
use stylex_types::structures::style_key::{ClassName, RuleKey};

use crate::{functions::FunctionConfigType, state_manager::StateManager};
use stylex_state_index::key_span_index::KeySpanIndex;
use stylex_structures::{inline_style::InlineStyle, named_import_source::ImportSources};

pub type FlatCompiledStyles = IndexMap<String, Rc<FlatCompiledStylesValue>>;
/// A dynamic style retains the complete authored arrow (including TS/Flow annotations), with only its returned body rewritten by creation.
/// The arrow is an arena clone owned by no tree.
#[derive(Clone, Debug)]
pub struct DynamicFunction<'a> {
  pub original: &'a ArrowFunctionExpression<'a>,
  pub inline_styles: TInlineStyles<'a>,
}

/// SWC's derived `PartialEq`: the arrow compares as a node, spans and contexts included.
impl PartialEq for DynamicFunction<'_> {
  fn eq(&self, other: &Self) -> bool {
    self.inline_styles == other.inline_styles
      && (std::ptr::eq(self.original, other.original)
        || stylex_utils::hash::stable_hash_spanned_arrow(self.original)
          == stylex_utils::hash::stable_hash_spanned_arrow(other.original))
  }
}

pub type DynamicFns<'a> = IndexMap<String, DynamicFunction<'a>>;

/// An author's own arrow, ready to be applied to evaluated arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct EvaluationFailure {
  pub message: String,
  pub span: Span,
  pub plain: bool,
}
pub type CallbackOperation<'a> = dyn Fn(
    Vec<EvaluateResultValue<'a>>,
    &mut StateManager<'a>,
  ) -> Result<EvaluateResultValue<'a>, EvaluationFailure>
  + 'a;
pub type OverlayOperation<'a> = dyn Fn(
    Vec<EvaluateResultValue<'a>>,
    &mut StateManager<'a>,
    &rustc_hash::FxHashMap<Id<'a>, EvaluateResultValue<'a>>,
  ) -> Result<EvaluateResultValue<'a>, EvaluationFailure>
  + 'a;
pub struct EvaluatedFunction<'a> {
  /// The author's arrow, an arena clone owned by no tree.
  pub original: &'a ArrowFunctionExpression<'a>,
  pub invoke: Rc<CallbackOperation<'a>>,
  pub invoke_with_overlays: Rc<OverlayOperation<'a>>,
  pub budget: Option<stylex_js::native::BudgetLease>,
}
impl<'a> std::ops::Deref for EvaluatedFunction<'a> {
  type Target = CallbackOperation<'a>;
  fn deref(&self) -> &Self::Target {
    self.invoke.as_ref()
  }
}
pub type EvaluationCallback<'a> = Rc<EvaluatedFunction<'a>>;
pub type FunctionMapMemberExpression<'a> =
  FxHashMap<ImportSources, Box<FxHashMap<Atom, Box<FunctionConfigType<'a>>>>>;
pub type FunctionMapIdentifiers<'a> = FxHashMap<Atom, Box<FunctionConfigType<'a>>>;

/// The entries a single function-map name carries, standing for a plain JS object on the reference implementation's side.
pub type FunctionConfigMap<'a> = FxIndexMap<Atom, FunctionConfigType<'a>>;

pub type StylesObjectMap = IndexMap<String, Rc<FlatCompiledStyles>>;
pub type InjectableStylesMap = IndexMap<RuleKey, Rc<InjectableStyleKind>>;
pub type ClassPathsMap = IndexMap<String, Rc<ClassPathsInNamespace>>;
pub(crate) type ClassesToOriginalPaths = IndexMap<String, Vec<String>>;
pub type ClassNameToOriginalPaths = IndexMap<ClassName, Vec<String>>;
pub type ClassPathsInNamespace = ClassesToOriginalPaths;
pub type TInlineStyles<'a> = IndexMap<String, Box<InlineStyle<'a>>>;

#[derive(Clone, Debug)]
pub(crate) struct InjectImportIdents<'a> {
  pub(crate) module: &'a IdentifierReference<'a>,
  pub(crate) var: &'a IdentifierReference<'a>,
}

#[derive(Clone, Debug)]
pub(crate) struct SeenModuleSource<'a> {
  /// The module's own source, parsed (an arena copy owned by no tree).
  pub(crate) module: &'a Program<'a>,
  /// The file the module was parsed from, kept whole so its text costs nothing to hand back.
  pub(crate) source_file: Option<Arc<SourceFile>>,
  /// Where every namespace key of `module` is written, built on the first debug-path lookup that needs it and dropped with the module it indexes.
  pub(crate) key_span_index: OnceCell<KeySpanIndex>,
}
