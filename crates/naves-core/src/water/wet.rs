// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What of the water a map shows, measured on what was built: the sheets of water that are laid (the pieces of the reaches
//! and the planes of the lakes) against the finished ground, as the game reads both.
//!
//! [`wet_runs`] is the measure of `road_in_water`: the stretches of a road whose carriageway lies under a sheet. It says
//! nothing about the heights a road or a bed was designed at, so a road that was meant to stand higher and is dry is no
//! finding, and one that a lake's plane covers is. [`wet_lots`] is the same for the ground of a lot, and [`hidden_runs`] the
//! other way round: where a river or a stream shows no water at all because the ground covers its sheet.
//!
//! No input makes it panic: a number that is none meets no sheet, and the work is bounded by the length of the lines, the
//! area of the lots and the sheets that are there.

use rstar::RTree;
use rstar::primitives::{GeomWithData, Rectangle};

use crate::corridor::{Pt, WaterClass};
use crate::lot::LotSurface;
use crate::profile::RoadStrip;
use crate::water::beds::figures;
use crate::water::crossings::{SpanKind, Spans};
use crate::water::network::FlowNetwork;
use crate::water::stands::SAME_PLACE_M;

/// How deep the water must stand over a road or a lot before it counts, in metres: less is the noise of a water sheet laid
/// flat over a terrain grid.
pub const WET_MIN_M: f64 = 0.05;

/// The part of a road's half width that is looked at: a strip of water along the very edge of the carriageway, where the
/// shoulder begins, is no road under water.
pub const WET_WIDTH_SHARE: f64 = 0.85;

/// How deep the water must stand over the outer edge of a road, past [`WET_WIDTH_SHARE`] of its width, before it counts, in
/// metres: so deep it is no puddle on the shoulder but the water's edge.
pub const WET_EDGE_MIN_M: f64 = 0.3;

/// How much of a lot must lie under water before it counts, in square metres.
pub const WET_LOT_MIN_M2: f64 = 4.0;

/// How far apart the places are that are read along a line and in a lot, in metres.
const STEP_M: f64 = 1.0;

/// How far apart the places are that are read across a channel, in metres.
const ACROSS_M: f64 = 0.5;

/// How far a sheet must stand over the ground to be seen, in metres.
pub(crate) const SEEN_M: f64 = 0.02;

/// The most places read along one segment of a line or one side of a lot, so that a line of no sense buys no unbounded work.
const STEPS_MAX: f64 = 100_000.0;

/// One sheet of water as it is laid: a rectangle of the map, tilted along its length.
#[derive(Debug, Clone, PartialEq)]
pub struct WaterSheet {
    /// The reach or the lake it belongs to.
    pub water: String,
    /// Its middle, in map metres.
    pub centre: Pt,
    /// The unit vector along its length.
    pub along: Pt,
    /// Half its length, in metres.
    pub half_length_m: f64,
    /// Half its width, in metres.
    pub half_width_m: f64,
    /// The height of its surface in the middle, in metres.
    pub surface_m: f64,
    /// How much the surface rises for every metre along its length.
    pub slope: f64,
    /// How much it rises for every metre to the right of that.
    pub bank: f64,
}

impl WaterSheet {
    /// The height of its surface at `p`, or `None` where it does not reach.
    #[must_use]
    pub fn surface_at(&self, p: Pt) -> Option<f64> {
        let (rx, ry) = (p.0 - self.centre.0, p.1 - self.centre.1);
        let along = rx * self.along.0 + ry * self.along.1;
        let across = ry * self.along.0 - rx * self.along.1;
        (along.abs() <= self.half_length_m && across.abs() <= self.half_width_m)
            .then_some(self.surface_m + along * self.slope - across * self.bank)
            .filter(|surface| surface.is_finite())
    }
}

/// The box around a sheet, with its index.
type SheetBox = GeomWithData<Rectangle<[f64; 2]>, usize>;

/// The sheets of a map as a lookup by place.
pub struct Sheets<'a> {
    sheets: &'a [WaterSheet],
    tree: RTree<SheetBox>,
}

impl<'a> Sheets<'a> {
    /// The lookup of `sheets`.
    #[must_use]
    pub fn of(sheets: &'a [WaterSheet]) -> Sheets<'a> {
        let boxes = sheets
            .iter()
            .enumerate()
            .filter_map(|(index, sheet)| {
                let out = sheet.half_length_m.hypot(sheet.half_width_m);
                let (x, y) = sheet.centre;
                [x, y, out].iter().all(|v| v.is_finite()).then(|| {
                    GeomWithData::new(
                        Rectangle::from_corners([x - out, y - out], [x + out, y + out]),
                        index,
                    )
                })
            })
            .collect();
        Sheets {
            sheets,
            tree: RTree::bulk_load(boxes),
        }
    }

    /// The highest water at `p` and what it belongs to, or `None` where there is none. Of two sheets as high as each other
    /// the first of the list is given.
    #[must_use]
    pub fn at(&self, p: Pt) -> Option<(f64, &'a str)> {
        if !(p.0.is_finite() && p.1.is_finite()) {
            return None;
        }
        self.tree
            .locate_all_at_point([p.0, p.1])
            .filter_map(|found| {
                let sheet = self.sheets.get(found.data)?;
                Some((sheet.surface_at(p)?, found.data))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .and_then(|(surface, index)| Some((surface, self.sheets.get(index)?.water.as_str())))
    }

    /// The highest water at `p` that does not belong to `own`.
    pub(crate) fn beside(&self, p: Pt, own: &str) -> Option<f64> {
        self.tree
            .locate_all_at_point([p.0, p.1])
            .filter_map(|found| self.sheets.get(found.data))
            .filter(|sheet| sheet.water != own)
            .filter_map(|sheet| sheet.surface_at(p))
            .max_by(f64::total_cmp)
    }

    /// The highest water at `p` of any sheet but the one at place `own` of the list.
    pub(crate) fn other_than(&self, p: Pt, own: usize) -> Option<f64> {
        self.tree
            .locate_all_at_point([p.0, p.1])
            .filter(|found| found.data != own)
            .filter_map(|found| self.sheets.get(found.data)?.surface_at(p))
            .max_by(f64::total_cmp)
    }

    /// How deep the water stands over `ground` at `p`, and what it belongs to; negative where the ground covers it.
    fn depth(&self, p: Pt, ground: &dyn Fn(Pt) -> f64) -> Option<(f64, &'a str)> {
        let (surface, water) = self.at(p)?;
        let depth = surface - ground(p);
        depth.is_finite().then_some((depth, water))
    }
}

/// A stretch of a road or a track that lies under water.
#[derive(Debug, Clone, PartialEq)]
pub struct WetRun {
    /// The strip, by its place in the list.
    pub strip: usize,
    /// The segment of the strip with the deepest place.
    pub segment: usize,
    /// The deepest place, on the centre line.
    pub at: Pt,
    /// How long it is, in metres.
    pub length_m: f64,
    /// How deep the water is at the deepest place of the carriageway, in metres.
    pub depth_m: f64,
    /// The reach or the lake whose water it is.
    pub water: String,
}

/// The places along the segment from `a` to `b`, the middles of steps of at most [`STEP_M`], with the length of a step.
/// Pieces are whole metres long, so the last digit of a length must not add a step ([`SAME_PLACE_M`]).
pub(super) fn steps(a: Pt, b: Pt) -> (f64, impl Iterator<Item = Pt>) {
    let length = (b.0 - a.0).hypot(b.1 - a.1);
    let count = if length.is_finite() && length > 0.0 {
        ((length - SAME_PLACE_M) / STEP_M)
            .ceil()
            .clamp(1.0, STEPS_MAX)
    } else {
        0.0
    };
    let share = move |k: f64| (k + 0.5) / count;
    let places = std::iter::successors(Some(0.0_f64), |k| Some(k + 1.0))
        .take_while(move |k| *k < count)
        .map(move |k| {
            let t = share(k);
            (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
        });
    (length / count.max(1.0), places)
}

/// How far a road stands over the ground at a place where it is carried over it, in metres: its last piece before a bridge,
/// which reaches over the bed.
const CARRIED_M: f64 = 1.0;

/// What water must stand over to lie on a road built at `road` where the finished ground is at `ground`: the ground, but the
/// road itself where it is carried over the ground, as the water goes through under it there.
pub(super) fn carriageway_level(road: f64, ground: f64) -> f64 {
    if road - ground > CARRIED_M {
        road
    } else {
        ground
    }
}

/// The stretches of `strips` whose carriageway lies more than [`WET_MIN_M`] under water: `ground` is the finished ground as
/// the game reads it, and the carriageway is read over [`WET_WIDTH_SHARE`] of its width, its outer edge from
/// [`WET_EDGE_MIN_M`] on. A bridge is no ground, a road that is carried more than a metre over the ground is wet where the
/// water stands over the road, and
/// `spared` says where a road is in the water on purpose, with the depth it is given there.
#[must_use]
pub fn wet_runs(
    strips: &[RoadStrip],
    sheets: &Sheets<'_>,
    ground: &dyn Fn(Pt) -> f64,
    spared: &dyn Fn(Pt) -> f64,
) -> Vec<WetRun> {
    let mut out = Vec::new();
    for (index, strip) in strips.iter().enumerate() {
        let mut run: Option<WetRun> = None;
        for (segment, pair) in strip.joints.windows(2).enumerate() {
            let &[a, b] = pair else { continue };
            if strip.bridge.get(segment).copied().unwrap_or(false) {
                out.extend(run.take());
                continue;
            }
            let (step, places) = steps((a.0, a.1), (b.0, b.1));
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            let normal = (-(b.1 - a.1) / length, (b.0 - a.0) / length);
            for p in places {
                let road = a.2 + (b.2 - a.2) * (p.0 - a.0).hypot(p.1 - a.1) / length;
                let level = |q: Pt| carriageway_level(road, ground(q));
                let inner = [-1.0, -0.5, 0.0, 0.5, 1.0]
                    .map(|share: f64| (share * WET_WIDTH_SHARE, WET_MIN_M));
                let deepest = inner
                    .into_iter()
                    .chain([(-1.0, WET_EDGE_MIN_M), (1.0, WET_EDGE_MIN_M)])
                    .filter_map(|(share, least)| {
                        let across = share * strip.half_width;
                        let q = (p.0 + normal.0 * across, p.1 + normal.1 * across);
                        let (depth, water) = sheets.depth(q, &level)?;
                        (depth > least.max(spared(q))).then_some((depth, water))
                    })
                    .max_by(|x, y| x.0.total_cmp(&y.0));
                let Some((depth, water)) = deepest else {
                    out.extend(run.take());
                    continue;
                };
                let run = run.get_or_insert_with(|| WetRun {
                    strip: index,
                    segment,
                    at: p,
                    length_m: 0.0,
                    depth_m: 0.0,
                    water: String::new(),
                });
                run.length_m += step;
                if depth > run.depth_m {
                    run.depth_m = depth;
                    run.at = p;
                    run.segment = segment;
                    run.water.clear();
                    run.water.push_str(water);
                }
            }
        }
        out.extend(run.take());
    }
    out
}

/// A lot part of whose ground lies under water.
#[derive(Debug, Clone, PartialEq)]
pub struct WetLot {
    /// The lots of the surface, by its place in the list.
    pub surface: usize,
    /// The deepest place.
    pub at: Pt,
    /// How much of it lies under water, in square metres.
    pub area_m2: f64,
    /// How deep the water is at the deepest place, in metres.
    pub depth_m: f64,
    /// The reach or the lake whose water it is.
    pub water: String,
}

/// The lots of `surfaces` with more than [`WET_LOT_MIN_M2`] of their ground more than [`WET_MIN_M`] under water, one entry
/// for each surface.
#[must_use]
pub fn wet_lots(
    surfaces: &[LotSurface],
    sheets: &Sheets<'_>,
    ground: &dyn Fn(Pt) -> f64,
) -> Vec<WetLot> {
    let mut out = Vec::new();
    for (index, surface) in surfaces.iter().enumerate() {
        let mut found: Option<WetLot> = None;
        let (mut lo, mut hi) = (
            (f64::INFINITY, f64::INFINITY),
            (f64::NEG_INFINITY, f64::NEG_INFINITY),
        );
        for &(x, y) in surface.polygons.iter().flat_map(|(outer, _)| outer) {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        let (step_y, rows) = steps((0.0, lo.1), (0.0, hi.1));
        for (_, y) in rows {
            let (step_x, columns) = steps((lo.0, y), (hi.0, y));
            for p in columns {
                let Some((depth, water)) = sheets.depth(p, ground).filter(|d| d.0 > WET_MIN_M)
                else {
                    continue;
                };
                if !surface.contains(p) {
                    continue;
                }
                let lot = found.get_or_insert_with(|| WetLot {
                    surface: index,
                    at: p,
                    area_m2: 0.0,
                    depth_m: 0.0,
                    water: String::new(),
                });
                lot.area_m2 += step_x * step_y;
                if depth > lot.depth_m {
                    lot.depth_m = depth;
                    lot.at = p;
                    lot.water.clear();
                    lot.water.push_str(water);
                }
            }
        }
        out.extend(found.filter(|lot| lot.area_m2 >= WET_LOT_MIN_M2));
    }
    out
}

/// A stretch of a river or a stream that shows no water over its whole width.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct HiddenRun {
    /// The reach.
    pub water: String,
    /// Whether it is a river (else a stream).
    pub river: bool,
    /// Its middle, in map metres.
    pub x: f64,
    /// Its middle, in map metres.
    pub y: f64,
    /// How long it is, in metres.
    pub length_m: f64,
}

/// The stretches of the rivers and streams of `net` on the map of `extent` metres where no water can be seen at any place
/// across the channel, up to the top of its banks: the finished `ground` covers the sheets, or none is laid. What a crossing
/// takes (`spans`) and what lies in a pipe is none.
#[must_use]
pub fn hidden_runs(
    net: &FlowNetwork,
    spans: &Spans,
    sheets: &Sheets<'_>,
    extent: f64,
    ground: &dyn Fn(Pt) -> f64,
) -> Vec<HiddenRun> {
    let mut out = Vec::new();
    for reach in net
        .reaches
        .iter()
        .filter(|reach| !matches!(reach.class, WaterClass::Creek))
    {
        let taken = spans.get(&reach.id).map_or(&[][..], Vec::as_slice);
        let (bed_m, depth_m, slope) = figures(reach.channel);
        let half = bed_m / 2.0 + depth_m / slope;
        // the places of the run being walked, with the metres of each
        let mut run: Vec<(Pt, f64)> = Vec::new();
        let mut end = |run: &mut Vec<(Pt, f64)>| {
            if let Some(&(middle, _)) = run.get(run.len() / 2) {
                out.push(HiddenRun {
                    water: reach.id.clone(),
                    river: matches!(reach.class, WaterClass::River),
                    x: middle.0,
                    y: middle.1,
                    length_m: run.iter().map(|(_, metres)| metres).sum(),
                });
            }
            run.clear();
        };
        let mut walked = 0.0_f64;
        for pair in reach.points.windows(2) {
            let &[a, b] = pair else { continue };
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            let (step, places) = steps(a, b);
            let normal = (-(b.1 - a.1) / length, (b.0 - a.0) / length);
            for p in places {
                let along = walked + step / 2.0;
                walked += step;
                let shown = |p: Pt| {
                    let (_, across) = steps((-half, 0.0), (half, 0.0));
                    across
                        .flat_map(|(x, _)| [x - ACROSS_M / 2.0, x + ACROSS_M / 2.0])
                        .any(|across| {
                            let q = (p.0 + normal.0 * across, p.1 + normal.1 * across);
                            sheets
                                .depth(q, ground)
                                .is_some_and(|(depth, _)| depth > SEEN_M)
                        })
                };
                let off = p.0 < 0.0 || p.1 < 0.0 || p.0 > extent || p.1 > extent;
                let piped = taken
                    .iter()
                    .any(|s| s.kind == SpanKind::LeftOut && along >= s.from_m && along <= s.to_m)
                    || reach.in_culvert(along);
                if off || piped || shown(p) {
                    end(&mut run);
                } else {
                    run.push((p, step));
                }
            }
        }
        end(&mut run);
    }
    out
}
