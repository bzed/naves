// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ground areas of OpenStreetMap: the class the tags of an area give it (design 5.2).
//!
//! OpenStreetMap draws many kinds of ground that ESA `WorldCover` can only guess at: a meadow, a village green, a
//! scrub patch, a field, an orchard, a forest with its leaf type, a rock face, a beach, a settlement. Those areas are
//! ground of their own in this module; only the water beds come from [`crate::osm`] and the paved lots from
//! [`crate::lot`], which need rings and priorities rather than tags.
//!
//! Where ground areas overlap, the smallest decides (see [`crate::surface::SurfaceSources::osm_ground`]): a scrub
//! drawn inside a forest, or a park inside a village, is the more specific drawing. OSM ground wins over `WorldCover`
//! wherever `WorldCover` says something else, because a drawn area is a statement and `WorldCover` is a classifier.

use std::collections::BTreeMap;

use crate::climate::Climate;
use crate::osm::{LandPolygon, OsmLand};
use crate::vegetation::tags::Leaf;

use super::SurfaceClass;

/// The tags of an area that decide its ground class or that a forest area keeps for its trees (`species`, `genus`).
pub const GROUND_TAGS: [&str; 8] = [
    "natural",
    "landuse",
    "leisure",
    "grassland",
    "leaf_type",
    "wood",
    "species",
    "genus",
];

/// The ground class of an area with these tags: the first row of the table of design 5.2 that matches, `None` if no
/// row does.
///
/// The rows are the same under every climate: snow and sand look the same everywhere, and the climate only decides
/// which ground the land cover gives (`WorldCover` bare ground is sand in a dry climate and rock elsewhere, see
/// [`crate::landcover::surface_of`]) and which material a class is drawn with. `climate` is here because the table is
/// per climate in the design and a row may differ later, not because a row does today.
#[expect(
    unused_variables,
    reason = "no row of the ground table differs between the three climates yet; the parameter is the \
              interface design 5.2 gives it, so that a row that does can be added without touching the callers"
)]
#[must_use]
pub fn osm_ground_class(tags: &BTreeMap<String, String>, climate: Climate) -> Option<SurfaceClass> {
    let get = |key: &str| tags.get(key).map_or("", String::as_str);
    let (natural, landuse, leisure) = (get("natural"), get("landuse"), get("leisure"));
    // snow
    if natural == "glacier" {
        return Some(SurfaceClass::Snow);
    }
    // sand
    if matches!(natural, "sand" | "beach" | "desert") {
        return Some(SurfaceClass::Sand);
    }
    // rock
    if matches!(natural, "bare_rock" | "scree" | "shingle") || landuse == "quarry" {
        return Some(SurfaceClass::Rock);
    }
    // meadow: a drawn grassland is a meadow (`grassland=meadow` names it explicitly, a pasture reads the same)
    if landuse == "meadow" || natural == "grassland" || landuse == "village_green" {
        return Some(SurfaceClass::Meadow);
    }
    // grass: parks, gardens, sports grounds, cemeteries and allotments are grass with something on them
    if matches!(
        landuse,
        "grass" | "cemetery" | "recreation_ground" | "allotments"
    ) || matches!(leisure, "park" | "garden" | "pitch" | "golf_course")
        || matches!(natural, "heath" | "fell")
    {
        return Some(SurfaceClass::Grass);
    }
    // the ground under scrub
    if natural == "scrub" {
        return Some(SurfaceClass::Scrub);
    }
    // farmland
    if landuse == "farmland" {
        return Some(SurfaceClass::Farmland);
    }
    // orchard and vineyard
    if matches!(landuse, "orchard" | "vineyard") {
        return Some(SurfaceClass::Orchard);
    }
    // the floor of a forest, from its leaf type; the old `wood` tag says it too, and without either the floor is the
    // conifer floor
    if landuse == "forest" || natural == "wood" {
        return Some(if osm_leaf(tags) == Some(Leaf::Broadleaved) {
            SurfaceClass::ForestDeciduous
        } else {
            SurfaceClass::ForestConifer
        });
    }
    // settlement ground: it stays soil until buildings come. Only `landuse=military` is the ground of a training
    // area; a `military=danger_area` or `range` says nothing about the ground under it
    if matches!(
        landuse,
        "residential" | "commercial" | "retail" | "industrial" | "farmyard" | "military"
    ) {
        return Some(SurfaceClass::Settlement);
    }
    None
}

/// The leaf type an area says it has: `leaf_type`, or the old `wood` tag, whichever says broadleaved first (the
/// ground class and the forest's leaf type read it the same way). `None` for mixed, leafless and no statement.
#[must_use]
pub fn osm_leaf(tags: &BTreeMap<String, String>) -> Option<Leaf> {
    let get = |key: &str| tags.get(key).map_or("", String::as_str);
    if matches!(get("leaf_type"), "broadleaved" | "deciduous")
        || matches!(get("wood"), "deciduous" | "broadleaved" | "broad_leaved")
    {
        Some(Leaf::Broadleaved)
    } else if matches!(get("leaf_type"), "needleleaved" | "coniferous")
        || matches!(get("wood"), "coniferous" | "needleleaved" | "needle_leaved")
    {
        Some(Leaf::Needleleaved)
    } else {
        None
    }
}

/// The longest species key kept, in letters.
const SPECIES_KEY_LETTERS: usize = 64;
/// The most names kept from one `species` or `genus` list: the tags are untrusted and a list may be anything long.
pub const MAX_SPECIES_NAMES: usize = 8;

/// The fewest letters of a usable name: a shorter one (`P`) would match every species that starts with the letter.
/// The shortest genus names have four (`Acer`).
const SPECIES_KEY_LEAST_LETTERS: usize = 4;

/// `Quercus robur` as `quercusrobur`: the first two words, letters only, lower case. A name of fewer than four
/// letters is no name (`None`).
#[must_use]
pub fn species_key(text: &str) -> Option<String> {
    let key: String = text
        .split_whitespace()
        .take(2)
        .flat_map(str::chars)
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (key.len() >= SPECIES_KEY_LEAST_LETTERS).then_some(key)
}

/// The species an area names: `species`, or `genus` when `species` gives no usable name; each is a list separated
/// by `;` and every name is a [`species_key`] (`Quercus robur; Fagus sylvatica` is `["quercusrobur",
/// "fagussylvatica"]`). Unusable parts are skipped, a name that came before is not repeated, and at most
/// [`MAX_SPECIES_NAMES`] parts of a list are read, each cut to 64 letters. Empty when the tags name nothing.
#[must_use]
pub fn osm_species(tags: &BTreeMap<String, String>) -> Vec<String> {
    for key in ["species", "genus"] {
        let Some(text) = tags.get(key) else { continue };
        let mut names: Vec<String> = Vec::new();
        for name in text
            .split(';')
            .take(MAX_SPECIES_NAMES)
            .filter_map(species_key)
            .map(|mut name| {
                name.truncate(SPECIES_KEY_LETTERS);
                name
            })
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        if !names.is_empty() {
            return names;
        }
    }
    Vec::new()
}

/// Whether these tags make a ground area at all.
#[must_use]
pub fn is_ground(tags: &BTreeMap<String, String>) -> bool {
    osm_ground_class(tags, Climate::Temperate).is_some()
}

/// The ground areas of `land` with the class the climate gives each of them, in the order they were read in: ways
/// first, then relations, each by id. Areas whose tags say nothing (`natural=water`, a lot) are left out: the water
/// beds and the lots have their own places in a project.
///
/// A [`LandPolygon`] carries the class in its `class` field as well; its `priority` is 0 and unused, because ground
/// areas are ordered by size, not by priority.
#[must_use]
pub fn osm_ground_polygons(land: &OsmLand, climate: Climate) -> Vec<(LandPolygon, SurfaceClass)> {
    land.ground
        .iter()
        .filter_map(|area| {
            let class = osm_ground_class(&area.tags, climate)?;
            Some((
                LandPolygon {
                    class,
                    priority: 0,
                    outer: area.outer.clone(),
                    holes: area.holes.clone(),
                },
                class,
            ))
        })
        .collect()
}
