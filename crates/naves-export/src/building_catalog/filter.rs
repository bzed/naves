// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which models of the game are buildings, by their path alone.
//!
//! What the table leaves out with a whole folder may still be named by our tag file ([`may_be_named`]): a railway station
//! stands among the things of the railway, and the houses of Nasdara are for a dry map only.
//!
//! The table is the filter of `docs/research/2026-12-24-buildings-study.md`. Left out as well: the archives of Sakhal
//! and Nasdara, containers, and the damaged and snow variants of a model.

/// The base game's buildings, Livonia's included. Sakhal's are below `structures_sakhal` and Nasdara's below
/// `structures_takistan`: both are left out, but for the models our tags name for a dry map.
const ROOTS: [&str; 2] = [r"dz\structures\", r"dz\structures_bliss\"];

/// Folders whose buildings the filter leaves out with their neighbours: of these a model is a building when our tag file
/// names it.
const BY_NAME: [&str; 3] = [
    r"dz\structures\rail\houses\",
    r"dz\structures_takistan\residential\",
    r"dz\structures_takistan\specific\fuelstation\",
];

/// Folders that hold no buildings.
const FOLDERS: [&str; 14] = [
    "walls",
    "roads",
    "rail",
    "ruins",
    "signs",
    "wrecks",
    "underground",
    "furniture",
    "proxy",
    "lamp",
    "lamps",
    "bridge",
    "bridges",
    "data",
];

/// Parts of a path that mark something that is no building, wherever they stand.
const PARTS: [&str; 18] = [
    "platform",
    "_wall",
    "fence",
    "pole",
    "lamp",
    "bridge",
    "pier",
    "pavement",
    "sidewalk",
    "scaffold",
    "pipe",
    "tank_",
    "roadblock",
    "barrier",
    "sandbag",
    "camonet",
    "hesco",
    "container",
];

/// Marks that count only as a whole word: "hospital" holds "pit", and a store "withstairs" is a building.
const WORDS: [&str; 3] = ["pit", "stair", "stairs"];

/// The words of a path: what stands between `\`, `_` and `.`, without the digits at the end.
pub(super) fn words(path: &str) -> impl Iterator<Item = &str> {
    path.split(['\\', '_', '.'])
        .map(|word| word.trim_end_matches(|c: char| c.is_ascii_digit()))
        .filter(|word| !word.is_empty())
}

/// Whether the model with this path (any case, `/` or `\`) is taken for a building of the catalogue.
#[must_use]
pub fn is_building(path: &str) -> bool {
    let path = path.to_ascii_lowercase().replace('/', r"\");
    let Some(stem) = path
        .rsplit('\\')
        .next()
        .and_then(|file| file.strip_suffix(".p3d"))
    else {
        return false;
    };
    // the first word of a name is what it is: a "dam_concrete" is no damaged variant
    let variant = words(stem)
        .skip(1)
        .any(|word| word == "dam" || word == "snow");
    ROOTS.iter().any(|root| path.starts_with(root))
        && !variant
        && !path.split('\\').any(|folder| FOLDERS.contains(&folder))
        && !PARTS.iter().any(|part| path.contains(part))
        && !words(&path).any(|word| WORDS.contains(&word))
}

/// Whether the model with this path (in lower case, with `\`) is a building of the catalogue when our tag file names it.
#[must_use]
pub fn may_be_named(path: &str) -> bool {
    (BY_NAME.iter()).any(|folder| path.starts_with(folder)) && path.strip_suffix(".p3d").is_some()
}
