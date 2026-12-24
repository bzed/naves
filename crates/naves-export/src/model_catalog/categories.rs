// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The category of a model of the game, from its folder.
//!
//! The first folder after `dz` names the kind, with or without the suffix of a map or a DLC
//! (`structures_bliss`, `plants_sakhal`, `water_takistan`), so a new map needs no new line. Below a
//! `structures` folder the second folder decides. What is not listed is [`Category::Props`].

use super::Category;

/// The category of the model with the key `path` (lower case, `\`).
pub(super) fn of(path: &str) -> Category {
    let mut folders = path.split('\\');
    if folders.next() != Some("dz") {
        return Category::Props;
    }
    let top = folders.next().unwrap_or_default();
    if top.starts_with("plants") {
        Category::Plants
    } else if top.starts_with("water") {
        Category::Water
    } else if top.starts_with("structures") {
        structure(folders.next().unwrap_or_default())
    } else {
        Category::Props
    }
}

fn structure(folder: &str) -> Category {
    match folder {
        "roads" => Category::Roads,
        "rail" => Category::Rail,
        "military" => Category::Military,
        "residential" | "industrial" | "specific" | "ruins" | "underground" => Category::Buildings,
        _ => Category::Props,
    }
}
