// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mouths of the culverts: a concrete pipe where a small stream runs into the fill of a road or a track, or a river into
//! ground that closes it, and one where it comes out again.
//!
//! The terrain has no holes, so nothing runs under the road: the water ends at the fill. [`pipe_mouths`] reads the finished
//! ground along the stream from each end of a culvert's span, finds the place where the ground comes up through the water,
//! and lays a pipe there that sticks out of the fill with the water in its lower part and goes in until the fill covers it.
//! The pipe is as wide as the fill has room for, between [`MOUTH_MIN_M`] and [`MOUTH_MAX_M`]. A lower or a flatter fill gets
//! none, and so does a stream without water to see before the fill: its pieces may have been left out there.

use std::collections::BTreeMap;

use crate::catalog::Pipe;
use crate::corridor::{Pt, WaterClass};
use crate::culvert::{PIPE_PRESET, PlacedPipe, yaw_for};
use crate::objects::{ObjectId, PlacedObject};
use crate::rail::point_along;
use crate::water::beds::is_small;
use crate::water::crossings::{SpanKind, Spans};
use crate::water::levels::Levels;
use crate::water::network::{FlowNetwork, NodeRef, Reach};
use crate::water::pieces::RIVER_DRAWN_M;

/// The narrowest pipe that is laid, by its outer diameter in metres.
pub const MOUTH_MIN_M: f64 = 0.8;

/// The widest, in metres.
pub const MOUTH_MAX_M: f64 = 1.6;

/// The share of a pipe that stands in the water.
const IN_WATER: f64 = 0.3;

/// The ground over a pipe, in metres.
const COVER_M: f64 = 0.15;

/// How far out of the span of a culvert, and how far into it, the ground is read, in metres.
const SEEK_M: f64 = 14.0;

/// The step it is read in, in metres.
const STEP_M: f64 = 0.25;

/// How far the pipe sticks out over the place where the ground comes up through the water, in metres.
const OUT_M: f64 = 0.3;

/// The most pipes one behind the other at a mouth of a stream, and of a river: that runs against a flatter bank.
const PIPES_MAX: u32 = 2;
const RIVER_PIPES_MAX: u32 = 4;

/// The share of its width the second pipe of three or four has in the ground at least, at its middle: the row lies bare on the bank
/// otherwise.
const ROW_IN_GROUND: f64 = 0.75;

/// How far two mouths, or a mouth and a pipe that is laid already, are apart, in metres.
const APART_M: f64 = 3.0;

/// How far from the outer end of a pipe the water may begin, in metres.
const DRY_M: f64 = 3.0;

/// The step the width of a pipe is tried in, in metres.
const WIDTH_STEP_M: f64 = 0.1;

/// A stream or a river with the ones it comes from and runs on into: its line and the height of its water along it.
struct Way {
    points: Vec<Pt>,
    water: Vec<(f64, f64)>,
    /// Where the reach itself starts on it, and how long it is, in metres.
    from: f64,
    length: f64,
}

impl Way {
    /// `reach` with what it comes from and runs on into, `None` where it has no water level.
    fn of(
        reach: &Reach,
        before: Option<&Reach>,
        after: Option<&Reach>,
        levels: &Levels,
    ) -> Option<Way> {
        levels.reach_surface.get(&reach.id)?;
        let mut way = Way {
            points: Vec::new(),
            water: Vec::new(),
            from: 0.0,
            length: reach.length_m(),
        };
        // the pieces of a river lie under the level that was solved
        let under = if reach.class == WaterClass::River {
            RIVER_DRAWN_M
        } else {
            0.0
        };
        let mut met = 0.0;
        for part in [before, Some(reach), after].into_iter().flatten() {
            let Some(knots) = levels.reach_surface.get(&part.id) else {
                continue;
            };
            if part.id == reach.id {
                way.from = met;
            }
            way.points.extend(&part.points);
            way.water
                .extend(knots.iter().map(|&(at, z)| (met + at, z - under)));
            met += part.length_m();
        }
        met.is_finite().then_some(way)
    }

    fn water_at(&self, along: f64) -> Option<f64> {
        let k = self.water.partition_point(|&(at, _)| at < along);
        let after = self.water.get(k).or(self.water.last())?;
        let before = k
            .checked_sub(1)
            .and_then(|k| self.water.get(k))
            .unwrap_or(after);
        let run = after.0 - before.0;
        let share = if run > 0.0 {
            ((along - before.0) / run).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some(before.1 + (after.1 - before.1) * share)
    }

    fn end(&self) -> f64 {
        self.water.last().map_or(0.0, |&(at, _)| at)
    }
}

/// A pipe that fits at a mouth.
struct Mouth {
    /// The outer end of the pipe on the ground plan.
    at: Pt,
    /// Where the ground comes up through the water, in metres along the way.
    shore: f64,
    /// The unit heading into the fill.
    into: Pt,
    /// Its outer diameter, in metres.
    width: f64,
    /// The height of its lowest point.
    bottom: f64,
    /// How many lie one behind the other.
    count: u32,
}

/// The mouth of the culvert at `edge` metres along `way`, looked for against `inward` (1 where the culvert lies downstream
/// of it, -1 upstream) and no further into it than `room` metres. At most `pipes` lie one behind the other.
fn mouth(
    way: &Way,
    edge: f64,
    inward: f64,
    room: f64,
    (pipe, pipes): (&Pipe, u32),
    ground: &dyn Fn(Pt) -> f64,
) -> Option<Mouth> {
    let over = |along: f64| Some(ground(point_along(&way.points, along)) - way.water_at(along)?);
    // from inside the fill outwards: the first place where the ground lies under the water
    let mut out = -room.min(SEEK_M);
    let mut seen_fill = false;
    let shore = loop {
        let along = edge - inward * out;
        if out > SEEK_M || along < 0.0 || along > way.end() {
            return None;
        }
        let height = over(along).filter(|height| height.is_finite())?;
        if height > 0.0 {
            seen_fill = true;
        } else if seen_fill {
            break along;
        }
        out += STEP_M;
    };
    let water = way.water_at(shore)?;
    let at = point_along(&way.points, shore - inward * OUT_M);
    let deep = point_along(
        &way.points,
        (shore + inward * MOUTH_MAX_M * f64::from(pipes)).clamp(0.0, way.end()),
    );
    let (dx, dy) = (deep.0 - at.0, deep.1 - at.1);
    let length = dx.hypot(dy);
    if !(length.is_finite() && length > MOUTH_MIN_M) {
        return None;
    }
    let into = (dx / length, dy / length);
    let ratio = pipe.length / pipe.diameter;
    let covered = |from: f64, to: f64, top: f64| {
        let mut m = from;
        while m <= to {
            if ground((at.0 + into.0 * m, at.1 + into.1 * m))
                .total_cmp(&top)
                .is_lt()
            {
                return false;
            }
            m += STEP_M;
        }
        true
    };
    // a third and a fourth pipe lie bare on a flat bank: only where no two of any width do
    for counts in [1..=PIPES_MAX.min(pipes), PIPES_MAX + 1..=pipes] {
        let mut width = MOUTH_MAX_M.min(pipe.diameter);
        while width >= MOUTH_MIN_M - 1e-6 {
            let bottom = water - IN_WATER * width;
            let top = bottom + width + COVER_M;
            for count in counts.clone() {
                // the inner end lies in the fill, with half a pipe's width of it before that
                let inner = width * ratio * f64::from(count);
                let second = width * ratio * 1.5;
                let bare =
                    count > PIPES_MAX && !covered(second, second, bottom + ROW_IN_GROUND * width);
                if !bare && covered(inner - width / 2.0, inner, top) {
                    return Some(Mouth {
                        at,
                        shore,
                        into,
                        width,
                        bottom,
                        count,
                    });
                }
            }
            width -= WIDTH_STEP_M;
        }
    }
    None
}

/// Whether water is seen before the `mouth`, within [`DRY_M`] of it.
fn before_it(way: &Way, mouth: &Mouth, inward: f64, seen: &dyn Fn(Pt) -> bool) -> bool {
    std::iter::successors(Some(0.0), |out| Some(out + STEP_M))
        .take_while(|&out| out <= DRY_M)
        .any(|out| seen(point_along(&way.points, mouth.shore - inward * out)))
}

/// The pipes at the mouths of the culverts of the small streams of `net`: the spans of `spans` that a road or a track takes,
/// or OpenStreetMap draws in a culvert. The spans of a river are the places where the ground closes it
/// ([`crate::water::openings::closed_rivers`]). `ground` is the finished terrain, `seen` whether water is seen at a place, and `laid`
/// where pipes lie already. The order is that of the reaches, and along each that of its spans.
#[must_use]
pub fn pipe_mouths(
    net: &FlowNetwork,
    levels: &Levels,
    spans: &Spans,
    pipe: &Pipe,
    ground: &dyn Fn(Pt) -> f64,
    seen: &dyn Fn(Pt) -> bool,
    laid: &[Pt],
) -> Vec<PlacedPipe> {
    let _span = tracing::debug_span!("fn.water.pipe_mouths").entered();
    let sound = |v: f64| v.is_finite() && v > 0.0;
    if !(sound(pipe.length) && sound(pipe.diameter) && pipe.bottom.is_finite()) {
        return Vec::new();
    }
    let by_id: BTreeMap<&str, &Reach> = net.reaches.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut into: BTreeMap<(&str, WaterClass), &Reach> = BTreeMap::new();
    for reach in &net.reaches {
        if let Some(NodeRef::Reach(below, _)) = &reach.downstream {
            into.entry((below.as_str(), reach.class)).or_insert(reach);
        }
    }
    let mut taken: Vec<Pt> = laid.to_vec();
    let mut out = Vec::new();
    for reach in net
        .reaches
        .iter()
        .filter(|r| r.class == WaterClass::River || (r.class == WaterClass::Stream && is_small(r)))
    {
        let Some(spans) = spans.get(&reach.id) else {
            continue;
        };
        let after = match &reach.downstream {
            Some(NodeRef::Reach(below, _)) => by_id.get(below.as_str()).copied(),
            _ => None,
        };
        let before = into
            .get(&(reach.id.as_str(), reach.class))
            .copied()
            .filter(|b| b.id != reach.id);
        let Some(way) = Way::of(reach, before, after, levels) else {
            continue;
        };
        let pipes = if reach.class == WaterClass::River {
            RIVER_PIPES_MAX
        } else {
            PIPES_MAX
        };
        let mut slot = 0_u32;
        for span in spans.iter().filter(|span| span.kind == SpanKind::LeftOut) {
            let (from, to) = (span.from_m.max(0.0), span.to_m.min(way.length));
            if !(from.is_finite() && to.is_finite() && to > from) {
                continue;
            }
            let room = (to - from) / 2.0;
            for (edge, inward) in [(from, 1.0), (to, -1.0)] {
                let Some(mouth) = mouth(&way, way.from + edge, inward, room, (pipe, pipes), ground)
                else {
                    continue;
                };
                let near = |p: &Pt| (p.0 - mouth.at.0).hypot(p.1 - mouth.at.1) < APART_M;
                if taken.iter().any(near) {
                    continue;
                }
                if !before_it(&way, &mouth, inward, seen) {
                    continue;
                }
                taken.push(mouth.at);
                let scale = mouth.width / pipe.diameter;
                for k in 0..mouth.count {
                    let middle = pipe.length * scale * (f64::from(k) + 0.5);
                    out.push(PlacedPipe {
                        object: PlacedObject {
                            id: Some(ObjectId {
                                feature: format!("mouth/{}", reach.id),
                                preset: PIPE_PRESET.to_string(),
                                slot,
                            }),
                            model: pipe.model.clone(),
                            x: mouth.at.0 + mouth.into.0 * middle,
                            y: mouth.at.1 + mouth.into.1 * middle,
                            yaw: yaw_for(pipe, mouth.into),
                            scale,
                        },
                        height: mouth.bottom - pipe.bottom * scale,
                        pitch: 0.0,
                        roll: 0.0,
                    });
                    slot = slot.saturating_add(1);
                }
            }
        }
    }
    out
}
