//! Transforms one file and prints the output (debugging aid).
use stylex_swc_plugin::{transform_source, StyleXTransformOptions};

fn main() {
  let mut args = std::env::args().skip(1);
  let path = args.next().expect("a file");
  let options: StyleXTransformOptions = match args.next() {
    Some(json) => serde_json::from_str(&json).expect("options JSON"),
    None => StyleXTransformOptions::default(),
  };
  let source = std::fs::read_to_string(&path).expect("readable file");
  match transform_source(&source, &path, &options) {
    Ok(output) => println!("{}", output.code),
    Err(error) => println!("ERROR: {error:#}"),
  }
}
