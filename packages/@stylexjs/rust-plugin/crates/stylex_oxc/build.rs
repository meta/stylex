fn main() {
  napi_build::setup();

  // Keep the build machine's paths out of the addon (scripts/build.cjs remaps source paths).
  let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
  let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
  if os == "macos" {
    // ld64 records the output path as the dylib's install name. Node loads addons by path.
    println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/stylex_oxc.node");
  }
  if os == "windows" && env == "msvc" {
    // Record the .pdb file name and a content hash, not the absolute path and link time.
    println!("cargo:rustc-cdylib-link-arg=/PDBALTPATH:%_PDB%");
    println!("cargo:rustc-cdylib-link-arg=/Brepro");
  }
}
