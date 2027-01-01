// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Which side of which street a building of a village or a town belongs to (design 6.3, rule 4).
//!
//! What is near to what is a question of the real place: a building and the line of a road are both at their scaled
//! places, and the distance from a wall to the edge of the road is real metres. A place along a road is a map one, as
//! the parts of a stretch are in every change of the roads.

use std::collections::BTreeMap;

use super::network::{Lines, real_rect, whole_id};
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
    sites
        .iter()
        .enumerate()
        .map(|(i, site)| {
            if !matches!(kinds.get(&i), Some(GroupKind::Village | GroupKind::Town)) {
                return None;
            }
            match roles.get(i) {
                Some(Role::Main) => streets.foot(site, reach_m.max(SIDE_M)),
                Some(Role::Landmark) => streets.foot(site, SIDE_M),
                _ => None,
            }
        })
        .collect()
}

/// The side of the road that every building of `groups` outside the villages and towns stands at in reality, in the order
/// of `sites`, as the plan leaves the roads (design 6.7, rule 3): `None` for a building of a village or a town, and for
/// one whose wall is more than [`AT_ROAD_M`] from the edge of every road of `before`.
///
/// The roads of `after` are those that stay. A building keeps its own road as long as that runs past it, also when it
/// became narrower and another one is nearer now. One whose own road went belongs to the nearest of them whose edge is at
/// most `reach_m` real metres from its wall, as a house of a town does. Either way it keeps the distance to the road that
/// it has from its own.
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
        *slot = real.nearest(site, AT_ROAD_M).and_then(|near| {
            let own = near.foot(site)?;
            let line_m = near.away_m + near.width_m / 2.0;
            let foot = (stay.same_road(&own, site, line_m))
                .or_else(|| stay.foot(site, reach_m.max(AT_ROAD_M)))?;
            Some(Foot {
                away_m: own.away_m,
                ..foot
            })
        });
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

    /// The side of the nearest street whose edge is at most `side_m` real metres from the wall of `site` (see [`feet`]).
    fn foot(&self, site: &Site, side_m: f64) -> Option<Foot> {
        self.nearest(site, side_m)?.foot(site)
    }

    /// The side of the road of `own` that `site` stands at, where that road still runs past it: its stretch, or a part of
    /// it, no further from the wall than `line_m`, in real metres to the middle of the road. That it became narrower
    /// makes it no other road.
    fn same_road(&self, own: &Foot, site: &Site, line_m: f64) -> Option<Foot> {
        let line = |near: &NearStretch| near.away_m + near.width_m / 2.0;
        let near = (self.near(site, line_m).into_iter())
            .filter(|near| whole_id(&near.stretch.id) == own.side.stretch)
            .filter(|near| line(near) <= line_m + SAME_M)
            .min_by(|a, b| line(a).total_cmp(&line(b)).then(a.place.cmp(&b.place)))?;
        near.foot(site)
    }

    /// A side of each street whose edge is at most `reach_m` real metres from the wall of `site`, the one it stands on,
    /// for a building that stands at `own` in reality ([`at_road`]): the nearest first as in [`feet`], each with the
    /// distance to the road that the building has there.
    pub(super) fn feet_of(&self, own: &Foot, site: &Site, reach_m: f64) -> Vec<Foot> {
        let mut near = self.near(site, reach_m.max(AT_ROAD_M));
        near.sort_by(|a, b| a.away_m.total_cmp(&b.away_m).then_with(|| a.bigger(b)));
        (near.iter())
            .filter_map(|near| near.foot(site))
            .map(|foot| Foot {
                away_m: own.away_m,
                ..foot
            })
            .collect()
    }

    /// The streets whose edge is at most `side_m` real metres from the wall of `site`, in the order of the graph.
    fn near(&self, site: &Site, side_m: f64) -> Vec<NearStretch<'a>> {
        // the roads whose edge may reach the wall, that is whose line is no further than the widest half beyond
        let near = self
            .lines
            .near(&real_rect(site, self.horizontal), side_m + WIDEST_HALF_M);
        near.iter()
            .filter_map(|(&place, near)| {
                let stretch = self.graph.stretches.get(place)?;
                let width_m = stretch.family.width_m();
                let away_m = near.away - width_m / 2.0;
                // a value that is no number keeps nothing
                (away_m <= side_m).then(|| NearStretch {
                    stretch,
                    place,
                    away_m,
                    width_m,
                    way: stretch.made_of().into_iter().min().unwrap_or(i64::MAX),
                })
            })
            .collect()
    }

    /// The nearest of [`Streets::near`].
    fn nearest(&self, site: &Site, side_m: f64) -> Option<NearStretch<'a>> {
        let found = self.near(site, side_m);
        let nearest = (found.iter())
            .map(|near| near.away_m)
            .fold(f64::INFINITY, f64::min);
        (found.into_iter())
            .filter(|near| near.away_m <= nearest + SAME_M)
            .min_by(NearStretch::bigger)
    }
}

/// From the wall of `site` to the edge of a road of which `runs` were built, `half_m` to either side of them, in real metres
/// as in [`feet`]; `None` where that is more than `reach_m`.
pub(super) fn away_as_built<'p>(
    site: &Site,
    runs: impl Iterator<Item = &'p [Point]>,
    half_m: f64,
    horizontal: f64,
    reach_m: f64,
) -> Option<f64> {
    let lines = Lines::new(
        runs.map(|run| (0, run, (0.0, polyline_length(run)))),
        horizontal,
    );
    let near = lines.near(&real_rect(site, horizontal), reach_m + half_m);
    near.get(&0).map(|near| near.away - half_m)
}

/// A street near a building.
struct NearStretch<'a> {
    stretch: &'a Stretch,
    /// Its place in the graph.
    place: usize,
    /// From the wall of the building to its edge, in real metres.
    away_m: f64,
    width_m: f64,
    /// The lowest way it is made of.
    way: i64,
}

impl NearStretch<'_> {
    /// The side of it that `site` stands on, and where along it.
    fn foot(&self, site: &Site) -> Option<Foot> {
        let (along_m, left) = foot_on(self.stretch, site.rect.centre)?;
        Some(Foot {
            side: SideId {
                stretch: self.stretch.id.clone(),
                left,
            },
            along_m,
            away_m: self.away_m,
        })
    }

    /// Of two as near the bigger road first, then the lower way id; of two stretches of one way the one the graph lists
    /// first.
    fn bigger(&self, other: &Self) -> std::cmp::Ordering {
        (other.width_m.total_cmp(&self.width_m))
            .then(self.way.cmp(&other.way))
            .then(self.place.cmp(&other.place))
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
