// SPDX-FileCopyrightText: 2027 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which houses stand together: the quarters of the villages and towns and the look of each (design 2027-01-02,
//! part 2).
//!
//! # Quarters
//!
//! The buildings of a village or a town are joined to their nearest neighbours, never across a large road or a river;
//! what hangs together is halved until no part has many more than [`QUARTER`] buildings. A village has one main set. A
//! town has one for every [`DISTRICT`] buildings that lie together, so that the quarters beside each other share it.
//! What a road or a river cuts off with fewer than [`QUARTER`] buildings has the set of the nearest district.
//!
//! # The main set
//!
//! Where a fifth of the houses say what they are built of or which colour their roof has, they say the set. Else the
//! seed draws it: the more of the houses a set has a fitting model for, the more likely it is, and wooden houses above
//! [`HIGH_M`] and in the forest. A farm and a single house have the set of the nearest village or town. In a dry
//! country there is only one set.
//!
//! # The guest
//!
//! Houses of brick and plaster are the guest of every set: the inns, the shops and the largest houses of a quarter that
//! one of them fits get one, at most a quarter of its houses. So does a house that is much too large or too small for
//! every one of the main set. On a farm and alone only an inn and a shop are of brick. Where town houses stand wall to wall they are the guest of the quarter, and no other is.

use std::collections::{BTreeMap, BTreeSet};

use rstar::primitives::{GeomWithData, Line};
use rstar::{AABB, RTree};

use super::models::{ModelSet, fits};
use super::network::StreetClass;
use super::suit::Suits;
use super::{Category, GROUP_M, Group, GroupKind, HouseSet, Role, Site, Standing};
use crate::climate::Climate;
use crate::corridor::WaterClass;
use crate::features::{Feature, FeatureKind};
use crate::fill::poisson::unit;
use crate::fill::rng::{hash_of, rng_for};
use crate::flat::{Point, segments_cross};
use crate::heightmap::Heightmap;
use crate::netclean::root;
use crate::project::Scale;
use crate::vegetation::bands::real_height_m;

/// About so many buildings are a quarter.
const QUARTER: usize = 60;
/// And so many of a town share a main set.
const DISTRICT: usize = 240;
/// How many of its nearest neighbours a building is joined to.
const NEAR: usize = 8;
/// Of so many houses one has to say what it looks like for the tags to decide.
const TAGGED_OF: usize = 5;
/// Of so many houses of a quarter one may be of the guest set.
const GUEST_OF: usize = 4;
/// Above this real height, in metres, houses are of wood more often.
const HIGH_M: f64 = 600.0;
/// How likely each set is in the draw, and how likely where the houses are of wood.
const DRAW: [(HouseSet, f64, f64); 3] = [
    (HouseSet::Timber, 2.0, 6.0),
    (HouseSet::Painted, 2.0, 1.0),
    (HouseSet::RedRoof, 2.0, 1.0),
];
/// A set that fits fewer of the houses than this part is not what the tags mean.
const LEAST_FITTING: f64 = 0.5;
/// The town houses made to stand wall to wall, and those that go with each best.
const ROWS: [[HouseSet; 3]; 3] = [
    [HouseSet::TownA, HouseSet::TownB, HouseSet::TownC],
    [HouseSet::TownB, HouseSet::TownA, HouseSet::TownC],
    [HouseSet::TownC, HouseSet::TownA, HouseSet::TownB],
];

/// What [`dress`] looks at.
pub(super) struct QuarterInput<'a> {
    /// The buildings.
    pub sites: &'a [Site],
    /// Their groups.
    pub groups: &'a [Group],
    /// Where each stands, in their order.
    pub standing: &'a [Standing],
    /// What each is used as, in their order.
    pub categories: &'a [Option<Category>],
    /// The ways of the map: the large roads and the rivers among them part the quarters.
    pub features: &'a [Feature],
    /// The class of each way.
    pub classes: &'a BTreeMap<i64, StreetClass>,
    /// The models that may be chosen.
    pub models: &'a ModelSet<'a>,
    /// The scale of the map.
    pub scale: &'a Scale,
    /// The ground of the terrain data.
    pub terrain: Option<&'a Heightmap>,
    /// The climate of the map.
    pub climate: Climate,
    /// The seed of the stage.
    pub seed: u64,
}

/// The look of the houses of one district: the set of the houses, and those of the town houses by preference.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    houses: HouseSet,
    rows: [HouseSet; 3],
}

fn centre(site: &Site) -> [f64; 2] {
    [site.rect.centre.0, site.rect.centre.1]
}

fn apart(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Whether a building of this category is one of the dwelling houses a set is for.
fn is_house(category: Option<&Option<Category>>) -> bool {
    matches!(
        category,
        Some(Some(
            Category::House | Category::Apartment | Category::Hotel
        ))
    )
}

/// The large roads and the rivers, as lines on the map. A bridge and a tunnel part nothing.
fn barriers(input: &QuarterInput<'_>) -> RTree<Line<[f64; 2]>> {
    let mut lines = Vec::new();
    for feature in input.features {
        let parts = match &feature.kind {
            FeatureKind::Road { bridge, tunnel, .. } => {
                !bridge && !tunnel && input.classes.get(&feature.way_id) == Some(&StreetClass::Main)
            }
            FeatureKind::Waterway { class, tunnel, .. } => *class == WaterClass::River && !tunnel,
            _ => false,
        };
        if parts {
            lines.extend(feature.points.windows(2).filter_map(|pair| match pair {
                [a, b] => Some(Line::new([a.0, a.1], [b.0, b.1])),
                _ => None,
            }));
        }
    }
    RTree::bulk_load(lines)
}

fn is_parted(barriers: &RTree<Line<[f64; 2]>>, a: [f64; 2], b: [f64; 2]) -> bool {
    let point = |p: [f64; 2]| -> Point { (p[0], p[1]) };
    barriers
        .locate_in_envelope_intersecting(AABB::from_corners(a, b))
        .any(|line| segments_cross(point(a), point(b), point(line.from), point(line.to)))
}

/// The members of `of` that hang together by their nearest neighbours without crossing a barrier, each in ascending
/// order, in the order of their first members.
fn parts(
    sites: &[Site],
    of: &[usize],
    reach: f64,
    barriers: &RTree<Line<[f64; 2]>>,
) -> Vec<Vec<usize>> {
    let places: Vec<([f64; 2], usize)> = (of.iter())
        .filter_map(|&i| Some((centre(sites.get(i)?), i)))
        .filter(|(at, _)| at.iter().all(|v| v.is_finite()))
        .collect();
    let tree = RTree::bulk_load(
        (places.iter().enumerate())
            .map(|(at, (place, _))| GeomWithData::new(*place, at))
            .collect(),
    );
    let mut parent: Vec<usize> = (0..places.len()).collect();
    for (at, (place, _)) in places.iter().enumerate() {
        for other in tree.nearest_neighbor_iter(*place).take(NEAR + 1) {
            if apart(*place, *other.geom()) > reach {
                break;
            }
            let (a, b) = (root(&mut parent, at), root(&mut parent, other.data));
            if a != b
                && !is_parted(barriers, *place, *other.geom())
                && let Some(slot) = parent.get_mut(a.max(b))
            {
                *slot = a.min(b);
            }
        }
    }
    let mut found: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (at, (_, i)) in places.iter().enumerate() {
        found.entry(root(&mut parent, at)).or_default().push(*i);
    }
    found.into_values().collect()
}

/// `of` cut across its longer side until no part has more than one and a half times `most` buildings.
fn halved(sites: &[Site], of: Vec<usize>, most: usize) -> Vec<Vec<usize>> {
    if 2 * of.len() <= 3 * most {
        return vec![of];
    }
    let mut places: Vec<([f64; 2], usize)> = (of.iter())
        .filter_map(|&i| Some((centre(sites.get(i)?), i)))
        .collect();
    let extent = |axis: fn(&[f64; 2]) -> f64| {
        let values = || places.iter().map(|(at, _)| axis(at));
        values().fold(f64::NEG_INFINITY, f64::max) - values().fold(f64::INFINITY, f64::min)
    };
    let axis: fn(&[f64; 2]) -> f64 = if extent(|p| p[0]) >= extent(|p| p[1]) {
        |p| p[0]
    } else {
        |p| p[1]
    };
    places.sort_by(|a, b| axis(&a.0).total_cmp(&axis(&b.0)).then(a.1.cmp(&b.1)));
    let second = places.split_off(places.len() / 2);
    [places, second]
        .into_iter()
        .flat_map(|half| {
            let mut half: Vec<usize> = half.into_iter().map(|(_, i)| i).collect();
            half.sort_unstable();
            halved(sites, half, most)
        })
        .collect()
}

/// The set the tags of a house name, by what it is built of and by its roof.
fn named_sets(site: &Site) -> impl Iterator<Item = HouseSet> {
    let value = |key: &str| site.tags.get(key).map(|v| v.trim().to_ascii_lowercase());
    let material = value("building:material").and_then(|v| match v.as_str() {
        "wood" | "timber" | "timber_framing" | "log" | "logs" => Some(HouseSet::Timber),
        "brick" | "bricks" | "stone" | "masonry" | "sandstone" | "limestone" | "plaster"
        | "concrete" | "cement_block" => Some(HouseSet::Masonry),
        _ => None,
    });
    let roof = value("roof:colour").and_then(|v| is_red(&v).then_some(HouseSet::RedRoof));
    material.into_iter().chain(roof)
}

/// Whether the value of a colour tag is a red or a brown.
fn is_red(colour: &str) -> bool {
    if let Some(hex) = colour.strip_prefix('#') {
        let part = |from: usize| {
            let digits = match hex.len() {
                6 => hex.get(2 * from..2 * from + 2)?.to_string(),
                3 => hex.get(from..=from)?.repeat(2),
                _ => return None,
            };
            u32::from_str_radix(&digits, 16).ok()
        };
        // the red is half as strong again as each other colour
        return matches!((part(0), part(1), part(2)), (Some(r), Some(g), Some(b)) if 2 * r > 3 * g && 2 * r > 3 * b);
    }
    [
        "red",
        "brown",
        "maroon",
        "orange",
        "firebrick",
        "sienna",
        "terracotta",
    ]
    .iter()
    .any(|name| colour.contains(name))
}

struct Dresser<'a, 'b> {
    input: &'b QuarterInput<'a>,
    suits: &'b [Suits],
}

impl Dresser<'_, '_> {
    fn houses<'c>(&'c self, of: &'c [usize]) -> impl Iterator<Item = usize> + 'c {
        (of.iter().copied()).filter(|&i| is_house(self.input.categories.get(i)))
    }

    /// Whether a house of `set` fits the building.
    fn has_fitting(&self, i: usize, set: HouseSet) -> bool {
        let (Some(site), Some(suits)) = (self.input.sites.get(i), self.suits.get(i)) else {
            return false;
        };
        (self.input.models.houses(suits).into_iter())
            .any(|m| m.set == Some(set) && suits.low_enough(m) && fits(site, m))
    }

    /// The part of the houses of `of` that a model of `set` fits.
    #[expect(clippy::cast_precision_loss, reason = "the houses of one place")]
    fn fitting(&self, of: &[usize], set: HouseSet) -> f64 {
        let houses = self.houses(of).count().max(1);
        let fit = self
            .houses(of)
            .filter(|&i| self.has_fitting(i, set))
            .count();
        fit as f64 / houses as f64
    }

    /// Whether the houses of `of` are of wood more often: most stand high or in the forest.
    fn in_wood(&self, of: &[usize]) -> bool {
        let high = |site: &Site| {
            self.input.terrain.is_some_and(|ground| {
                real_height_m(ground, self.input.scale.height, site.rect.centre) > HIGH_M
            })
        };
        let wood = (of.iter())
            .filter_map(|&i| self.input.sites.get(i))
            .filter(|site| site.setting.forest || high(site))
            .count();
        2 * wood > of.len()
    }

    /// The set that the tags of the houses of `of` name, if enough of them do.
    fn tagged(&self, of: &[usize]) -> Option<HouseSet> {
        let mut votes: BTreeMap<HouseSet, usize> = BTreeMap::new();
        let mut tagged = 0_usize;
        for site in self.houses(of).filter_map(|i| self.input.sites.get(i)) {
            let named: BTreeSet<HouseSet> = named_sets(site).collect();
            tagged += usize::from(!named.is_empty());
            for set in named {
                *votes.entry(set).or_default() += 1;
            }
        }
        if tagged == 0 || TAGGED_OF * tagged < self.houses(of).count() {
            return None;
        }
        let most = votes
            .iter()
            .max_by_key(|(set, n)| (**n, std::cmp::Reverse(**set)))?;
        Some(*most.0).filter(|set| self.fitting(of, *set) >= LEAST_FITTING)
    }

    /// The look of the district with these buildings.
    fn look(&self, of: &[usize]) -> Look {
        if self.input.climate == Climate::Dry {
            return Look {
                houses: HouseSet::TownD,
                rows: [HouseSet::TownD, HouseSet::TownC, HouseSet::TownC],
            };
        }
        let first = (of.iter())
            .filter_map(|&i| self.input.sites.get(i))
            .map(|s| s.id)
            .min();
        let id = first.map_or_else(String::new, |id| id.object().feature);
        let lot = hash_of(self.input.seed, &["houses", "rows", &id], (0, 0), 0);
        let rows = ROWS
            .get(usize::try_from(lot % 3).unwrap_or(0))
            .copied()
            .unwrap_or([HouseSet::TownA, HouseSet::TownB, HouseSet::TownC]);
        let houses = self.tagged(of).unwrap_or_else(|| {
            let wood = self.in_wood(of);
            let weights = DRAW.map(|(set, plain, in_wood)| {
                let weight = if wood { in_wood } else { plain };
                (set, weight * self.fitting(of, set))
            });
            let mut rng = rng_for(self.input.seed, &["houses", "set", &id], (0, 0));
            drawn(&weights, unit(&mut rng))
        });
        Look { houses, rows }
    }

    /// The houses of a quarter that are of the guest set: those of an inn or a shop, then the largest, of the ones a
    /// model of it fits.
    fn guests(&self, of: &[usize]) -> Vec<usize> {
        let most = self.houses(of).count() / GUEST_OF;
        let mut found: Vec<(bool, f64, usize)> = self
            .houses(of)
            .filter(|&i| self.has_fitting(i, HouseSet::Masonry))
            .filter_map(|i| {
                let site = self.input.sites.get(i)?;
                Some((!is_an_inn(site), site.area_m2, i))
            })
            .collect();
        found.sort_by(|a, b| {
            (a.0.cmp(&b.0))
                .then(b.1.total_cmp(&a.1))
                .then(a.2.cmp(&b.2))
        });
        found.into_iter().take(most).map(|(_, _, i)| i).collect()
    }
}

/// Whether guests sleep, eat or buy in the building.
fn is_an_inn(site: &Site) -> bool {
    std::iter::once(&site.tags).chain(&site.inside).any(|tags| {
        let one_of = |key: &str, values: &[&str]| {
            tags.get(key).is_some_and(|v| values.contains(&v.as_str()))
        };
        one_of("tourism", &["hotel", "hostel", "guest_house", "motel"])
            || one_of("building", &["hotel"])
            || one_of(
                "amenity",
                &["restaurant", "pub", "bar", "cafe", "biergarten"],
            )
            || tags.contains_key("shop")
    })
}

/// The set that `lot`, from 0 to 1, falls on, by the weights; the first where none has any.
fn drawn(weights: &[(HouseSet, f64); 3], lot: f64) -> HouseSet {
    let sum: f64 = weights.iter().map(|(_, weight)| weight).sum();
    let mut left = lot * sum;
    for (set, weight) in weights {
        left -= weight;
        if left < 0.0 {
            return *set;
        }
    }
    weights.first().map_or(HouseSet::Timber, |one| one.0)
}

/// Says for every building of `input` which sets its model is taken from, the best first ([`Suits::sets`]).
pub(super) fn dress(input: &QuarterInput<'_>, suits: &mut [Suits]) {
    let barriers = barriers(input);
    let reach = GROUP_M * input.scale.horizontal;
    let mut looks: Vec<Option<Look>> = vec![None; input.sites.len()];
    let mut guests: BTreeSet<usize> = BTreeSet::new();
    // the quarters that have guests
    let mut in_a_quarter: BTreeSet<usize> = BTreeSet::new();
    {
        let dresser = Dresser {
            input,
            suits: &*suits,
        };
        let mut wear = |of: &[usize], look: Look| {
            for &i in of {
                if let Some(slot) = looks.get_mut(i) {
                    *slot = Some(look);
                }
            }
        };
        for group in input.groups {
            if !matches!(group.kind, GroupKind::Village | GroupKind::Town) {
                continue;
            }
            let main: Vec<usize> = (group.members.iter().copied())
                .filter(|&i| {
                    input
                        .standing
                        .get(i)
                        .is_some_and(|s| s.role != Role::Outbuilding)
                })
                .collect();
            let parts = parts(input.sites, &main, reach, &barriers);
            let districts: Vec<Vec<usize>> = if group.kind == GroupKind::Village {
                vec![main]
            } else {
                districts(input.sites, parts.clone())
            };
            for district in &districts {
                wear(district, dresser.look(district));
            }
            for quarter in parts
                .into_iter()
                .flat_map(|part| halved(input.sites, part, QUARTER))
            {
                let row = |i: &usize| input.categories.get(*i) == Some(&Some(Category::RowHouse));
                if input.climate != Climate::Dry && !quarter.iter().any(row) {
                    guests.extend(dresser.guests(&quarter));
                    in_a_quarter.extend(quarter);
                }
            }
        }
        // an inn and a shop on a farm or alone
        let alone = (0..input.sites.len())
            .filter(|i| input.climate != Climate::Dry && looks.get(*i) == Some(&None));
        guests.extend(alone.filter(|&i| {
            input.sites.get(i).is_some_and(is_an_inn) && dresser.has_fitting(i, HouseSet::Masonry)
        }));
    }
    // a farm and a single house look as the nearest place does
    let places = RTree::bulk_load(
        (looks.iter().enumerate())
            .filter_map(|(i, look)| Some(GeomWithData::new(centre(input.sites.get(i)?), (*look)?)))
            .collect(),
    );
    // of a group all together, by its first building
    let mut first_of: Vec<usize> = (0..input.sites.len()).collect();
    for group in input.groups {
        let Some(&first) = group.members.first() else {
            continue;
        };
        for &i in &group.members {
            if let Some(slot) = first_of.get_mut(i) {
                *slot = first;
            }
        }
    }
    let all: Vec<usize> = (0..input.sites.len()).collect();
    let mut of_the_map: Option<Look> = None;
    for i in 0..input.sites.len() {
        let near = || {
            let first = input.sites.get(*first_of.get(i)?)?;
            Some(places.nearest_neighbor(centre(first))?.data)
        };
        let look = looks.get(i).copied().flatten().or_else(near);
        let look = look.unwrap_or_else(|| {
            *of_the_map.get_or_insert_with(|| {
                Dresser {
                    input,
                    suits: &*suits,
                }
                .look(&all)
            })
        });
        let sets = match input.categories.get(i) {
            Some(Some(Category::RowHouse)) => look.rows.to_vec(),
            _ if guests.contains(&i) => vec![HouseSet::Masonry, look.houses],
            _ if in_a_quarter.contains(&i) => vec![look.houses, HouseSet::Masonry],
            _ => vec![look.houses],
        };
        if let Some(slot) = suits.get_mut(i) {
            slot.sets = sets;
        }
    }
}

/// The parts of a town that share a main set: the large ones cut up, and the small ones given to the nearest large one.
fn districts(sites: &[Site], parts: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    let (large, small): (Vec<_>, Vec<_>) = parts.into_iter().partition(|p| p.len() >= QUARTER);
    if large.is_empty() {
        return halved(sites, small.into_iter().flatten().collect(), DISTRICT);
    }
    let mut districts: Vec<Vec<usize>> = (large.into_iter())
        .flat_map(|part| halved(sites, part, DISTRICT))
        .collect();
    let tree = RTree::bulk_load(
        (districts.iter().enumerate())
            .flat_map(|(number, of)| {
                of.iter()
                    .filter_map(move |&i| Some(GeomWithData::new(centre(sites.get(i)?), number)))
            })
            .collect::<Vec<_>>(),
    );
    for part in small {
        // the district nearest to any building of the part
        let nearest = (part.iter())
            .filter_map(|&i| {
                let at = centre(sites.get(i)?);
                let near = tree.nearest_neighbor(at)?;
                Some((apart(at, *near.geom()), near.data))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some((_, number)) = nearest
            && let Some(district) = districts.get_mut(number)
        {
            district.extend(part);
        }
    }
    districts
}
