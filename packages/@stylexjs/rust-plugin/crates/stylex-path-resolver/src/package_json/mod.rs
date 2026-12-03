use indexmap::IndexSet;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, default::Default, env, fs, fs::read_to_string};
use stylex_macros::stylex_panic;

use package_json::{PackageDependencies, PackageJsonManager};
use std::path::{Path, PathBuf};

use crate::file_system::find_closest_path;

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PackageJsonExtended {
  #[serde(skip_serializing_if = "Option::is_none")]
  pub name: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub main: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub module: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub dependencies: Option<PackageDependencies>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub dev_dependencies: Option<PackageDependencies>,
}

#[cfg_attr(coverage_nightly, coverage(off))]
pub fn get_package_json(
  path: &Path,
  package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
) -> (PackageJsonExtended, PackageJsonManager) {
  let (package_json_path, manager) = get_package_json_path(path);

  match package_json_path {
    Some(file) => {
      let file_path_string = file.display().to_string();
      let file_path = file_path_string.as_str();
      let data = package_json_seen.get(file_path).cloned().or_else(|| {
        let data = read_to_string(file_path);

        data.ok().map(|package_json_raw| {
          let json = serde_json::from_str::<PackageJsonExtended>(package_json_raw.as_str())
            .unwrap_or_else(|error| {
              stylex_panic!(
                "Failed to parse `{}` file. Error: {}.\n\nPossible reasons:\n\
                  - The JSON structure might be incorrect.\n\
                  - There might be a syntax error in the JSON.\n\
                  - Ensure all required fields are present and correctly formatted.",
                file_path_string,
                error
              );
            });

          package_json_seen.insert(file_path.to_string(), json.clone());
          json
        })
      });

      match data {
        Some(json) => (json, manager),
        None => stylex_panic!(
          "Failed to read package.json file: {}/{}",
          env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "<unknown>".into()),
          file.display()
        ),
      }
    },
    None => {
      stylex_panic!("No package.json found for path: {:?}", path.display());
    },
  }
}

/// Process-wide memo of package names, keyed by `package.json` path and
/// checked against the file's current contents on every use: the file is
/// read each time, and only parsed again when its bytes changed. Bounded:
/// cleared when it grows past `NAME_CACHE_CAP` entries.
mod name_cache {
  use rustc_hash::FxHashMap;
  use std::path::{Path, PathBuf};
  use std::sync::Mutex;

  const NAME_CACHE_CAP: usize = 512;
  /// Package file contents and the `name` read from them, by path.
  type NameCache = FxHashMap<PathBuf, (String, Option<String>)>;

  static CACHE: Mutex<Option<NameCache>> = Mutex::new(None);

  /// The name kept for `file` if its contents are still `bytes`.
  pub(super) fn get(file: &Path, bytes: &[u8]) -> Option<Option<String>> {
    let cache = CACHE.lock().ok()?;
    let (cached, name) = cache.as_ref()?.get(file)?;
    (cached.as_bytes() == bytes).then(|| name.clone())
  }

  pub(super) fn put(file: &Path, text: String, name: Option<String>) {
    if let Ok(mut cache) = CACHE.lock() {
      let cache = cache.get_or_insert_with(FxHashMap::default);
      if cache.len() >= NAME_CACHE_CAP {
        cache.clear();
      }
      cache.insert(file.to_path_buf(), (text, name));
    }
  }
}

/// The `name` of the `package.json` closest to `path`, as
/// `get_package_json(path, ..).0.name`, without parsing the file again while
/// its contents are unchanged. Read and parse failures take
/// `get_package_json`'s path, so they are reported as before.
#[cfg_attr(coverage_nightly, coverage(off))]
pub fn get_package_json_name(
  path: &Path,
  package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
) -> Option<String> {
  let (package_json_path, _) = get_package_json_path(path);
  let Some(file) = package_json_path else {
    return get_package_json(path, package_json_seen).0.name;
  };
  package_json_name_of(&file, path, package_json_seen)
}

/// The name in the `package.json` at `file`, which a walk from `path` found
/// (`path` is where a failed read reports from): what `get_package_json_name`
/// on the file's folder answers, without the second lookup of the file.
#[cfg_attr(coverage_nightly, coverage(off))]
pub fn package_json_name_at(
  file: &Path,
  path: &Path,
  package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
) -> Option<String> {
  package_json_name_of(file, path, package_json_seen)
}

/// The name in the `package.json` at `file` (found from `path`), read each
/// time and parsed only when its bytes differ from the last parse.
fn package_json_name_of(
  file: &Path,
  path: &Path,
  package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
) -> Option<String> {
  let file_path = file.display().to_string();
  if let Some(json) = package_json_seen.get(file_path.as_str()) {
    return json.name.clone();
  }
  // Bytes, so a hit is one comparison (the text was valid UTF-8 when kept).
  let Ok(bytes) = fs::read(file) else {
    return get_package_json(path, package_json_seen).0.name;
  };
  if let Some(name) = name_cache::get(file, &bytes) {
    return name;
  }
  let Ok(text) = String::from_utf8(bytes) else {
    return get_package_json(path, package_json_seen).0.name;
  };
  match serde_json::from_str::<PackageJsonExtended>(&text) {
    Ok(json) => {
      let name = json.name.clone();
      name_cache::put(file, text, name.clone());
      package_json_seen.insert(file_path, json);
      name
    },
    Err(_) => get_package_json(path, package_json_seen).0.name,
  }
}

#[cfg_attr(coverage_nightly, coverage(off))]
pub(crate) fn get_package_json_path(path: &Path) -> (Option<PathBuf>, PackageJsonManager) {
  let mut manager = PackageJsonManager::new();

  match manager.locate_closest_from(path) {
    Ok(file) => (Option::Some(file), manager),
    Err(error) => {
      stylex_panic!("Error: {}, path: {}", error, path.display());
    },
  }
}

pub fn find_closest_package_json(path: &Path) -> Option<PathBuf> {
  find_closest_path(path, "package.json")
}

pub fn find_closest_package_json_folder(path: &Path) -> Option<PathBuf> {
  find_closest_package_json(path).and_then(|path| path.parent().map(Path::to_path_buf))
}

pub fn find_closest_node_modules(path: &Path) -> Option<PathBuf> {
  find_closest_path(path, "node_modules")
}

/// Collects `node_modules` directories from `path` up to the repository root.
#[cfg_attr(coverage_nightly, coverage(off))]
pub fn recursive_find_node_modules(
  path: &Path,
  known_git_dir: Option<PathBuf>,
) -> IndexSet<PathBuf> {
  let mut node_modules_paths = IndexSet::new();

  if path.eq(Path::new("/")) {
    let root_node_modules = path.join("node_modules");

    if root_node_modules.exists() {
      node_modules_paths.insert(root_node_modules);
    }

    return node_modules_paths;
  }

  let Some(closest_node_modules_path) = find_closest_node_modules(path) else {
    return node_modules_paths;
  };

  node_modules_paths.insert(closest_node_modules_path.clone());

  if let Some(repository_git_dir) = known_git_dir.or_else(|| find_closest_path(path, ".git")) {
    let repository_root = repository_git_dir.parent().unwrap_or(Path::new("/"));

    let closest_modules_parent = closest_node_modules_path
      .parent()
      .and_then(|p| p.parent())
      .unwrap_or(Path::new("/"));

    if repository_root.eq(closest_modules_parent) {
      let root_node_modules = repository_root.join("node_modules");

      if root_node_modules.exists() {
        node_modules_paths.insert(root_node_modules);
      }
    } else if closest_modules_parent.starts_with(repository_root) {
      node_modules_paths.extend(recursive_find_node_modules(
        closest_modules_parent,
        Some(repository_git_dir),
      ));
    }
  }

  node_modules_paths
}

#[cfg_attr(coverage_nightly, coverage(off))]
pub(crate) fn get_package_json_deps(
  cwd: &Path,
  package_json_seen: &mut FxHashMap<String, PackageJsonExtended>,
) -> HashMap<String, String> {
  let (package_json, _) = get_package_json(cwd, package_json_seen);

  let mut package_dependencies = package_json.dependencies.unwrap_or_default();
  let package_dev_dependencies = package_json.dev_dependencies.unwrap_or_default();

  package_dependencies.extend(package_dev_dependencies);

  package_dependencies
}

#[cfg(test)]
mod tests;
