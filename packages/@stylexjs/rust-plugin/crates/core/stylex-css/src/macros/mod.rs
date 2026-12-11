//! Panic macros with `[StyleX]`-prefixed messages. The addon catches the panic and reports the
//! message without the prefix (`stylex_oxc::host::panic_message`).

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
