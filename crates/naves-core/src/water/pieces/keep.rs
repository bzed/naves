// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the objects of the water may not lie: on the roads, tracks and lots that are built.
//!
//! [`Carriageway`] is a place of one of them, [`Beside`] what the pieces stage is told of the map around the water, and
//! [`Keep`] the lookup it reads. A water piece may reach under a road's bank, where the ground hides it, but its sheet may
//! show at no place of a carriageway, but for the road of a ford; a stone may not even stand beside one.

use std::collections::{BTreeMap, BTreeSet};

use rstar::primitives::GeomWithData;
use rstar::{AABB, RTree};

use crate::catalog::BedGround;
use crate::conform::AreaPatch;
use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::profile::RoadStrip;
use crate::water::wet::{carriageway_level, steps};

/// How far apart the places of a carriageway are that a sheet of water is held off, in metres.
const PLACE_STEP_M: f64 = 1.0;

/// How far a sheet may stand over a carriageway, in metres: the rounding of the arithmetic.
pub(super) const ROAD_WET_TOL_M: f64 = 0.02;

/// How far a stone stays off the edge of a road, a track or a lot, in metres.
pub const STONES_OFF_ROAD_M: f64 = 1.0;

/// A place of a road, a track or a lot as it is built: a disc of its ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Carriageway {
    /// Its middle: on the centre line of a road or a track, or a vertex of the terrain in a lot.
    pub at: Pt,
    /// How far it reaches to either side, in metres.
    pub half_m: f64,
    /// The height it is built at, in metres.
    pub height_m: f64,
    /// Whether water may lie on it: the road in a ford.
    pub ford: bool,
}

/// What the pieces stage is told of the map around the water.
#[derive(Clone, Copy)]
pub struct Beside<'a> {
    /// The roads, tracks and lots: see [`carriageways`].
    pub roads: &'a [Carriageway],
    /// Whether the ground at a place is rock or snow, where the slabs of soil among the stone models do not suit.
    pub bare: &'a (dyn Fn(Pt) -> bool + Sync),
    /// The ground of the streambed that suits a place.
    pub bed: &'a (dyn Fn(Pt) -> BedGround + Sync),
}

impl Beside<'_> {
    /// Nothing beside the water, and no bare ground.
    pub const NOTHING: Beside<'static> = Beside {
        roads: &[],
        bare: &|_| false,
        bed: &|_| BedGround::Sand,
    };
}

/// The places of the `strips` that lie on the ground, a metre apart, and of the lots `areas`, vertex by vertex of `base`. A
/// bridge has none: the water goes through under it. `ford` says where a road is in the water on purpose.
#[must_use]
pub fn carriageways(
    strips: &[RoadStrip],
    areas: &[AreaPatch],
    base: &Heightmap,
    ford: &dyn Fn(Pt) -> bool,
) -> Vec<Carriageway> {
    let mut out = Vec::new();
    for strip in strips {
        for (segment, pair) in strip.joints.windows(2).enumerate() {
            let &[a, b] = pair else { continue };
            if strip.bridge.get(segment).copied().unwrap_or(false) {
                continue;
            }
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            out.extend(steps((a.0, a.1), (b.0, b.1)).1.map(|at| Carriageway {
                at,
                half_m: strip.half_width,
                height_m: a.2 + (b.2 - a.2) * (at.0 - a.0).hypot(at.1 - a.1) / length,
                ford: ford(at),
            }));
        }
    }
    for area in areas {
        out.extend(
            crate::conform::area_vertices(area, base)
                .into_iter()
                .map(|(at, _)| Carriageway {
                    at,
                    half_m: f64::from(base.cell_m) / 2.0,
                    height_m: base.sample_game(at.0, at.1),
                    ford: false,
                }),
        );
    }
    out.retain(|c| {
        c.at.0.is_finite() && c.at.1.is_finite() && c.half_m.is_finite() && c.height_m.is_finite()
    });
    out
}

/// A place a sheet may not show at, with the height of what it may not show over.
pub(super) type DryPlace = GeomWithData<[f64; 2], f64>;

/// The roads, tracks and lots of a map as a lookup by place.
pub(super) struct Keep<'a> {
    roads: &'a [Carriageway],
    tree: RTree<GeomWithData<[f64; 2], usize>>,
    widest: f64,
}

impl<'a> Keep<'a> {
    pub(super) fn of(roads: &'a [Carriageway]) -> Keep<'a> {
        Keep {
            roads,
            tree: RTree::bulk_load(
                roads
                    .iter()
                    .enumerate()
                    .map(|(index, road)| GeomWithData::new([road.at.0, road.at.1], index))
                    .collect(),
            ),
            widest: roads.iter().map(|road| road.half_m).fold(0.0, f64::max),
        }
    }

    /// The roads whose middle lies in the box from `lo` to `hi`, or so near it that they reach into it.
    fn within(&self, lo: Pt, hi: Pt) -> impl Iterator<Item = &'a Carriageway> + '_ {
        let out = self.widest;
        self.tree
            .locate_in_envelope(AABB::from_corners(
                [lo.0 - out, lo.1 - out],
                [hi.0 + out, hi.1 + out],
            ))
            .filter_map(|found| self.roads.get(found.data))
    }

    /// Whether something of `radius_m` metres at `p` stands on a road, a track or a lot, or nearer to one than
    /// [`STONES_OFF_ROAD_M`]. A ford is a road.
    pub(super) fn touches(&self, p: Pt, radius_m: f64) -> bool {
        let clear = radius_m + STONES_OFF_ROAD_M;
        self.within((p.0 - clear, p.1 - clear), (p.0 + clear, p.1 + clear))
            .any(|road| (road.at.0 - p.0).hypot(road.at.1 - p.1) < road.half_m + clear)
    }

    /// The places of the carriageways within `out` metres of the line `points` on a lattice of [`PLACE_STEP_M`], with their
    /// height ([`carriageway_level`]), where that lies under `highest`: over the others no water of the line can stand.
    pub(super) fn dry_places(
        &self,
        base: &Heightmap,
        points: impl Iterator<Item = Pt>,
        out: f64,
        highest: f64,
    ) -> RTree<DryPlace> {
        let mut cells: BTreeMap<(i64, i64), f64> = BTreeMap::new();
        let mut near: BTreeSet<usize> = BTreeSet::new();
        let reach = out + self.widest;
        if !self.roads.is_empty() {
            for p in points {
                near.extend(
                    self.tree
                        .locate_in_envelope(AABB::from_corners(
                            [p.0 - reach, p.1 - reach],
                            [p.0 + reach, p.1 + reach],
                        ))
                        .map(|found| found.data),
                );
            }
        }
        for road in near.iter().filter_map(|&index| self.roads.get(index)) {
            if road.ford {
                continue;
            }
            let half = road.half_m.clamp(0.0, 50.0);
            for col in lattice(road.at.0, half) {
                for row in lattice(road.at.1, half) {
                    let p = place(col, row);
                    if (p.0 - road.at.0).hypot(p.1 - road.at.1) <= half {
                        let level = carriageway_level(road.height_m, base.sample_game(p.0, p.1));
                        let lowest = cells.entry((col, row)).or_insert(level);
                        *lowest = lowest.min(level);
                    }
                }
            }
        }
        RTree::bulk_load(
            cells
                .into_iter()
                .filter(|(_, level)| *level < highest)
                .map(|((col, row), level)| {
                    let p = place(col, row);
                    GeomWithData::new([p.0, p.1], level)
                })
                .collect(),
        )
    }
}

/// The lattice numbers within `half` metres of the coordinate `v`.
fn lattice(v: f64, half: f64) -> std::ops::RangeInclusive<i64> {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a coordinate of a map in metres, clamped"
    )]
    let number = |v: f64| (v / PLACE_STEP_M).clamp(-1.0e9, 1.0e9) as i64;
    number((v - half).floor())..=number((v + half).ceil())
}

/// The place of the lattice numbers `col` and `row`.
fn place(col: i64, row: i64) -> Pt {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a lattice number of a map: far below 2^52"
    )]
    let at = |n: i64| n as f64 * PLACE_STEP_M;
    (at(col), at(row))
}
