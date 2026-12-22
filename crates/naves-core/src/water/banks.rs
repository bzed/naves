// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ground at the ends of the spans the culverts take (water plan Task 7): the water sheet ends there, and where the
//! finished ground just inside the span lies lower than the water, the end would stand open in the air.

use std::collections::{BTreeMap, BTreeSet};

use rstar::primitives::{GeomWithData, Line};
use rstar::{AABB, RTree};

use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::profile::RoadStrip;
use crate::water::BANK_FREEBOARD_M;
use crate::water::crossings::{SpanKind, Spans};
use crate::water::levels::Levels;
use crate::water::network::{FlowNetwork, Reach};

/// How far inside a span, from its end, the water's end face is read, in metres.
pub(crate) const FACE_INSIDE_M: f64 = 0.25;

/// The spacing of the places read across a water sheet, in metres.
const ACROSS_STEP_M: f64 = 0.5;

/// The places across an end of the water of `reach`, `along` metres of it, of a sheet `half` metres to each side, read
/// [`FACE_INSIDE_M`] into the span that lies in direction `into` (1 downstream, -1 upstream).
pub(crate) fn face_places(reach: &Reach, along: f64, into: f64, half: f64) -> Vec<Pt> {
    let total = reach.length_m();
    let (Some(at), Some(next)) = (
        reach.at((along + into * FACE_INSIDE_M) / total),
        reach.at((along + into * (FACE_INSIDE_M + 0.5)) / total),
    ) else {
        return Vec::new();
    };
    let (dx, dy) = (next.0 - at.0, next.1 - at.1);
    let length = dx.hypot(dy);
    if !(length > 0.0 && half.is_finite() && half > 0.0) {
        return Vec::new();
    }
    let (nx, ny) = (-dy / length, dx / length);
    let mut places = Vec::new();
    let mut across = -half;
    while across <= half + 1e-9 {
        places.push((at.0 + nx * across, at.1 + ny * across));
        across += ACROSS_STEP_M;
    }
    places
}

/// Raises the ground of the culverts' spans, at their ends, to the top of the water's banks where it lies below the
/// water, but never the ground of a road: within half a road's width nothing is changed, and within one cell beyond it
/// the ground is not raised over the road. A vertex `held` marks keeps its height. Returns how many vertices it raised.
///
/// `surfaces` are the levels the pieces are laid at ([`crate::water::pieces::lowered_levels`] on the ground before this
/// raising): the pieces are given the same, so that the raised ground does not change the water it was raised to.
pub fn bank_span_ends(
    ground: &mut Heightmap,
    net: &FlowNetwork,
    surfaces: &Levels,
    spans: &Spans,
    roads: &[&[RoadStrip]],
    held: &[bool],
) -> usize {
    let _span = tracing::debug_span!("fn.water.bank_span_ends").entered();
    let cell = f64::from(ground.cell_m);
    let size = usize::try_from(ground.size).unwrap_or(0);
    if !(cell.is_finite() && cell > 0.0) || size < 2 {
        return 0;
    }
    let lines = road_lines(roads);
    let widest = lines.iter().map(|l| l.data.half).fold(0.0, f64::max);
    let tree = RTree::bulk_load(lines);
    let mut raises: BTreeMap<usize, f64> = BTreeMap::new();
    for reach in &net.reaches {
        let Some(out) = spans.get(&reach.id) else {
            continue;
        };
        let total = reach.length_m();
        let half = reach.channel.top_m() / 2.0;
        for span in out.iter().filter(|s| s.kind == SpanKind::LeftOut) {
            for (end, into) in [(span.from_m, 1.0), (span.to_m, -1.0)] {
                // a span that runs to the end of its reach goes on in the next one
                if !(end > 0.5 && end < total - 0.5) {
                    continue;
                }
                let (Some(top), Some(at)) =
                    (surfaces.bank_top(&reach.id, end), reach.at(end / total))
                else {
                    continue;
                };
                let surface = top - BANK_FREEBOARD_M;
                let ahead = reach.at((end + into * 1.0) / total).unwrap_or(at);
                let (ux, uy) = (ahead.0 - at.0, ahead.1 - at.1);
                let mut corners = BTreeSet::new();
                for p in face_places(reach, end, into, half) {
                    for (dc, dr) in [(0.0, 0.0), (cell, 0.0), (0.0, cell), (cell, cell)] {
                        let (x, y) = (
                            (p.0 / cell).floor() * cell + dc,
                            (p.1 / cell).floor() * cell + dr,
                        );
                        // the corners on the water's side of the end keep their bed
                        if (x - at.0) * ux + (y - at.1) * uy >= -1e-9 {
                            corners.extend(
                                vertex_at(ground, x, y).map(|v| (v, x.to_bits(), y.to_bits())),
                            );
                        }
                    }
                }
                for (vertex, x, y) in corners {
                    let p = (f64::from_bits(x), f64::from_bits(y));
                    if held.get(vertex).copied().unwrap_or(false) {
                        continue;
                    }
                    let Some(&height) = ground.h.get(vertex) else {
                        continue;
                    };
                    if f64::from(height) >= surface {
                        continue;
                    }
                    let Some(target) = below_roads(&tree, p, widest + cell, cell, top) else {
                        continue;
                    };
                    let raise = raises.entry(vertex).or_insert(target);
                    *raise = raise.max(target);
                }
            }
        }
    }
    let mut count = 0;
    for (vertex, target) in raises {
        if let Some(height) = ground.h.get_mut(vertex)
            && f64::from(*height) < target
        {
            #[expect(clippy::cast_possible_truncation, reason = "a height of the map")]
            let target = target as f32;
            *height = target;
            count += 1;
        }
    }
    count
}

/// One segment of a road: its half width and the heights at its two ends.
#[derive(Debug, Clone, Copy)]
struct Segment {
    half: f64,
    a: (f64, f64, f64),
    b: (f64, f64, f64),
}

fn road_lines(roads: &[&[RoadStrip]]) -> Vec<GeomWithData<Line<[f64; 2]>, Segment>> {
    let mut out = Vec::new();
    for strip in roads.iter().flat_map(|strips| strips.iter()) {
        for (k, pair) in strip.joints.windows(2).enumerate() {
            let &[a, b] = pair else {
                continue;
            };
            // the ground under a deck is no road
            if strip.bridge.get(k).copied().unwrap_or(false) {
                continue;
            }
            let data = Segment {
                half: strip.half_width,
                a,
                b,
            };
            out.push(GeomWithData::new(Line::new([a.0, a.1], [b.0, b.1]), data));
        }
    }
    out
}

/// The height a vertex at `p` may be raised to, `top` or less: `None` on a road, and the road's own height where it is
/// within one cell beside it.
fn below_roads(
    tree: &RTree<GeomWithData<Line<[f64; 2]>, Segment>>,
    p: Pt,
    reach_out: f64,
    cell: f64,
    top: f64,
) -> Option<f64> {
    let around = AABB::from_corners(
        [p.0 - reach_out, p.1 - reach_out],
        [p.0 + reach_out, p.1 + reach_out],
    );
    let mut target = top;
    for line in tree.locate_in_envelope_intersecting(around) {
        let Segment { half, a, b } = line.data;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length2 = dx * dx + dy * dy;
        let t = if length2 > 0.0 {
            (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let distance = (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy);
        if distance <= half {
            return None;
        }
        if distance <= half + cell {
            target = target.min(a.2 + t * (b.2 - a.2));
        }
    }
    Some(target)
}

/// The vertex of `ground` at the grid position `(x, y)`, if it is on the map.
fn vertex_at(ground: &Heightmap, x: f64, y: f64) -> Option<usize> {
    let cell = f64::from(ground.cell_m);
    let size = usize::try_from(ground.size).ok()?;
    let (col, row) = ((x / cell).round(), (y / cell).round());
    let on = |v: f64| v >= 0.0 && v < f64::from(ground.size);
    if !(on(col) && on(row)) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked to lie on the grid"
    )]
    let (col, row) = (col as usize, row as usize);
    row.checked_mul(size)?.checked_add(col)
}
