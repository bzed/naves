// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a model has to be to stand for a building: made for what the building is, at home where it stands (design
//! 2027-01-02, part 1).
//!
//! | place | a building is there |
//! |---|---|
//! | `town`, `village`, `farm` | in a group of that kind; a building of a single has none of them |
//! | `camp` | on a camp site |
//! | `forest` | in or beside a forest, alone and in no village or town |
//! | `mountain` | alone and in no village or town, where the ground within 500 m rises or falls by 150 m, and every alpine hut that stands alone |
//! | `industry` | in an industrial area, and in the area of a quarry, a mine, a works or a power station |
//!
//! Alone is a building with fewer than four others within 130 m on the map.

use std::collections::BTreeSet;
use std::f64::consts::FRAC_1_SQRT_2;

use rstar::RTree;
use rstar::primitives::GeomWithData;

use super::models::is_mountain_hut;
use super::{BuildingModel, GroupKind, Landuse, PlaceKind, Purpose, Site, Standing, purposes};
use crate::flat::Point;
use crate::heightmap::Heightmap;
use crate::project::Scale;

/// A building with so many others within [`ALONE_M`] is not alone.
const ALONE_BUILDINGS: usize = 4;
/// How far the others are looked for, in map metres: what a player sees around the building, 100 m, and some more, as the
/// placing moves them.
const ALONE_M: f64 = 130.0;
/// How far the ground around a building is looked at, in real metres: two rings.
const RELIEF_M: [f64; 2] = [250.0, 500.0];
/// How much it rises or falls there in the mountains, in real metres.
const MOUNTAIN_M: f64 = 150.0;
/// The directions of a ring.
const RING: [Point; 8] = [
    (1.0, 0.0),
    (FRAC_1_SQRT_2, FRAC_1_SQRT_2),
    (0.0, 1.0),
    (-FRAC_1_SQRT_2, FRAC_1_SQRT_2),
    (-1.0, 0.0),
    (-FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
    (0.0, -1.0),
    (FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
];

/// What a model has to be to stand for one building ([`suits`]). The default suits a building nothing is known of: it
/// takes the models that may stand anywhere and for anything.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Suits {
    /// The kinds of place the building is in.
    pub places: BTreeSet<PlaceKind>,
    /// What the building is of the things there are models for.
    pub purposes: BTreeSet<Purpose>,
}

impl Suits {
    /// Whether `model` may stand for the building at all: a model made for one thing only where the building is that,
    /// and one with places only in one of them.
    #[must_use]
    pub fn allows(&self, model: &BuildingModel) -> bool {
        model
            .purpose
            .is_none_or(|purpose| self.purposes.contains(&purpose))
            && (model.places.is_empty()
                || model.places.iter().any(|place| self.places.contains(place)))
    }
}

/// What [`suits`] looks at.
pub struct SuitsInput<'a> {
    /// The buildings.
    pub sites: &'a [Site],
    /// Where each stands, in their order.
    pub standing: &'a [Standing],
    /// The scale of the map.
    pub scale: &'a Scale,
    /// The ground as the terrain data has it, in the heights of the map; without it nothing is in the mountains but the
    /// alpine huts.
    pub terrain: Option<&'a Heightmap>,
}

/// Whether the ground around `at` rises or falls as in the mountains.
fn in_the_mountains(terrain: &Heightmap, scale: &Scale, at: Point) -> bool {
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    let around = RELIEF_M.iter().flat_map(|radius| {
        let reach = radius * scale.horizontal;
        RING.iter()
            .map(move |dir| (at.0 + reach * dir.0, at.1 + reach * dir.1))
    });
    for (x, y) in std::iter::once(at).chain(around) {
        let height = f64::from(terrain.sample(x, y).height) / scale.height;
        low = low.min(height);
        high = high.max(height);
    }
    high - low >= MOUNTAIN_M
}

/// Whether the building is one of a works: a quarry, a mine, a cement or coal plant or a power station.
pub(super) fn is_of_a_works(purposes: &BTreeSet<Purpose>) -> bool {
    purposes.iter().any(|purpose| {
        matches!(
            purpose,
            Purpose::Quarry | Purpose::Mine | Purpose::Cement | Purpose::Coal | Purpose::Power
        )
    })
}

/// What suits every building of `input`, in the order of its sites.
#[must_use]
pub fn suits(input: &SuitsInput<'_>) -> Vec<Suits> {
    let centre = |site: &Site| [site.rect.centre.0, site.rect.centre.1];
    let tree: RTree<GeomWithData<[f64; 2], ()>> = RTree::bulk_load(
        (input.sites.iter())
            .map(|site| GeomWithData::new(centre(site), ()))
            .collect(),
    );
    (input.sites.iter().enumerate())
        .map(|(i, site)| {
            let group = input.standing.get(i).map_or(GroupKind::Single, |s| s.group);
            let purposes = purposes(site);
            let mut places = BTreeSet::new();
            match group {
                GroupKind::Town => places.extend([PlaceKind::Town]),
                GroupKind::Village => places.extend([PlaceKind::Village]),
                GroupKind::Farm => places.extend([PlaceKind::Farm]),
                GroupKind::Single => {}
            }
            if site.setting.camp {
                places.insert(PlaceKind::Camp);
            }
            if site.around == Some(Landuse::Industrial) || is_of_a_works(&purposes) {
                places.insert(PlaceKind::Industry);
            }
            // the building itself is one of those counted
            let alone = || {
                tree.locate_within_distance(centre(site), ALONE_M * ALONE_M)
                    .take(ALONE_BUILDINGS + 1)
                    .count()
                    <= ALONE_BUILDINGS
            };
            if matches!(group, GroupKind::Single | GroupKind::Farm) && alone() {
                if site.setting.forest {
                    places.insert(PlaceKind::Forest);
                }
                let high = |terrain| in_the_mountains(terrain, input.scale, site.rect.centre);
                if is_mountain_hut(site) || input.terrain.is_some_and(high) {
                    places.insert(PlaceKind::Mountain);
                }
            }
            Suits { places, purposes }
        })
        .collect()
}
