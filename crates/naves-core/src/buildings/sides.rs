// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which side of which street a building of a village or a town belongs to (design 6.3, rule 4).
//!
//! What is near to what is a question of the real place: a building and the line of a road are both at their scaled
//! places, and the distance from a wall to the edge of the road is real metres. A place along a road is a map one, as
//! the parts of a stretch are in every change of the roads.

use std::collections::{BTreeMap, BTreeSet};

use super::network::{Lines, real_rect};
use super::rows::AWAY_MAX_M;
use super::{Group, GroupKind, Role, Site};
use crate::flat::Point;
use crate::project::Scale;
use crate::roadnet::{RoadGraph, Stretch, polyline_length};

/// A main building further from the edge of its street than this, in real metres from its wall, is of the yard of its
/// block and not of a street side.
const SIDE_M: f64 = 40.0;
/// A single building or one of a farm stands **at a road** when its wall is at most this far from the edge of one, in
/// real metres: the most a row leaves between a house and its road. So its real distance is one the rules for the
/// houses of a street can keep, and what stands further off has ground of its own before it and is no house of a road.
const AT_ROAD_M: f64 = AWAY_MAX_M;
/// Two roads whose edges are equally near to a wall, in real metres, are a tie.
const SAME_M: f64 = 0.01;
/// The widest half of a road, in real metres (the 12 m family of a motorway): the search asks for the roads whose line
/// is this much further away than [`SIDE_M`], and the edges are told apart afterwards.
const WIDEST_HALF_M: f64 = 6.0;

/// One side of one stretch of the road graph.
///
/// Left is the side to the left in the direction the stretch is drawn, that is from its start to its end.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SideId {
    /// The stretch, by [`Stretch::id`].
    pub stretch: String,
    /// The left side in the direction of the stretch, the right side otherwise.
    pub left: bool,
}

/// Where a building stands beside the street it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Foot {
    /// The side of the street.
    pub side: SideId,
    /// Its place in the row: how far along the stretch the building's centre stands beside it, in map metres from the
    /// start of the stretch.
    pub along_m: f64,
    /// In reality from the wall of the building to the edge of the road, in real metres.
    pub away_m: f64,
}

/// Whether vehicles drive on a stretch: not a railway, and neither a bridge nor a tunnel, under which the ground is
/// not the ground of a street side.
fn drives(s: &Stretch) -> bool {
    s.drivable && !s.bridge && !s.tunnel
}

/// How long each side of each stretch of the roads is, in map metres, both sides of every stretch of `graph`: what the
/// fronts and the gaps of the buildings of a side have to fit in (design 6.4, rule 5).
#[must_use]
pub fn side_lengths(graph: &RoadGraph) -> BTreeMap<SideId, f64> {
    let mut lengths = BTreeMap::new();
    for stretch in &graph.stretches {
        let len = polyline_length(&stretch.points);
        for left in [true, false] {
            lengths.insert(
                SideId {
                    stretch: stretch.id.clone(),
                    left,
                },
                len,
            );
        }
    }
    lengths
}

/// The side of a street that every building belongs to, in the order of `sites`: `None` for everything that is no main
/// building or landmark of a village or a town, and for one that no such street stands within 40 m of, which is then of
/// the yard of its block.
///
/// The street is the nearest stretch that vehicles drive on, a bridge and a tunnel not counting: under them the ground
/// is not the ground of a street side. Driveways are painted paths and in no road graph, so a building beside one
/// belongs to the street the driveway comes from. A foot beyond the end of a stretch is that end.
///
/// **The distances are real ones though the map is scaled.** A building keeps its real size at its scaled place, so
/// the distance from its wall to the line of the road is
///
/// ```text
/// wall to line (real metres) = d(centre of the building, line) on the map / scale.horizontal
///                              - the half of the building towards the road
/// ```
///
/// which is what [`crate::flat::Rect::distance`] gives for the rectangle at its real place, and
///
/// ```text
/// away_m = wall to line - half the width of the road's family
/// ```
///
/// is the distance to the edge of the road. Two roads whose edges are within a centimetre of each other are told by the
/// bigger road, that is the wider family, then by the lower way id of the ways the stretch is made of.
#[must_use]
pub fn feet(
    sites: &[Site],
    groups: &[Group],
    roles: &[Role],
    graph: &RoadGraph,
    scale: &Scale,
) -> Vec<Option<Foot>> {
    feet_within(sites, groups, roles, graph, scale, SIDE_M)
}

/// [`feet`] with another reach for the ordinary main buildings, in real metres from their walls: on a map at a scale
/// under 1:1 a house whose street went belongs to the next one that stays (design 6.4).
#[must_use]
pub(crate) fn feet_within(
    sites: &[Site],
    groups: &[Group],
    roles: &[Role],
    graph: &RoadGraph,
    scale: &Scale,
    reach_m: f64,
) -> Vec<Option<Foot>> {
    let kinds: BTreeMap<usize, GroupKind> = groups
        .iter()
        .flat_map(|group| group.members.iter().map(move |&i| (i, group.kind)))
        .collect();
    let streets = Streets::new(graph, scale);
    let none = BTreeSet::new();
    sites
        .iter()
        .enumerate()
        .map(|(i, site)| {
            if !matches!(kinds.get(&i), Some(GroupKind::Village | GroupKind::Town)) {
                return None;
            }
            match roles.get(i) {
                Some(Role::Main) => streets.foot(site, reach_m.max(SIDE_M), &none),
                Some(Role::Landmark) => streets.foot(site, SIDE_M, &none),
                _ => None,
            }
        })
        .collect()
}

/// The side of the road that every building of `groups` outside the villages and towns stands at in reality, in the order
/// of `sites`, as the plan leaves the roads (design 6.7, rule 3): `None` for a building of a village or a town, and for
/// one whose wall is more than [`AT_ROAD_M`] from the edge of every road of `before`.
///
/// The roads of `after` are those that stay. A building whose own road went belongs to the nearest of them whose edge is
/// at most `reach_m` real metres from its wall, as a house of a town does, and keeps the distance to the road that it has
/// from its own.
#[must_use]
pub(crate) fn at_road(
    sites: &[Site],
    groups: &[Group],
    before: &RoadGraph,
    after: &RoadGraph,
    scale: &Scale,
    reach_m: f64,
) -> Vec<Option<Foot>> {
    let (real, stay) = (Streets::new(before, scale), Streets::new(after, scale));
    let mut out: Vec<Option<Foot>> = vec![None; sites.len()];
    let small = (groups.iter())
        .filter(|group| matches!(group.kind, GroupKind::Single | GroupKind::Farm))
        .flat_map(|group| &group.members);
    for &i in small {
        let (Some(site), Some(slot)) = (sites.get(i), out.get_mut(i)) else {
            continue;
        };
        *slot = real
            .foot(site, AT_ROAD_M, &BTreeSet::new())
            .and_then(|own| stay.foot_of(&own, site, reach_m, &BTreeSet::new()));
    }
    out
}

/// The streets a building may belong to, ready to be asked.
pub(super) struct Streets<'a> {
    graph: &'a RoadGraph,
    lines: Lines,
    horizontal: f64,
}

impl<'a> Streets<'a> {
    /// The stretches of `graph` that vehicles drive on, without the bridges and the tunnels.
    pub(super) fn new(graph: &'a RoadGraph, scale: &Scale) -> Streets<'a> {
        let lines = Lines::new(
            graph
                .stretches
                .iter()
                .enumerate()
                .filter(|(_, s)| drives(s))
                .map(|(i, s)| (i, &s.points[..], (0.0, polyline_length(&s.points)))),
            scale.horizontal,
        );
        Streets {
            graph,
            lines,
            horizontal: scale.horizontal,
        }
    }

    /// The side of these streets that a building belongs to which stands at `own` in reality ([`at_road`]): the nearest one
    /// but for the stretches `not`, with the distance to the road it has there.
    pub(super) fn foot_of(
        &self,
        own: &Foot,
        site: &Site,
        reach_m: f64,
        not: &BTreeSet<String>,
    ) -> Option<Foot> {
        let foot = self.foot(site, reach_m.max(AT_ROAD_M), not)?;
        Some(Foot {
            away_m: own.away_m,
            ..foot
        })
    }

    /// The side of the nearest street whose edge is at most `side_m` real metres from the wall of `site` (see [`feet`]),
    /// but for the stretches `not`.
    fn foot(&self, site: &Site, side_m: f64, not: &BTreeSet<String>) -> Option<Foot> {
        // the roads whose edge may reach the wall, that is whose line is no further than the widest half beyond
        let near = self
            .lines
            .near(&real_rect(site, self.horizontal), side_m + WIDEST_HALF_M);
        let mut found: Vec<(f64, f64, i64, usize)> = Vec::new();
        for (&line, near) in &near {
            let Some(stretch) = self.graph.stretches.get(line) else {
                continue;
            };
            let width = stretch.family.width_m();
            let away = near.away - width / 2.0;
            // a value that is no number keeps nothing
            if away > side_m || away.is_nan() || not.contains(&stretch.id) {
                continue;
            }
            let way = stretch.made_of().into_iter().min().unwrap_or(i64::MAX);
            found.push((away, width, way, line));
        }
        let nearest = found.iter().map(|own| own.0).fold(f64::INFINITY, f64::min);
        // the bigger road, then the lower way id; of two stretches of one way the one the graph lists first
        let (away_m, _, _, line) = found
            .into_iter()
            .filter(|own| own.0 <= nearest + SAME_M)
            .max_by(|a, b| a.1.total_cmp(&b.1).then(b.2.cmp(&a.2)).then(b.3.cmp(&a.3)))?;
        let stretch = self.graph.stretches.get(line)?;
        let (along_m, left) = foot_on(stretch, site.rect.centre)?;
        Some(Foot {
            side: SideId {
                stretch: stretch.id.clone(),
                left,
            },
            along_m,
            away_m,
        })
    }
}

/// The foot of `at` on the line of `stretch`: how far along it, in map metres from its start, the place nearest to
/// `at` lies, and whether `at` is on its left side in the direction it is drawn. Beyond an end the foot is that end,
/// and the side is told by the segment the end belongs to.
fn foot_on(stretch: &Stretch, at: Point) -> Option<(f64, bool)> {
    if !(at.0.is_finite() && at.1.is_finite()) {
        return None;
    }
    let mut run = 0.0;
    let mut best: Option<(f64, f64, bool)> = None;
    for pair in stretch.points.windows(2) {
        let &[a, b] = pair else { continue };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let square = dx * dx + dy * dy;
        let length = square.sqrt();
        let share = if square > 0.0 {
            (((at.0 - a.0) * dx + (at.1 - a.1) * dy) / square).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (ox, oy) = (at.0 - (a.0 + share * dx), at.1 - (a.1 + share * dy));
        let apart = ox * ox + oy * oy;
        if best.is_none_or(|(nearest, ..)| apart < nearest) {
            // a quarter turn to the left of `a` to `b` is (-dy, dx)
            let left = dx * (at.1 - a.1) - dy * (at.0 - a.0) > 0.0;
            best = Some((apart, run + share * length, left));
        }
        run += length;
    }
    best.map(|(_, along_m, left)| (along_m, left))
}
