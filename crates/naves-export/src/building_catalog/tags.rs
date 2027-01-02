// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tag file of the building models: `data/buildings.toml`.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use naves_core::buildings::{
    Category, Entrance, EntranceKind, HouseSet, ModelClimate, PalaceSize, PlaceKind, Purpose, Style,
};
use naves_core::edits::objects::check_model_path;
use serde::Deserialize;
use toml::Spanned;

use super::BuildingCatalogError;

/// The tags that come with Náves.
pub(super) const SHIPPED: &str = include_str!("../../data/buildings.toml");

/// Most entries of a tag file.
const MAX_ENTRIES: usize = 5000;
/// Largest tag file.
const MAX_BYTES: usize = 4 << 20;
/// Most entrances of one entry.
const MAX_ENTRANCES: usize = 32;
/// How far from the zero of a model an entrance may be, and how wide.
const MAX_LENGTH_M: f64 = 150.0;
/// How far from the zero of a model its floor may be.
const FLOOR_M: RangeInclusive<f64> = -5.0..=5.0;

/// What the tag file says about one model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tag {
    /// The category, instead of that of the rules.
    pub category: Option<Category>,
    /// The style, instead of that of the rules.
    pub style: Option<Style>,
    /// How often it is chosen, 0 to 10.
    pub weight: Option<f64>,
    /// The number of storeys.
    pub storeys: Option<u8>,
    /// Whether one can get in, instead of what follows from the entrances. A closed block keeps its entrances, which
    /// show its front.
    pub enterable: Option<bool>,
    /// The height of the lowest floor over the zero, instead of that found in the model: the lowest one on which
    /// ground or grass would show, so not that of a cellar.
    pub floor: Option<f64>,
    /// The part it can play in a palace.
    pub palace: Option<PalaceSize>,
    /// The houses it goes with.
    pub set: Option<HouseSet>,
    /// The places it may stand in; none for all.
    pub places: Vec<PlaceKind>,
    /// The climate it is made for; none for all.
    pub climate: Option<ModelClimate>,
    /// The one thing it is made for.
    pub purpose: Option<Purpose>,
    /// Left out of the catalogue.
    pub exclude: bool,
    /// The entrances, instead of those found in the model.
    pub entrances: Option<Vec<Entrance>>,
}

/// A read tag file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tags {
    /// By the path of the model, in lower case, with `\`.
    pub models: BTreeMap<String, Tag>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    model: BTreeMap<Spanned<String>, Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    category: Option<Spanned<Category>>,
    style: Option<Style>,
    weight: Option<Spanned<f64>>,
    storeys: Option<Spanned<u8>>,
    enterable: Option<bool>,
    floor: Option<Spanned<f64>>,
    palace: Option<PalaceSize>,
    set: Option<HouseSet>,
    places: Option<Spanned<Vec<PlaceKind>>>,
    climate: Option<ModelClimate>,
    purpose: Option<Purpose>,
    #[serde(default)]
    exclude: bool,
    entrances: Option<Vec<Spanned<Way>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Way {
    at: [f64; 2],
    dir: [f64; 2],
    width: f64,
    #[serde(default)]
    sill: f64,
    #[serde(default)]
    stairs: bool,
    #[serde(default)]
    kind: WayKind,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum WayKind {
    #[default]
    Door,
    Opening,
}

/// The number of the line that holds the byte `at`, from 1.
fn line_of(text: &str, at: usize) -> usize {
    1 + text.bytes().take(at).filter(|b| *b == b'\n').count()
}

/// `path` as it is written, with the control characters escaped.
fn printable(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c.is_control() {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

impl Way {
    fn entrance(&self) -> Result<Entrance, &'static str> {
        let near = |v: f64| v.abs() <= MAX_LENGTH_M;
        let [x, z] = self.at;
        if !(near(x) && near(z) && near(self.sill)) {
            return Err("an entrance is at most 150 m from the zero");
        }
        if !(self.width > 0.0 && near(self.width)) {
            return Err("the width of an entrance is more than 0 and at most 150 m");
        }
        let [dx, dz] = self.dir;
        let length = dx.hypot(dz);
        if !(length.is_finite() && length > 1e-6) {
            return Err("an entrance needs a direction");
        }
        Ok(Entrance {
            at: (x, z),
            dir: (dx / length, dz / length),
            width: self.width,
            sill: self.sill,
            stairs: self.stairs,
            kind: match self.kind {
                WayKind::Door => EntranceKind::Door,
                WayKind::Opening => EntranceKind::Opening,
            },
        })
    }
}

/// What is wrong with an entry, and the byte of the value that is wrong, when one value is.
type Wrong = (Option<usize>, &'static str);

impl Entry {
    fn tag(self) -> Result<Tag, Wrong> {
        if let Some(weight) = &self.weight
            && !(0.0..=10.0).contains(weight.get_ref())
        {
            return Err((Some(weight.span().start), "the weight is 0 to 10"));
        }
        if let Some(category) = &self.category
            && *category.get_ref() == Category::Palace
        {
            return Err((
                Some(category.span().start),
                "no model is a palace by itself; give `palace = \"big\"` or `palace = \"small\"` instead",
            ));
        }
        if let Some(storeys) = &self.storeys
            && !(1..=100).contains(storeys.get_ref())
        {
            return Err((Some(storeys.span().start), "the storeys are 1 to 100"));
        }
        if let Some(floor) = &self.floor
            && !FLOOR_M.contains(floor.get_ref())
        {
            return Err((
                Some(floor.span().start),
                "the floor is at most 5 m from the zero",
            ));
        }
        let places = match self.places {
            // `places = []` would be read as "everywhere", which is what leaving the key out says
            Some(places) if places.get_ref().is_empty() => {
                return Err((
                    Some(places.span().start),
                    "a model without a place stands nowhere; leave `places` out for everywhere",
                ));
            }
            Some(places) => {
                let mut places = places.into_inner();
                places.sort_unstable();
                places.dedup();
                places
            }
            None => Vec::new(),
        };
        let entrances = match self.entrances {
            Some(ways) if ways.len() > MAX_ENTRANCES => {
                return Err((None, "more than 32 entrances"));
            }
            Some(ways) => {
                let mut entrances = ways
                    .iter()
                    .map(|way| {
                        way.get_ref()
                            .entrance()
                            .map_err(|why| (Some(way.span().start), why))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                // the order of `Shape::entrances`: the doors, then the openings
                entrances.sort_by_key(|entrance| entrance.kind != EntranceKind::Door);
                Some(entrances)
            }
            None => None,
        };
        Ok(Tag {
            category: self.category.map(Spanned::into_inner),
            style: self.style,
            weight: self.weight.map(Spanned::into_inner),
            storeys: self.storeys.map(Spanned::into_inner),
            enterable: self.enterable,
            floor: self.floor.map(Spanned::into_inner),
            palace: self.palace,
            set: self.set,
            places,
            climate: self.climate,
            purpose: self.purpose,
            exclude: self.exclude,
            entrances,
        })
    }
}

/// Reads a tag file.
///
/// # Errors
/// [`BuildingCatalogError::Tags`] with the line for text that is not a tag file: an unknown key or category, a value
/// out of its range, or a path that is not lower case, is listed twice or is refused by [`check_model_path`].
/// [`BuildingCatalogError::TooManyTags`] above 5000 entries, [`BuildingCatalogError::TagsTooLarge`] above 4 MiB.
pub fn parse_tags(text: &str) -> Result<Tags, BuildingCatalogError> {
    if text.len() > MAX_BYTES {
        return Err(BuildingCatalogError::TagsTooLarge { limit: MAX_BYTES });
    }
    let bad = |at: usize, why: &str| BuildingCatalogError::Tags {
        line: line_of(text, at),
        why: why.to_string(),
    };
    let file: File = toml::from_str(text)
        .map_err(|e| bad(e.span().map_or(0, |span| span.start), e.message()))?;
    if file.model.len() > MAX_ENTRIES {
        return Err(BuildingCatalogError::TooManyTags { limit: MAX_ENTRIES });
    }
    // in the order of the file, so that the second of two equal paths is the one that is named
    let mut entries: Vec<(Spanned<String>, Entry)> = file.model.into_iter().collect();
    entries.sort_by_key(|(key, _)| key.span().start);
    let mut models = BTreeMap::new();
    for (key, entry) in entries {
        let at = key.span().start;
        let path = key.into_inner();
        let wrong = |at: usize, why: &str| bad(at, &format!("{}: {why}", printable(&path)));
        check_model_path(&path).map_err(|why| wrong(at, why))?;
        if path.bytes().any(|b| b.is_ascii_uppercase()) {
            return Err(wrong(at, "a model path is written in lower case"));
        }
        let tag = entry
            .tag()
            .map_err(|(value, why)| wrong(value.unwrap_or(at), why))?;
        if models.insert(path.replace('/', r"\"), tag).is_some() {
            return Err(wrong(at, "this model is listed twice"));
        }
    }
    Ok(Tags { models })
}
