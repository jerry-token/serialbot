// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! SerialBot's version, shared by the app, `serialbot-cli` and the MCP
//! server.
//!
//! A release build is given its tag without the `v` (`0.3.0-beta.16`) in
//! `SERIALBOT_VERSION` at compile time (`.github/workflows/release.yml`); the
//! crates' own version (`0.3.0`) does not say which beta it is.

/// The version a release was built as, or `None` for a development build.
pub fn release_version() -> Option<&'static str> {
    from_build(option_env!("SERIALBOT_VERSION"))
}

/// SerialBot's version: the release's, or the crates' version (`0.3.0`) for a
/// development build.
pub fn version() -> &'static str {
    release_version().unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// The version given at build time, if it is set and not blank (a leading
/// `v` is dropped).
fn from_build(given: Option<&'static str>) -> Option<&'static str> {
    let v = given?.trim();
    let v = v.strip_prefix('v').unwrap_or(v);
    (!v.is_empty()).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_says_which_version_it_is() {
        assert_eq!(from_build(Some("0.3.0-beta.16")), Some("0.3.0-beta.16"));
        assert_eq!(from_build(Some(" v0.3.1 ")), Some("0.3.1"));
        assert_eq!(from_build(Some("  ")), None);
        assert_eq!(from_build(None), None);
        // This build: the release's version, or the crates' own.
        assert_eq!(
            version(),
            release_version().unwrap_or(env!("CARGO_PKG_VERSION"))
        );
    }
}
