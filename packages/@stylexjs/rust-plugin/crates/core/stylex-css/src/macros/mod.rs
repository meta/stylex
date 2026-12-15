//! Panic macros with `[StyleX]`-prefixed messages. The addon strips the prefix when it reports.

/// Like `panic!()` but produces `[StyleX] <message>`.
#[macro_export]
macro_rules! stylex_panic {
  ($($arg:tt)+) => {
    panic!("[StyleX] {}", format_args!($($arg)+))
  };
}

/// Like `unreachable!()` but produces `[StyleX] [UNREACHABLE] <message>`.
#[macro_export]
macro_rules! stylex_unreachable {
  () => {
    panic!("[StyleX] [UNREACHABLE] entered unreachable code")
  };
  ($($arg:tt)+) => {
    panic!("[StyleX] [UNREACHABLE] {}", format_args!($($arg)+))
  };
}
