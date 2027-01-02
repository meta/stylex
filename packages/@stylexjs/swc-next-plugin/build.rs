fn main() {
  if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
    println!("cargo:rustc-link-arg=-zstack-size=16777216");
    println!("cargo:rustc-link-arg=--strip-debug");
    // Only permit imports supplied by the SWC plugin host.
    println!(
      "cargo:rustc-link-arg=--allow-undefined-file={}/swc-imports.txt",
      env!("CARGO_MANIFEST_DIR")
    );
  }
}
