use crate::enums::{
  property_validation_mode::PropertyValidationMode, style_resolution::StyleResolution,
};

/// The options the CSS core reads. `stylex_oxc::options` builds them from the plugin options.
#[derive(Clone, Debug)]
pub struct StyleXStateOptions {
  pub dev: bool,
  pub test: bool,
  pub debug: bool,
  pub property_validation_mode: PropertyValidationMode,
  pub enable_media_query_order: bool,
  pub enable_logical_styles_polyfill: bool,
  pub enable_legacy_value_flipping: bool,
  pub enable_ltr_rtl_comments: bool,
  pub enable_minified_keys: bool,
  pub enable_font_size_px_to_rem: bool,
  pub class_name_prefix: String,
  pub style_resolution: StyleResolution,
}

impl Default for StyleXStateOptions {
  fn default() -> Self {
    StyleXStateOptions {
      dev: false,
      test: false,
      debug: false,
      property_validation_mode: PropertyValidationMode::Silent,
      enable_media_query_order: true,
      enable_logical_styles_polyfill: false,
      enable_legacy_value_flipping: false,
      enable_ltr_rtl_comments: false,
      enable_minified_keys: true,
      enable_font_size_px_to_rem: false,
      class_name_prefix: "x".to_string(),
      style_resolution: StyleResolution::PropertySpecificity,
    }
  }
}

thread_local! {
  /// The default options, built once per thread.
  static DEFAULT_OPTIONS: StyleXStateOptions = StyleXStateOptions::default();
}

/// Reads the thread's shared default options.
pub fn with_default_options<R>(read: impl FnOnce(&StyleXStateOptions) -> R) -> R {
  DEFAULT_OPTIONS.with(read)
}
