// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which buildings stand together, and what part each plays there (design 6.3). Distances are real ones.

use std::collections::BTreeMap;

use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

use super::models::{castle_or_palace, castle_tag_of_an_outbuilding, is_bare_ruin};
use super::read::boxed;
use super::{Category, Site};
use crate::flat::{LIMIT, Point, Rect, push};
use crate::netclean::root;
use crate::project::Scale;

/// Buildings whose centres are at most this far apart, in real metres, belong together. 51 m is the maintainer's word
/// (2026-12-28: "up to 51 m"); at 55 m one group held two villages of the example.
pub const GROUP_M: f64 = 51.0;
/// How many cells after one are looked at for a neighbour: a cell is a square whose diagonal is the group distance, so
/// a neighbour is at most two cells away on either axis.
const NEAR_CELLS: i64 = 2;
/// A smaller building, in real square metres, beside a larger one is an outbuilding.
const OUTBUILDING_M2: f64 = 40.0;
/// How far, wall to wall in real metres, "beside" reaches.
const BESIDE_M: f64 = 25.0;
/// The values of `building` that make an outbuilding whatever its size.
pub(super) const OUTBUILDING_KINDS: [&str; 4] = ["shed", "garage", "garages", "farm_auxiliary"];
/// Areas that differ by less than this, in square metres, are equal.
const SAME_M2: f64 = 0.01;

/// What a group of buildings is, by their number; bare ruins do not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    /// One or two buildings.
    Single,
    /// A farm or hamlet: 3 to 8.
    Farm,
    /// 9 to 60.
    Village,
    /// More than 60.
    Town,
}

/// The part a building plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A church, a school, a station and the like.
    Landmark,
    /// A building of its own.
    Main,
    /// A shed, a garage and the like.
    Outbuilding,
}

/// Buildings that stand together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// What it is.
    pub kind: GroupKind,
    /// Indices into the sites, ascending.
    pub members: Vec<usize>,
}

/// Where a site is in reality.
fn real(site: &Site, scale: &Scale) -> Point {
    (
        site.rect.centre.0 / scale.horizontal,
        site.rect.centre.1 / scale.horizontal,
    )
}

type Cell = (i64, i64);

/// The side of the cells the search for neighbours uses: two centres in one cell are within the group distance, which is
/// the diagonal of the square. Under [`MIN_CELL_M`] the grid stays at a millimetre, so that its indices stay small, and
/// the pairs of a cell are measured one by one instead.
fn cell_m(group_m: f64) -> f64 {
    group_m.max(MIN_CELL_M) / std::f64::consts::SQRT_2
}

/// The smallest side of a cell, in real metres: below it a distance is measured pair by pair rather than trusted to
/// the cell, whose diagonal is [`MIN_CELL_M`] then and no longer the group distance.
const MIN_CELL_M: f64 = 1e-3;

#[expect(
    clippy::cast_possible_truncation,
    reason = "the coordinate is at most LIMIT, far inside i64"
)]
fn cell(v: f64, cell_m: f64) -> i64 {
    (v / cell_m).floor() as i64
}

fn join(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parent, a), root(parent, b));
    if let Some(slot) = parent.get_mut(a.max(b)) {
        *slot = a.min(b);
    }
}

/// The groups of `sites` (sorted by id), in the order of their first member: buildings whose centres are within
/// [`GROUP_M`] in reality, directly or through others.
#[must_use]
pub fn groups(sites: &[Site], scale: &Scale) -> Vec<Group> {
    groups_at(sites, scale, GROUP_M)
}

/// [`groups`] at another distance: buildings whose centres are within `group_m` in reality, directly or through
/// others. The same groups as `groups` for [`GROUP_M`], as the cells only bound the search: one holds buildings no
/// further apart than `group_m`, and a neighbour of a building is never further than `NEAR_CELLS` cells.
#[must_use]
pub fn groups_at(sites: &[Site], scale: &Scale, group_m: f64) -> Vec<Group> {
    let grid_m = cell_m(group_m);
    let mut parent: Vec<usize> = (0..sites.len()).collect();
    // Everything in one cell belongs together; then it is enough to find one near pair of two cells. So the work
    // stays in step with the number of sites, however close they are.
    let mut cells: BTreeMap<Cell, Vec<GeomWithData<[f64; 2], usize>>> = BTreeMap::new();
    for (i, site) in sites.iter().enumerate() {
        let (x, y) = real(site, scale);
        if x.abs() <= LIMIT && y.abs() <= LIMIT {
            cells
                .entry((cell(x, grid_m), cell(y, grid_m)))
                .or_default()
                .push(GeomWithData::new([x, y], i));
        }
    }
    let trees: BTreeMap<Cell, RTree<GeomWithData<[f64; 2], usize>>> = cells
        .iter()
        .map(|(&at, points)| (at, RTree::bulk_load(points.clone())))
        .collect();
    for (&(x, y), points) in &cells {
        // the whole cell is one group only while its diagonal is the group distance: under a millimetre it is wider, so
        // the pairs are measured
        if grid_m * std::f64::consts::SQRT_2 <= group_m {
            for pair in points.windows(2) {
                if let [a, b] = pair {
                    join(&mut parent, a.data, b.data);
                }
            }
        } else if let Some(here) = trees.get(&(x, y)) {
            for p in points {
                let near = here.locate_within_distance(*p.geom(), group_m * group_m);
                for other in near {
                    join(&mut parent, p.data, other.data);
                }
            }
        }
        // the cells after this one that can hold a neighbour
        for (dx, dy) in
            (0..=NEAR_CELLS).flat_map(|dx| (-NEAR_CELLS..=NEAR_CELLS).map(move |dy| (dx, dy)))
        {
            if dx == 0 && dy <= 0 {
                continue;
            }
            let other = (x + dx, y + dy);
            let (Some(there), Some(others), Some(first)) =
                (trees.get(&other), cells.get(&other), points.first())
            else {
                continue;
            };
            let Some(second) = others.first() else {
                continue;
            };
            if root(&mut parent, first.data) == root(&mut parent, second.data) {
                continue;
            }
            // ask the larger cell for each point of the smaller one
            let (ask, tree) = match trees.get(&(x, y)) {
                Some(here) if points.len() > others.len() => (others, here),
                _ => (points, there),
            };
            let near = ask.iter().any(|p| {
                tree.nearest_neighbor(*p.geom()).is_some_and(|n| {
                    (n.geom()[0] - p.geom()[0]).hypot(n.geom()[1] - p.geom()[1]) <= group_m
                })
            });
            if near {
                join(&mut parent, first.data, second.data);
            }
        }
    }
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..sites.len() {
        members.entry(root(&mut parent, i)).or_default().push(i);
    }
    // a root is the first member of its group
    members
        .into_values()
        .map(|members| Group {
            // a bare ruin stands there, but nobody lives in it
            kind: match members
                .iter()
                .filter(|&&i| sites.get(i).is_some_and(|s| !is_bare_ruin(&s.tags)))
                .count()
            {
                0..=2 => GroupKind::Single,
                3..=8 => GroupKind::Farm,
                9..=60 => GroupKind::Village,
                _ => GroupKind::Town,
            },
            members,
        })
        .collect()
}

/// How far the group distance has to fall before two members of a group part, in real metres: the largest distance at
/// which they are still one group, that is the largest edge of their shortest way through the members `of` (the
/// bottleneck of a minimum spanning tree). 0 where one of them is no member or has no place.
///
/// Two places in one group stand this near: a constant under the distance makes two groups of them. It is not the
/// bottleneck of the whole group, which may be a spur that holds neither of them.
#[must_use]
pub fn apart_m(sites: &[Site], of: &[usize], a: usize, b: usize, scale: &Scale) -> f64 {
    let points: Vec<Option<Point>> = of
        .iter()
        .map(|&i| {
            sites
                .get(i)
                .map(|site| real(site, scale))
                .filter(|p| p.0.is_finite() && p.1.is_finite())
        })
        .collect();
    let at = |wanted: usize| of.iter().position(|&i| i == wanted);
    let (Some(start), Some(end)) = (at(a), at(b)) else {
        return 0.0;
    };
    let Some(first) = points.get(start).copied().flatten() else {
        return 0.0;
    };
    let apart = |p: Option<Point>, q: Option<Point>| match (p, q) {
        (Some(p), Some(q)) => (p.0 - q.0).hypot(p.1 - q.1),
        _ => 0.0,
    };
    // the largest edge of the shortest way from the start to each member, as a minimum spanning tree gives it
    let mut seen = vec![false; points.len()];
    if let Some(slot) = seen.get_mut(start) {
        *slot = true;
    }
    let mut narrow: Vec<f64> = points.iter().map(|&p| apart(Some(first), p)).collect();
    if let Some(slot) = narrow.get_mut(start) {
        *slot = 0.0;
    }
    while let Some(next) = (0..points.len())
        .filter(|&i| seen.get(i) == Some(&false))
        .min_by(|&x, &y| {
            let (x, y) = (
                narrow.get(x).copied().unwrap_or(f64::INFINITY),
                narrow.get(y).copied().unwrap_or(f64::INFINITY),
            );
            x.total_cmp(&y)
        })
    {
        let width = narrow.get(next).copied().unwrap_or(0.0);
        if next == end {
            return width.max(0.0);
        }
        if let Some(slot) = seen.get_mut(next) {
            *slot = true;
        }
        let picked = points.get(next).copied().flatten();
        for (k, &p) in points.iter().enumerate() {
            if seen.get(k) == Some(&false)
                && let Some(slot) = narrow.get_mut(k)
            {
                *slot = slot.min(apart(picked, p).max(width));
            }
        }
    }
    0.0
}

/// Whether the tags of a building, or for some uses of something in it, make it a landmark. What an outbuilding
/// holds does not count: a garage that reaches under a school is still a garage.
///
/// Besides the churches, castles, schools and the like, the places a village needs and would miss count (maintainer,
/// 2026-12-28: "churches, medieval castles, supermarkets and similar things" shall stay where possible): a supermarket,
/// a department store, a mall, a police station, a clinic, a pharmacy, a petrol station, a library, a theatre, a cinema
/// and a museum. Not other shops, restaurants, offices, banks or doctors. What model a landmark gets is another matter
/// ([`super::category`]): of these, only a supermarket and a pharmacy are a shop, a clinic a hospital and a police
/// station a police station; the others are a house or an office by their size and their group.
///
/// A hotel counts only where `hotels` says so ([`roles`] decides that): in a village or a town it is one more house,
/// the room of which the points of interest of the group need (design 6.3 rule 3). Anything else that makes it a
/// landmark counts there too: a hotel that is `historic`, one with a supermarket in it, and a named mountain hut.
fn is_landmark_at(site: &Site, hotels: bool) -> bool {
    match castle_or_palace(&site.tags) {
        // a ruin that was no castle
        Some(Category::Special) => return false,
        Some(_) => return true,
        None => {}
    }
    let own = |key: &str| site.tags.get(key).map(String::as_str);
    let outbuilding = own("building").is_some_and(|v| OUTBUILDING_KINDS.contains(&v));
    let inside = if outbuilding {
        &[][..]
    } else {
        &site.inside[..]
    };
    let named = |tags: &BTreeMap<String, String>| {
        matches!(
            tags.get("tourism").map(String::as_str),
            Some("alpine_hut" | "wilderness_hut")
        ) && (tags.contains_key("name") || site.tags.contains_key("name"))
    };
    // a hotel is its own `building` tag, and `tourism=hotel` on it or on what is inside it
    let own_hotel = own("building") == Some("hotel");
    let a_hotel = |tags: &BTreeMap<String, String>| {
        matches!(tags.get("tourism").map(String::as_str), Some("hotel"))
    };
    matches!(
        own("building"),
        Some(
            "church"
                | "chapel"
                | "cathedral"
                | "monastery"
                | "school"
                | "hospital"
                | "townhall"
                | "fire_station"
                | "train_station"
                | "station"
                | "supermarket"
                | "police"
        )
    ) || matches!(own("railway"), Some("station" | "halt"))
        || own("historic").is_some_and(|v| v != "no") && !castle_tag_of_an_outbuilding(&site.tags)
        // a prayer room in a nursing home makes no church of it
        || own("amenity") == Some("place_of_worship")
        || hotels && own_hotel
        || std::iter::once(&site.tags).chain(inside).any(|tags| {
            matches!(
                tags.get("amenity").map(String::as_str),
                Some(
                    "monastery"
                        | "school"
                        | "hospital"
                        | "townhall"
                        | "fire_station"
                        | "police"
                        | "clinic"
                        | "pharmacy"
                        | "fuel"
                        | "library"
                        | "theatre"
                        | "cinema"
                )
            ) || matches!(
                tags.get("shop").map(String::as_str),
                Some("supermarket" | "department_store" | "mall")
            ) || matches!(tags.get("tourism").map(String::as_str), Some("museum"))
                || hotels && a_hotel(tags)
                || named(tags)
        })
}

/// The role of every site, in the order of `sites`. A hotel is a landmark only in a single or on a farm: in a village
/// or a town it is one more house (design 6.3 rule 3), unless something else makes it a landmark.
#[must_use]
pub fn roles(sites: &[Site], groups: &[Group], scale: &Scale) -> Vec<Role> {
    let mut kind_of: Vec<Option<GroupKind>> = vec![None; sites.len()];
    for group in groups {
        for &i in &group.members {
            if let Some(slot) = kind_of.get_mut(i) {
                *slot = Some(group.kind);
            }
        }
    }
    let mut roles: Vec<Role> = sites
        .iter()
        .enumerate()
        .map(|(i, site)| {
            let hotels = !matches!(
                kind_of.get(i).copied().flatten(),
                Some(GroupKind::Village | GroupKind::Town)
            );
            if is_landmark_at(site, hotels) {
                Role::Landmark
            } else if site
                .tags
                .get("building")
                .is_some_and(|v| OUTBUILDING_KINDS.contains(&v.as_str()))
            {
                Role::Outbuilding
            } else {
                Role::Main
            }
        })
        .collect();
    for group in groups {
        mark_small_beside_larger(sites, &group.members, scale, &mut roles);
    }
    roles
}

/// Makes outbuildings of the small main buildings of a group that stand beside a larger one.
fn mark_small_beside_larger(sites: &[Site], members: &[usize], scale: &Scale, roles: &mut [Role]) {
    let rect = |site: &Site| Rect {
        centre: real(site, scale),
        ..site.rect
    };
    let mut largest: Vec<(&Site, usize)> = members
        .iter()
        .filter_map(|&i| sites.get(i).map(|s| (s, i)))
        .collect();
    largest.sort_by(|a, b| b.0.area_m2.total_cmp(&a.0.area_m2).then(a.1.cmp(&b.1)));
    // holds only buildings larger than the one asked for, so that the first near one ends the search
    let mut larger: RTree<GeomWithData<Rectangle<[f64; 2]>, usize>> = RTree::new();
    let mut waiting = largest.iter().peekable();
    for &(site, i) in &largest {
        while let Some(&&(other, j)) = waiting.peek()
            && other.area_m2 > site.area_m2 + SAME_M2
        {
            larger.insert(boxed(&rect(other).corners(), j));
            waiting.next();
        }
        if site.area_m2 >= OUTBUILDING_M2 || roles.get(i) != Some(&Role::Main) {
            continue;
        }
        let own = rect(site);
        let reach = own.half.0.hypot(own.half.1) + BESIDE_M;
        let around = AABB::from_corners(
            [own.centre.0 - reach, own.centre.1 - reach],
            [own.centre.0 + reach, own.centre.1 + reach],
        );
        let beside = larger
            .locate_in_envelope_intersecting(around)
            .filter_map(|near| sites.get(near.data))
            // `push` answers when the two are nearer than the gap, or overlap
            .any(|other| push(&own, &rect(other), BESIDE_M + 1e-6).is_some());
        if beside && let Some(role) = roles.get_mut(i) {
            *role = Role::Outbuilding;
        }
    }
}
