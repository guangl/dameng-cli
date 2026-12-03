mod export;
mod input;
mod manifest;
mod restore;

use std::path::Path;

pub use export::{export, release_bundle};
pub use input::RestoreInput;
pub use restore::restore;

pub fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
