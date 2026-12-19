//! The bundled data files (games, rulesets, learnsets, tier lists, the Pokédex, the UI font and icons), compiled into
//! the executable from the shared `src/main/resources` folder of the repository.

use include_dir::{Dir, include_dir};
use serde::de::DeserializeOwned;

static RESOURCES: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../src/main/resources");

/// The raw bytes of a bundled file, e.g. `ui/fonts/Fredoka-SemiBold.ttf`.
pub fn bytes(path: &str) -> Option<&'static [u8]> {
    RESOURCES.get_file(path).map(|file| file.contents())
}

/// Whether a bundled file exists.
pub fn exists(path: &str) -> bool {
    RESOURCES.get_file(path).is_some()
}

/// Reads a bundled YAML file. Hand-edited files are checked strictly: unknown keys are errors (see the
/// `deny_unknown_fields` on the file layouts), so typos do not go unnoticed.
pub fn read_yaml<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    let bytes = bytes(path).ok_or_else(|| format!("Missing resource: {path}"))?;
    serde_yaml::from_slice(bytes).map_err(|e| format!("Invalid resource {path}: {e}"))
}
