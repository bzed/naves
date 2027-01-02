// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water kept under the roads that are built: how low the roads, tracks and lots of a map lie beside and in its water,
//! and how far down that takes the water.
//!
//! The levels are solved before the roads are, on the terrain alone, and a road that then goes through a cut lies under
//! them. The road is not raised for it: the water comes down. [`Caps::of`] reads the built roads ([`Stand`]) against the
//! first levels, and [`crate::water::levels::water_levels_under`] solves them again with those caps. The planes of the lakes
//! are laid beside the places a lake could not go down for ([`crate::water::pieces::lake_planes_beside`]).
//!
//! **The water comes down only so far**: [`REACH_LOWER_MAX_M`] for a reach and [`LAKE_LOWER_FOR_ROADS_M`] for a lake. A
//! reach takes what it was lowered by along downstream until the ground lies as low, so a road at the bottom of a deep cut
//! would otherwise make a trench of the valley below it. What still stands on the road there is told by
//! [`crate::water::wet`].

use std::collections::BTreeMap;

use rstar::primitives::GeomWithData;
use rstar::{AABB, RTree};

use crate::conform::AreaPatch;
use crate::corridor::{Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::profile::RoadStrip;
use crate::water::BANK_FREEBOARD_M;
use crate::water::beds::{figures, nearest_on};
use crate::water::levels::Levels;
use crate::water::network::FlowNetwork;
use crate::water::pieces::LakePlanes;
use crate::water::wet::{WET_WIDTH_SHARE, steps};

/// How far the surface of a reach is taken down at most for a road, a track or a lot, in metres.
pub const REACH_LOWER_MAX_M: f64 = 2.0;

/// How far the level of a lake is taken down at most for them, in metres.
pub const LAKE_LOWER_FOR_ROADS_M: f64 = 1.0;

/// How far under a road the water is kept, in metres: a little more than what counts as water on the road
/// ([`crate::water::wet::WET_MIN_M`]), because the pieces are laid straight over a profile that bends.
pub const ROAD_DRY_M: f64 = 0.1;

/// A place of a road, a track or a lot on the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stand {
    /// Where, on the centre line of a road or a track.
    pub at: Pt,
    /// How high it is built there, in metres.
    pub height_m: f64,
    /// How far to either side of the place it has to be dry, in metres.
    pub half_m: f64,
}

/// The places of `strips` on the ground, a metre apart; a bridge has none.
#[must_use]
pub fn stands_of_strips(strips: &[RoadStrip]) -> Vec<Stand> {
    let mut out = Vec::new();
    for strip in strips {
        for (segment, pair) in strip.joints.windows(2).enumerate() {
            let &[a, b] = pair else { continue };
            if strip.bridge.get(segment).copied().unwrap_or(false) {
                continue;
            }
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            for at in steps((a.0, a.1), (b.0, b.1)).1 {
                let share = (at.0 - a.0).hypot(at.1 - a.1) / length;
                out.push(Stand {
                    at,
                    height_m: a.2 + (b.2 - a.2) * share,
                    half_m: strip.half_width * WET_WIDTH_SHARE,
                });
            }
        }
    }
    out.retain(|s| s.height_m.is_finite() && s.half_m.is_finite());
    out
}

/// The vertices of `base` in the lots of `areas`, at the height the lots give them.
#[must_use]
pub fn stands_of_lots(areas: &[AreaPatch], base: &Heightmap) -> Vec<Stand> {
    let cell = f64::from(base.cell_m);
    let mut out = Vec::new();
    for area in areas {
        for (at, ground) in crate::conform::area_vertices(area, base) {
            out.push(Stand {
                at,
                height_m: area.surface.target(at, ground),
                half_m: cell / 2.0,
            });
        }
    }
    out.retain(|s| s.height_m.is_finite() && s.half_m.is_finite());
    out
}

/// What stands at a place of [`Built`].
struct Over {
    height_m: f64,
    half_m: f64,
    /// The unit heading of the line it is a place of, where it is one of a line.
    heading: Option<Pt>,
}

impl Over {
    /// Whether the surface beside the place `at`, and not that of another place up or down its line, lies over `p`.
    fn lies_over(&self, at: Pt, p: Pt) -> bool {
        const BESIDE_M: f64 = 0.5;
        let (dx, dy) = (p.0 - at.0, p.1 - at.1);
        let apart = dx.hypot(dy);
        // the places of a line are a metre apart, and fan out on the outer side of a bend
        let abeam = self
            .heading
            .is_none_or(|(hx, hy)| (dx * hx + dy * hy).abs() <= 0.75 + 0.1 * apart);
        apart <= self.half_m + BESIDE_M && abeam
    }
}

/// The places the built roads, tracks and lots stand at, as a lookup by place.
pub struct Built {
    tree: RTree<GeomWithData<[f64; 2], Over>>,
}

impl Built {
    /// The lookup of `stands`: places that follow each other a metre or so apart are one line.
    #[must_use]
    pub fn of(stands: &[Stand]) -> Built {
        const ONE_LINE_M: f64 = 1.5;
        let heading = |a: &Stand, b: &Stand| {
            let (dx, dy) = (b.at.0 - a.at.0, b.at.1 - a.at.1);
            let apart = dx.hypot(dy);
            (apart > 1e-3 && apart <= ONE_LINE_M).then_some((dx / apart, dy / apart))
        };
        let places = stands.iter().enumerate().map(|(index, s)| {
            let next = stands.get(index + 1).and_then(|next| heading(s, next));
            let last = index
                .checked_sub(1)
                .and_then(|last| stands.get(last))
                .and_then(|last| heading(last, s));
            let over = Over {
                height_m: s.height_m,
                half_m: s.half_m,
                heading: next.or(last),
            };
            GeomWithData::new([s.at.0, s.at.1], over)
        });
        Built {
            tree: RTree::bulk_load(places.collect()),
        }
    }

    /// The height of the stand next to `p`, where one is within `reach_m` of it.
    #[must_use]
    pub fn near(&self, p: Pt, reach_m: f64) -> Option<f64> {
        let near = self.tree.nearest_neighbor([p.0, p.1])?;
        let &[x, y] = near.geom();
        ((x - p.0).hypot(y - p.1) <= reach_m).then_some(near.data.height_m)
    }

    /// The lowest height of the roads, tracks and lots that lie over `p`, half a metre beside them included.
    #[must_use]
    pub fn over(&self, p: Pt) -> Option<f64> {
        const WIDEST_M: f64 = 12.0;
        self.tree
            .locate_within_distance([p.0, p.1], WIDEST_M * WIDEST_M)
            .filter(|stand| {
                let &[x, y] = stand.geom();
                stand.data.lies_over((x, y), p)
            })
            .map(|stand| stand.data.height_m)
            .reduce(f64::min)
    }
}

/// How low the water has to stand for the roads that are built.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Caps {
    /// The highest bank top of a reach at each knot of [`Levels::reach_bank_top`], by its id: infinite where nothing caps it.
    /// A reach nothing caps has no entry.
    pub reaches: BTreeMap<String, Vec<f64>>,
    /// The highest level of a lake, by its id: only where that is under the level it had.
    pub lakes: BTreeMap<String, f64>,
    /// The lowest level of every lake, by its id: a reach that comes down for a road takes the lake at its end along no
    /// further than the lake would go for a road of its own.
    pub lake_floors: BTreeMap<String, f64>,
}

impl Caps {
    /// The caps the `stands` put on the water of `net`, which has the levels `first` and the lake planes `planes`.
    /// `reach_max_m` and `lake_max_m` are the most a reach and a lake give way.
    ///
    /// A stand counts for a reach where the water of it can be: within the top of the channel and a terrain cell (`cell_m`)
    /// of its line, over which the pieces are laid. It counts for a lake in one of its planes. A lake is not lowered for a
    /// stand that lies lower than it may go: the plane is left out there.
    #[must_use]
    pub fn of(
        net: &FlowNetwork,
        first: &Levels,
        planes: &LakePlanes,
        stands: &[Stand],
        cell_m: f64,
        (reach_max_m, lake_max_m): (f64, f64),
    ) -> Caps {
        let tree: RTree<GeomWithData<[f64; 2], usize>> = RTree::bulk_load(
            stands
                .iter()
                .enumerate()
                .map(|(index, stand)| GeomWithData::new([stand.at.0, stand.at.1], index))
                .collect(),
        );
        let widest = stands.iter().map(|s| s.half_m).fold(0.0, f64::max);
        let within = |lo: Pt, hi: Pt| {
            tree.locate_in_envelope(AABB::from_corners([lo.0, lo.1], [hi.0, hi.1]))
                .filter_map(|found| Some((found.data, stands.get(found.data)?)))
        };
        let mut caps = Caps {
            lake_floors: first
                .lake_level
                .iter()
                .map(|(lake, level)| (lake.clone(), level - lake_max_m))
                .collect(),
            ..Caps::default()
        };
        for reach in &net.reaches {
            // a creek carries no water that could stand on a road
            if matches!(reach.class, WaterClass::Creek) {
                continue;
            }
            let (bed_m, depth_m, slope) = figures(reach.channel);
            let half = bed_m.max(cell_m) / 2.0 + depth_m / slope + cell_m;
            let mut near: BTreeMap<usize, &Stand> = BTreeMap::new();
            for pair in reach.points.windows(2) {
                let &[a, b] = pair else { continue };
                let out = half + widest;
                near.extend(within(
                    (a.0.min(b.0) - out, a.1.min(b.1) - out),
                    (a.0.max(b.0) + out, a.1.max(b.1) + out),
                ));
            }
            let Some(knots) = first.reach_bank_top.get(&reach.id) else {
                continue;
            };
            let mut tops = vec![f64::INFINITY; knots.len()];
            let mut capped = false;
            for stand in near.values() {
                let dry = stand.height_m - ROAD_DRY_M + BANK_FREEBOARD_M;
                let Some((_, along)) = nearest_on(&reach.points, stand.at)
                    .filter(|(distance, _)| *distance <= half + stand.half_m)
                    .filter(|(_, along)| first.bank_top(&reach.id, *along) > Some(dry))
                else {
                    continue;
                };
                // the knots on either side of the place, so that the line between them does not stand over it; each gives
                // way no further than the limit under its own height
                let after = knots.partition_point(|&(at, _)| at < along);
                for knot in [after.saturating_sub(1), after] {
                    if let (Some(cap), Some(&(_, top))) = (tops.get_mut(knot), knots.get(knot)) {
                        *cap = cap.min(dry.max(top - reach_max_m));
                        capped = true;
                    }
                }
            }
            if capped {
                caps.reaches.insert(reach.id.clone(), tops);
            }
        }
        for plane in &planes.planes {
            let Some(&level) = first.lake_level.get(&plane.lake) else {
                continue;
            };
            let (lo, hi) = plane.map_box();
            for (_, stand) in within(lo, hi) {
                let dry = stand.height_m - ROAD_DRY_M;
                if dry < level && dry >= level - lake_max_m && plane.holds(stand.at) {
                    let cap = caps.lakes.entry(plane.lake.clone()).or_insert(dry);
                    *cap = cap.min(dry);
                }
            }
        }
        caps
    }

    /// Whether they ask for nothing: a floor alone lowers no water.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.reaches.is_empty() && self.lakes.is_empty()
    }
}
