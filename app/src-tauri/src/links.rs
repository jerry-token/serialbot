// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Web links the help page may open in the system browser or mail app.
//!
//! The UI cannot open arbitrary URLs: only the fixed set below is accepted,
//! so a compromised page cannot launch other programs through this path.

/// The project website.
pub const WEBSITE: &str = "https://serialbot.aiany.cc";
/// The source code and releases.
pub const REPOSITORY: &str = "https://github.com/jerry-token/serialbot";
/// Where bugs and ideas are reported.
pub const ISSUES: &str = "https://github.com/jerry-token/serialbot/issues";
/// The release page with all downloads.
pub const RELEASES: &str = "https://github.com/jerry-token/serialbot/releases";
/// Mail to the maintainer.
pub const SUPPORT_MAIL: &str = "mailto:support@aiany.cc";

/// Every link the help page may open.
pub const ALLOWED: [&str; 5] = [WEBSITE, REPOSITORY, ISSUES, RELEASES, SUPPORT_MAIL];

/// Returns `url` if it is one of [`ALLOWED`] (exact match) or a page or
/// download of one release ([`is_release_link`]), otherwise an error naming
/// it.
pub fn checked(url: &str) -> Result<&str, String> {
    if ALLOWED.contains(&url) || is_release_link(url) {
        Ok(url)
    } else {
        Err(format!("not a SerialBot link: {url}"))
    }
}

/// Whether `url` is one release's page (`…/releases/tag/v0.3.0-beta.17`) or
/// one of its files (`…/releases/download/v0.3.0-beta.17/SerialBot_0.3.0_x64-setup.exe`):
/// under [`RELEASES`], made only of letters, digits and `-._/`, with no
/// `..`, query or fragment.
pub fn is_release_link(url: &str) -> bool {
    let Some(rest) = url.strip_prefix(RELEASES).and_then(|r| r.strip_prefix('/')) else {
        return false;
    };
    let safe = rest
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '/'));
    let tag = rest
        .strip_prefix("tag/")
        .is_some_and(|t| !t.is_empty() && !t.contains('/'));
    let file = rest.strip_prefix("download/").is_some_and(|f| {
        let mut parts = f.split('/');
        matches!((parts.next(), parts.next(), parts.next()), (Some(t), Some(n), None)
            if !t.is_empty() && !n.is_empty())
    });
    safe && !rest.contains("..") && (tag || file)
}

/// Opens an allowed link with the system's default handler (browser or
/// mail app) without waiting for it.
pub fn open(url: &str) -> Result<(), String> {
    let url = checked(url)?;
    open::that_detached(url).map_err(|e| format!("could not open {url}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_exactly_the_listed_links() {
        for url in ALLOWED {
            assert_eq!(checked(url), Ok(url));
        }
    }

    #[test]
    fn accepts_the_pages_and_files_of_a_release() {
        for url in [
            "https://github.com/jerry-token/serialbot/releases/tag/v0.3.0-beta.17",
            "https://github.com/jerry-token/serialbot/releases/download/v0.3.0-beta.17/SerialBot_0.3.0_x64-setup.exe",
            "https://github.com/jerry-token/serialbot/releases/download/v1.0.0/SerialBot_1.0.0_universal.dmg",
        ] {
            assert_eq!(checked(url), Ok(url));
        }
        for url in [
            "https://github.com/jerry-token/serialbot/releases/",
            "https://github.com/jerry-token/serialbot/releases/tag/",
            "https://github.com/jerry-token/serialbot/releases/tag/v1/x",
            "https://github.com/jerry-token/serialbot/releases/download/v1",
            "https://github.com/jerry-token/serialbot/releases/download/v1/",
            "https://github.com/jerry-token/serialbot/releases/download/v1/a/b.exe",
            "https://github.com/jerry-token/serialbot/releases/download/../../evil/x.exe",
            "https://github.com/jerry-token/serialbot/releases/tag/v1?x=1",
            "https://github.com/jerry-token/serialbot/releases/tag/v1#x",
            "https://github.com/jerry-token/serialbot/releases/tag/v1 calc",
            "https://github.com/jerry-token/serialbot/releasesX/tag/v1",
            "https://github.com/other/serialbot/releases/tag/v1",
            "http://github.com/jerry-token/serialbot/releases/tag/v1",
        ] {
            assert!(!is_release_link(url), "{url}");
            assert!(checked(url).is_err(), "{url}");
        }
    }

    #[test]
    fn refuses_anything_else() {
        for url in [
            "",
            "https://serialbot.aiany.cc/../evil",
            "https://serialbot.aiany.cc.evil.example",
            "https://github.com/jerry-token/serialbot/issues/new?x=1",
            "file:///etc/passwd",
            "calc.exe",
        ] {
            let err = checked(url).unwrap_err();
            assert!(err.contains("not a SerialBot link"), "{err}");
        }
        assert!(open("file:///etc/passwd").is_err());
    }
}
