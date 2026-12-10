use std::{fs, path::Path};

/// Write `text` at `p`, making the folders above it.
pub fn w(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
