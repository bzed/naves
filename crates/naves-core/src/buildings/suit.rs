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
//!
//! # How steep the ground is
//!
//! [`Suits::fall_m`] is what the ground falls under a model that stands as the building does: what goes beyond
//! [`FREE_FALL_M`], or beyond the foundation of the model where that is deeper, costs in the choice.
//!
//! # How high it may be
//!
//! A building may have one storey more than its `building:levels`; without the tag as many as the median of the tagged
//! ones within 200 m in reality, where there are three; else three in a town and two anywhere else. A hall (an
//! industrial building, a warehouse, a workshop, a barn, a stable, a greenhouse) goes by its height instead: 4 m for
//! each of those storeys with a tag of its own, else [`HALL_VILLAGE_M`] in a village and [`HALL_TOWN_M`] in a town, and
//! as high as it is where it stands outside both. A church, a castle, a school, a hospital, a station and the plant of
//! a works are as high as they are: one can tell them only by their own model.

use std::collections::BTreeSet;
use std::f64::consts::FRAC_1_SQRT_2;

use rstar::RTree;
use rstar::primitives::GeomWithData;

use super::models::{is_mountain_hut, levels};
use super::{
    BuildingModel, Category, GroupKind, HouseSet, Landuse, PlaceKind, Purpose, Site, Standing,
    purposes,
};
use crate::flat::{Point, Rect};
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

/// How far the tagged buildings are looked for whose storeys a building without a tag has, in real metres.
const STOREYS_M: f64 = 200.0;
/// So many of them make a median.
const STOREYS_OF: usize = 3;
/// The storeys of a building of which nothing is known, in a town and elsewhere.
const STOREYS_TOWN: u8 = 3;
const STOREYS_ELSE: u8 = 2;
/// How high a hall in a village may be. The plain halls of the game are 8.2 to 8.6 m high.
pub const HALL_VILLAGE_M: f64 = 9.0;
/// And one in a town.
pub const HALL_TOWN_M: f64 = 12.0;
/// What the ground may fall under a model before it counts, in map metres: a floor and a step take that up.
const FREE_FALL_M: f64 = 1.0;
/// The ground is looked at no nearer to the middle of a building than this, in map metres: a terrain cell is no finer.
const SLOPE_M: f64 = 5.0;
/// What a storey counts of a hall whose storeys a tag says.
const HALL_STOREY_M: f64 = 4.0;

/// What a model has to be to stand for one building ([`suits`]). The default suits a building nothing is known of: it
/// takes the models that may stand anywhere and for anything.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Suits {
    /// The kinds of place the building is in.
    pub places: BTreeSet<PlaceKind>,
    /// What the building is of the things there are models for.
    pub purposes: BTreeSet<Purpose>,
    /// The most storeys it may have; without it any number.
    pub storeys: Option<u8>,
    /// The most metres of height of a hall; without it any.
    pub hall_m: Option<f64>,
    /// How much the ground falls along the longer side of the building and across it, in metres a metre of the map.
    pub slope: (f64, f64),
    /// The sets its house is taken from, the best first; without any from all. Said by the quarters.
    pub sets: Vec<HouseSet>,
}

/// Whether a building of this category is a hall, whose height says more than its storeys.
pub(super) fn is_hall(category: Category) -> bool {
    matches!(
        category,
        Category::Barn
            | Category::Stable
            | Category::Greenhouse
            | Category::Workshop
            | Category::Warehouse
            | Category::Industrial
    )
}

/// Whether `other` is no higher than `first`, which the building has, or than every building may be.
pub(super) fn no_higher(first: &BuildingModel, other: &BuildingModel) -> bool {
    Suits {
        storeys: Some(first.storeys.max(STOREYS_ELSE)),
        hall_m: Some(first.shape.height.max(HALL_VILLAGE_M)),
        ..Suits::default()
    }
    .low_enough(other)
}

impl Suits {
    /// The set of the houses around it: the first that is not the one of the guests.
    #[must_use]
    pub fn look(&self) -> Option<HouseSet> {
        (self.sets.iter().copied())
            .find(|set| *set != HouseSet::Masonry)
            .or(self.sets.first().copied())
    }

    /// What the ground falls under `model` beyond what its foundation takes up, in map metres.
    #[must_use]
    pub fn fall_m(&self, model: &BuildingModel) -> f64 {
        let (a, b) = model.shape.rect.half;
        let fall = 2.0 * (a.max(b) * self.slope.0 + a.min(b) * self.slope.1);
        let free = FREE_FALL_M.max(model.shape.depth);
        (fall - free).max(0.0)
    }

    /// Whether `model` is no higher than the building may be: a hall by its metres, every other one by its storeys.
    #[must_use]
    pub fn low_enough(&self, model: &BuildingModel) -> bool {
        match model.category {
            own if any_height(own) => true,
            // the plant of a works is as high as it is
            hall if is_hall(hall) => {
                model.purpose.is_some() || self.hall_m.is_none_or(|most| model.shape.height <= most)
            }
            _ => self.storeys.is_none_or(|most| model.storeys <= most),
        }
    }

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

/// Whether the buildings of `category` keep their own model whatever its storeys: a landmark is as high as it is.
#[must_use]
pub fn any_height(category: Category) -> bool {
    matches!(
        category,
        Category::Church
            | Category::Chapel
            | Category::Castle
            | Category::Palace
            | Category::School
            | Category::Hospital
            | Category::Station
            | Category::Special
    )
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

/// How much the ground falls along the longer side of `rect` and across it, on the map.
fn slope(terrain: &Heightmap, rect: &Rect) -> (f64, f64) {
    let (along, (a, b)) = (rect.along, rect.half);
    let across = (-along.1, along.0);
    let of = |dir: Point, half: f64| {
        let reach = half.max(SLOPE_M);
        let at = |t: f64| {
            let (x, y) = (rect.centre.0 + t * dir.0, rect.centre.1 + t * dir.1);
            f64::from(terrain.sample(x, y).height)
        };
        let slope = (at(reach) - at(-reach)).abs() / (2.0 * reach);
        if slope.is_finite() { slope } else { 0.0 }
    };
    if a >= b {
        (of(along, a), of(across, b))
    } else {
        (of(across, b), of(along, a))
    }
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

/// How many storeys the buildings around each site have, for those without a tag of their own.
struct Around {
    /// The tagged buildings with their storeys.
    tagged: RTree<GeomWithData<[f64; 2], u8>>,
    /// How far they are looked for, in map metres.
    reach: f64,
}

impl Around {
    fn new(sites: &[Site], scale: &Scale) -> Around {
        let tagged = (sites.iter())
            .filter_map(|site| {
                let centre = [site.rect.centre.0, site.rect.centre.1];
                Some(GeomWithData::new(centre, levels(site)?))
            })
            .collect();
        Around {
            tagged: RTree::bulk_load(tagged),
            reach: STOREYS_M * scale.horizontal,
        }
    }

    /// The median of the tagged buildings around `at`, the lower one of two, if there are enough.
    fn median(&self, at: [f64; 2]) -> Option<u8> {
        let mut near: Vec<u8> = (self.tagged)
            .locate_within_distance(at, self.reach * self.reach)
            .map(|one| one.data)
            .collect();
        near.sort_unstable();
        (near.len() >= STOREYS_OF)
            .then(|| near.get((near.len() - 1) / 2).copied())
            .flatten()
    }
}

/// The most metres of a hall with this tag in a group of this kind: its own tag holds everywhere.
fn hall_m(own: Option<u8>, group: GroupKind) -> Option<f64> {
    if let Some(levels) = own {
        return Some(HALL_VILLAGE_M.max(HALL_STOREY_M * (f64::from(levels) + 1.0)));
    }
    match group {
        GroupKind::Town => Some(HALL_TOWN_M),
        GroupKind::Village => Some(HALL_VILLAGE_M),
        GroupKind::Farm | GroupKind::Single => None,
    }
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
    let around = Around::new(input.sites, input.scale);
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
            let own = levels(site);
            let storeys = own
                .map(|levels| levels.saturating_add(1))
                .or_else(|| around.median(centre(site)))
                .unwrap_or(if group == GroupKind::Town {
                    STOREYS_TOWN
                } else {
                    STOREYS_ELSE
                });
            Suits {
                places,
                purposes,
                storeys: Some(storeys),
                hall_m: hall_m(own, group),
                sets: Vec::new(),
                slope: (input.terrain).map_or((0.0, 0.0), |ground| slope(ground, &site.rect)),
            }
        })
        .collect()
}
