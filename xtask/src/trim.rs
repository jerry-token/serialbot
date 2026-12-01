// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Keeps `target/` under a size cap.
//!
//! Every build leaves a new test executable per crate behind while the old
//! ones stay, and incremental caches grow with every change: a busy working
//! copy reached tens of gigabytes. When `target/` is over the cap, this
//! removes, in order and only until it is under the cap again:
//!
//! 1. test and binary executables in `<profile>/deps` that a newer build of
//!    the same name replaced (the newest of each name stays, so the latest
//!    build can still be run and debugged);
//! 2. the incremental caches (`<profile>/incremental`);
//! 3. what other commands build: `release`, `llvm-cov-target`, app bundles;
//! 4. finally everything else in the profiles (libraries, build scripts,
//!    fingerprints): the next build starts over, but the newest programs and
//!    test executables stay and still run, being linked statically.
//!
//! Under the cap nothing is touched. `cargo xtask trim` runs it on its own;
//! `cargo xtask check` (and so the pre-commit hook) runs it at the end.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The cap when `SERIALBOT_TARGET_CAP_GB` is not set.
pub(crate) const DEFAULT_CAP_GB: u64 = 20;

const GB: u64 = 1024 * 1024 * 1024;

/// What a trim did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    /// Size of `target/` before, in bytes.
    pub(crate) before: u64,
    /// Size after.
    pub(crate) after: u64,
    /// What was removed, in order, as paths relative to `target/`.
    pub(crate) removed: Vec<String>,
}

/// The cap in bytes from `SERIALBOT_TARGET_CAP_GB` (whole gigabytes), or
/// `None` when it is `off` or `0`. Unset or unreadable: [`DEFAULT_CAP_GB`].
#[must_use]
pub(crate) fn cap_from_env(value: Option<&str>) -> Option<u64> {
    match value.map(str::trim) {
        Some("off" | "0") => None,
        Some(v) => Some(v.parse::<u64>().unwrap_or(DEFAULT_CAP_GB) * GB),
        None => Some(DEFAULT_CAP_GB * GB),
    }
}

/// Brings `target` under `cap` bytes (see the module docs).
///
/// # Errors
/// When `target` cannot be read; files that cannot be removed (a running
/// test executable on Windows) are skipped.
pub(crate) fn trim(target: &Path, cap: u64) -> io::Result<Report> {
    let before = size(target)?;
    let mut report = Report {
        before,
        after: before,
        removed: Vec::new(),
    };
    if before <= cap {
        return Ok(report);
    }
    let profiles = profiles(target)?;
    let mut steps: Vec<PathBuf> = Vec::new();
    for profile in &profiles {
        steps.extend(replaced_executables(&profile.join("deps"))?);
    }
    for profile in &profiles {
        steps.push(profile.join("incremental"));
    }
    for other in [
        "release",
        "llvm-cov-target",
        "debug/bundle",
        "release/bundle",
    ] {
        steps.push(target.join(other));
    }
    for profile in &profiles {
        steps.extend(rebuildable(profile)?);
    }
    for path in steps {
        if report.after <= cap {
            break;
        }
        if !path.exists() {
            continue;
        }
        let freed = size(&path)?;
        let gone = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if gone.is_ok() {
            report.after = report.after.saturating_sub(freed);
            let shown = path.strip_prefix(target).unwrap_or(&path);
            report.removed.push(slashed(shown));
        }
    }
    Ok(report)
}

/// The build profiles in `target` (`debug`, `release`, `debug` of a target
/// triple…): every directory with a `deps` folder, up to two levels down.
fn profiles(target: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(target)? {
        let dir = entry?.path();
        if !dir.is_dir() {
            continue;
        }
        if dir.join("deps").is_dir() {
            found.push(dir);
        } else if let Ok(inner) = fs::read_dir(&dir) {
            for entry in inner.flatten() {
                let sub = entry.path();
                if sub.join("deps").is_dir() {
                    found.push(sub);
                }
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Everything in `profile` but its programs (files directly in it, such as
/// `serialbot`) and the newest executable of each name in `deps`.
fn rebuildable(profile: &Path) -> io::Result<Vec<PathBuf>> {
    let Ok(entries) = fs::read_dir(profile) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if !path.is_dir() {
            continue;
        }
        if path.file_name().is_some_and(|n| n == "deps") {
            let old = replaced_executables(&path)?;
            for file in fs::read_dir(&path)? {
                let file = file?.path();
                if executable_name(&file).is_none() || old.contains(&file) {
                    out.push(file);
                }
            }
        } else {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

/// Executables in `deps` (named `<name>-<16 hex digits>`, `.exe` on
/// Windows) that a newer file of the same name replaced; oldest first.
fn replaced_executables(deps: &Path) -> io::Result<Vec<PathBuf>> {
    let Ok(entries) = fs::read_dir(deps) else {
        return Ok(Vec::new());
    };
    let mut by_name: HashMap<String, Vec<(SystemTime, PathBuf)>> = HashMap::new();
    for entry in entries {
        let path = entry?.path();
        let Some(name) = executable_name(&path) else {
            continue;
        };
        let modified = fs::metadata(&path)?.modified()?;
        by_name.entry(name).or_default().push((modified, path));
    }
    let mut old = Vec::new();
    for mut builds in by_name.into_values() {
        builds.sort();
        builds.pop();
        old.extend(builds);
    }
    old.sort();
    Ok(old.into_iter().map(|(_, path)| path).collect())
}

/// `name` for a file `name-<16 hex>` or `name-<16 hex>.exe`; `None` for
/// libraries, dependency lists and anything else.
fn executable_name(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let file = path.file_name()?.to_str()?;
    let stem = file.strip_suffix(".exe").unwrap_or(file);
    if stem.contains('.') {
        return None;
    }
    let (name, hash) = stem.rsplit_once('-')?;
    let is_hash = hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit());
    (is_hash && !name.is_empty()).then(|| name.to_owned())
}

/// Bytes in `path`, a file or a directory tree (links not followed).
fn size(path: &Path) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return Ok(meta.len());
    }
    let mut total = 0;
    for entry in fs::read_dir(path)? {
        total += size(&entry?.path())?;
    }
    Ok(total)
}

/// "12.3 GB" for a byte count.
#[must_use]
pub(crate) fn gigabytes(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss, reason = "one decimal is shown")]
    let gb = bytes as f64 / GB as f64;
    format!("{gb:.1} GB")
}

/// `path` with `/` between its parts on every system, so reports and tests
/// read the same on Windows.
fn slashed(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A fake `target/` in a fresh temporary directory.
    struct Target(PathBuf);

    impl Target {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("xtask-trim-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A file of `bytes` bytes, modified `age` seconds ago.
        fn file(&self, path: &str, bytes: usize, age: u64) -> PathBuf {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, vec![0u8; bytes]).unwrap();
            let when = SystemTime::now() - Duration::from_secs(age);
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(when)
                .unwrap();
            path
        }
    }

    impl Drop for Target {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reported_paths_use_slashes() {
        let path = Path::new("debug").join("incremental").join("a");
        assert_eq!(slashed(&path), "debug/incremental/a");
    }

    #[test]
    fn under_the_cap_nothing_is_touched() {
        let t = Target::new("under");
        let old = t.file("debug/deps/serialbot_cli-0123456789abcdef", 100, 100);
        t.file("debug/deps/serialbot_cli-fedcba9876543210", 100, 10);
        let report = trim(&t.0, 1000).unwrap();
        assert_eq!(report.removed, Vec::<String>::new());
        assert_eq!((report.before, report.after), (200, 200));
        assert!(old.exists());
    }

    #[test]
    fn replaced_executables_go_first_and_the_newest_build_stays() {
        let t = Target::new("executables");
        let oldest = t.file("debug/deps/serialbot_cli-0000000000000001", 400, 300);
        let older = t.file("debug/deps/serialbot_cli-0000000000000002", 400, 200);
        let newest = t.file("debug/deps/serialbot_cli-0000000000000003", 400, 10);
        let lib = t.file("debug/deps/libtokio-00000000000000aa.rlib", 400, 900);
        let list = t.file("debug/deps/serialbot_cli-0000000000000001.d", 10, 900);
        let only = t.file("debug/deps/xtask-00000000000000bb", 400, 900);
        let incremental = t.file("debug/incremental/x/a.bin", 400, 5);
        // 2,410 bytes; a cap of 1,700 is met once both old builds are gone.
        let report = trim(&t.0, 1700).unwrap();
        assert!(!oldest.exists() && !older.exists());
        assert!(newest.exists() && lib.exists() && list.exists() && only.exists());
        assert!(incremental.exists(), "stops once under the cap");
        assert_eq!(report.removed.len(), 2);
        assert_eq!(report.after, 1610);
    }

    #[test]
    fn then_the_caches_and_other_builds_then_debug_itself() {
        let t = Target::new("order");
        t.file("debug/deps/libx-00000000000000aa.rlib", 1000, 5);
        t.file("debug/incremental/a/b.bin", 500, 5);
        t.file("release/serialbot", 500, 5);
        t.file("llvm-cov-target/debug/deps/x", 500, 5);
        let report = trim(&t.0, 1200).unwrap();
        assert_eq!(
            report.removed,
            ["debug/incremental", "release", "llvm-cov-target"]
        );
        assert_eq!(report.after, 1000);
        let program = t.file("debug/serialbot", 300, 5);
        let test = t.file("debug/deps/serialbot_cli-00000000000000cc", 300, 5);
        t.file("debug/build/x/out.o", 300, 5);
        t.file("debug/.fingerprint/x/hash", 3, 5);
        let report = trim(&t.0, 10).unwrap();
        assert_eq!(
            report.removed,
            [".fingerprint", "build", "deps/libx-00000000000000aa.rlib"]
                .map(|p| format!("debug/{p}"))
        );
        // The newest builds stay: they are what one runs and debugs.
        assert!(program.exists() && test.exists());
        assert_eq!(report.after, 600);
    }

    #[test]
    fn only_names_with_a_build_hash_count_as_executables() {
        let t = Target::new("names");
        for (name, expected) in [
            ("serialbot_cli-0123456789abcdef", Some("serialbot_cli")),
            ("serialbot_cli-0123456789abcdef.exe", Some("serialbot_cli")),
            ("serialbot_cli-0123456789abcdef.d", None),
            ("libserialbot_core-0123456789abcdef.rlib", None),
            ("serialbot-cli", None),
            ("x-0123456789abcdeg", None),
        ] {
            let path = t.file(&format!("deps/{name}"), 1, 1);
            assert_eq!(executable_name(&path).as_deref(), expected, "{name}");
        }
    }

    #[test]
    fn the_cap_comes_from_the_environment() {
        assert_eq!(cap_from_env(None), Some(DEFAULT_CAP_GB * GB));
        assert_eq!(cap_from_env(Some("8")), Some(8 * GB));
        assert_eq!(cap_from_env(Some(" off ")), None);
        assert_eq!(cap_from_env(Some("0")), None);
        assert_eq!(cap_from_env(Some("lots")), Some(DEFAULT_CAP_GB * GB));
        assert_eq!(gigabytes(3 * GB / 2), "1.5 GB");
    }
}
