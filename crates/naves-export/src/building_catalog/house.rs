// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which models are houses, which always stand upright, by their path alone.
//!
//! This is wider than [`super::is_building`], which chooses what may stand for a building of the map: it knows the
//! models of every map and of the mods, and the damaged ones and the ruins too.

use super::filter::words;

/// What a house is called, by its file or by its folder.
const NAMES: [&str; 46] = [
    "airport",
    "apartment",
    "barn",
    "barrack",
    "bazaar",
    "build",
    "building",
    "busstation",
    "caravanserai",
    "castle",
    "chapel",
    "church",
    "controltower",
    "cottage",
    "factory",
    "firestation",
    "garage",
    "guardbox",
    "hall",
    "hangar",
    "healthcare",
    "hospital",
    "hotel",
    "house",
    "houseblock",
    "hq",
    "hut",
    "institute",
    "mausoleum",
    "mosque",
    "office",
    "palace",
    "police",
    "policestation",
    "prison",
    "pub",
    "restaurant",
    "school",
    "shed",
    "shop",
    "stable",
    "station",
    "store",
    "tenement",
    "villa",
    "workshop",
];

/// How names of more words in one end: a warehouse, a main hall, a service hangar.
const ENDS: [&str; 3] = ["hall", "hangar", "house"];

/// Words that mark a part of a house, or what lies or hangs about one.
const NO_HOUSE: [&str; 14] = [
    "airplane",
    "debris",
    "decal",
    "door",
    "fence",
    "furniture",
    "lamp",
    "platform",
    "proxy",
    "rubble",
    "sign",
    "wall",
    "window",
    "wreck",
];

fn is(word: &str, name: &str) -> bool {
    word.strip_prefix(name)
        .is_some_and(|rest| matches!(rest, "" | "s" | "es"))
}

/// Whether the model with this path (any case, `/` or `\`) is a house: any building one lives, works or keeps things
/// in. The game's are below its `structures` folders; those of a mod are told by the same names.
#[must_use]
pub fn is_house(path: &str) -> bool {
    let path = path.to_ascii_lowercase().replace('/', r"\");
    let path = path.trim_start_matches('\\');
    if path
        .strip_prefix(r"dz\")
        .is_some_and(|rest| !rest.starts_with("structures"))
    {
        return false;
    }
    let (folders, file) = path.rsplit_once('\\').unwrap_or(("", path));
    let stem = file.strip_suffix(".p3d").unwrap_or(file);
    if words(path).any(|word| NO_HOUSE.iter().any(|name| is(word, name))) {
        return false;
    }
    let named = |word: &str| NAMES.iter().any(|name| is(word, name));
    // the game numbers its cowsheds with letters (`farm_cowsheda`)
    let ends =
        |word: &str| ENDS.iter().any(|end| word.ends_with(end)) || word.starts_with("cowshed");
    // a folder counts by its whole name: what a mod keeps in `house_things` is no house
    words(stem).any(|word| named(word) || ends(word)) || folders.split('\\').any(named)
}
