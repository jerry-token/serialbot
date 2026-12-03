// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! The fonts installed on this computer, for the log font setting.

use std::sync::OnceLock;

use serde::Serialize;

/// Font families by name, monospaced ones apart (they keep columns lined
/// up, so they are offered first).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FontList {
    /// Families with a monospaced face.
    pub monospace: Vec<String>,
    /// Every other family.
    pub other: Vec<String>,
}

/// Groups faces given as (family, monospaced) into families: a family is
/// monospaced when any of its faces is. Names are trimmed, empty ones and
/// hidden system fonts (names starting with `.`, as on macOS) and emoji
/// fonts are left out,
/// and each list is sorted without regard to case.
pub fn group(faces: impl IntoIterator<Item = (String, bool)>) -> FontList {
    let mut families = std::collections::BTreeMap::<String, (String, bool)>::new();
    for (name, mono) in faces {
        let name = name.trim();
        // Emoji fonts claim to be monospaced but have no letters.
        if name.is_empty() || name.starts_with('.') || name.to_lowercase().contains("emoji") {
            continue;
        }
        let entry = families
            .entry(name.to_lowercase())
            .or_insert_with(|| (name.to_owned(), false));
        entry.1 |= mono;
    }
    let mut list = FontList::default();
    for (name, mono) in families.into_values() {
        if mono {
            list.monospace.push(name);
        } else {
            list.other.push(name);
        }
    }
    list
}

/// The system's fonts (see [`group`]), read once: the first call scans the
/// font folders, which can take a moment.
pub fn system() -> FontList {
    static FONTS: OnceLock<FontList> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            group(db.faces().filter_map(|face| {
                // The English name, as CSS finds fonts by it.
                let name = face
                    .families
                    .iter()
                    .find(|(_, lang)| *lang == fontdb::Language::English_UnitedStates)
                    .or_else(|| face.families.first())?;
                Some((name.0.clone(), face.monospaced))
            }))
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_are_grouped_and_sorted() {
        let faces = [
            ("Consolas", true),
            ("consolas", false),
            ("Arial", false),
            (" Cascadia Mono ", true),
            ("", true),
            (".SF NS", false),
            ("arial", false),
            ("Noto Sans Mono", false),
            ("Noto Sans Mono", true),
            ("Noto Color Emoji", true),
        ]
        .map(|(n, m)| (n.to_owned(), m));
        assert_eq!(
            group(faces),
            FontList {
                monospace: vec![
                    "Cascadia Mono".into(),
                    "Consolas".into(),
                    "Noto Sans Mono".into()
                ],
                other: vec!["Arial".into()],
            }
        );
        // Whatever this machine has, a second call gives the same list.
        assert_eq!(system(), system());
    }
}
