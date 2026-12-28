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

/// Buildings whose centres are at most this far apart, in real metres, belong together.
const GROUP_M: f64 = 55.0;
/// The side of the cells the search for neighbours uses: two centres in one cell are within [`GROUP_M`].
const CELL_M: f64 = 38.8;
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

#[expect(
    clippy::cast_possible_truncation,
    reason = "the coordinate is at most LIMIT, far inside i64"
)]
fn cell(v: f64) -> i64 {
    (v / CELL_M).floor() as i64
}

fn join(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parent, a), root(parent, b));
    if let Some(slot) = parent.get_mut(a.max(b)) {
        *slot = a.min(b);
    }
}

/// The groups of `sites` (sorted by id), in the order of their first member: buildings whose centres are within
/// 55 m in reality, directly or through others.
#[must_use]
pub fn groups(sites: &[Site], scale: &Scale) -> Vec<Group> {
    let mut parent: Vec<usize> = (0..sites.len()).collect();
    // Everything in one cell belongs together; then it is enough to find one near pair of two cells. So the work
    // stays in step with the number of sites, however close they are.
    let mut cells: BTreeMap<Cell, Vec<GeomWithData<[f64; 2], usize>>> = BTreeMap::new();
    for (i, site) in sites.iter().enumerate() {
        let (x, y) = real(site, scale);
        if x.abs() <= LIMIT && y.abs() <= LIMIT {
            cells
                .entry((cell(x), cell(y)))
                .or_default()
                .push(GeomWithData::new([x, y], i));
        }
    }
    let trees: BTreeMap<Cell, RTree<GeomWithData<[f64; 2], usize>>> = cells
        .iter()
        .map(|(&at, points)| (at, RTree::bulk_load(points.clone())))
        .collect();
    for (&(x, y), points) in &cells {
        for pair in points.windows(2) {
            if let [a, b] = pair {
                join(&mut parent, a.data, b.data);
            }
        }
        // the cells after this one that can hold a neighbour
        for (dx, dy) in (0..=2_i64).flat_map(|dx| (-2..=2_i64).map(move |dy| (dx, dy))) {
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
                    (n.geom()[0] - p.geom()[0]).hypot(n.geom()[1] - p.geom()[1]) <= GROUP_M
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

/// Whether the tags of a building, or for some uses of something in it, make it a landmark. What an outbuilding
/// holds does not count: a garage that reaches under a school is still a garage.
pub(super) fn is_landmark(site: &Site) -> bool {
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
                | "hotel"
        )
    ) || matches!(own("railway"), Some("station" | "halt"))
        || own("historic").is_some_and(|v| v != "no") && !castle_tag_of_an_outbuilding(&site.tags)
        // a prayer room in a nursing home makes no church of it
        || own("amenity") == Some("place_of_worship")
        || std::iter::once(&site.tags).chain(inside).any(|tags| {
            matches!(
                tags.get("amenity").map(String::as_str),
                Some(
                    "monastery"
                        | "school"
                        | "hospital"
                        | "townhall"
                        | "fire_station"
                )
            ) || tags.get("tourism").is_some_and(|v| v == "hotel")
                || named(tags)
        })
}

/// The role of every site, in the order of `sites`.
#[must_use]
pub fn roles(sites: &[Site], groups: &[Group], scale: &Scale) -> Vec<Role> {
    let mut roles: Vec<Role> = sites
        .iter()
        .map(|site| {
            if is_landmark(site) {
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
