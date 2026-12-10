//! What tests of a managed tree share: files written by path, days counted from today.
#![allow(dead_code)]

use std::fs;
use std::path::Path;

/// Write `text` at `root/rel`, making its folders.
pub fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// A day relative to today (UTC, `YYYY-MM-DD`): `day(-1)` is yesterday.
pub fn day(n: i64) -> String {
    cpt::clock::date(cpt::clock::now_unix() + n * 86_400)
}
