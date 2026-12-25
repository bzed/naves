// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stones along the beds: a group every [`STONES_EVERY_M`] metres of a stream or creek, and boulders closer together
//! where a bed is too steep for a sheet of water ([`STEEP_STONES_EVERY_M`]).
//!
//! A group is one rigid model of several metres, so it lies on its ground, and one whose underside would show at some side is
//! let into the ground or left out ([`lie`]). **The game tilts the boulder groups to the slope itself** (their placement is
//! `slopelandcontact`), on top of what the world file says: a group tilted in the file stood at twice the slope, its upper
//! stones in the air (seen in the game, 2026-12-24). So a boulder group is written level, and only a slab, which the game
//! leaves as it is, is turned to the slope and tilted with it. The slabs of soil among the
//! models (`stones_*_bar`) lie on gentle soft ground only: on a slope one side of them stands in the air, and on rock and
//! snow they are brown patches.

use super::clamp::on_map;
use super::keep::Beside;
use super::keep::Keep;
use super::{Level, MAX_LAID, STONES_EVERY_M, Surfaces, line_at};
use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::objects::{GeneratedObject, ObjectId};
use crate::water::crossings::ReachSpan;
use crate::water::network::Reach;

/// How often a group of boulders is laid along a bed too steep for water, in metres.
pub const STEEP_STONES_EVERY_M: f64 = 4.0;

/// The steepest ground a slab of soil lies on, as a rise over run.
pub const SLAB_MAX_SLOPE: f64 = 0.15;

/// The steepest ground a group of boulders lies on, as a rise over run (50 degrees): on a wall they would stick out of it.
pub const BOULDERS_MAX_SLOPE: f64 = 1.2;

/// The slope under which a group stands level, turned as the seed says.
const LEVEL_MAX_SLOPE: f64 = 0.05;

/// How far to each side the ground is read for its slope, in metres.
const SLOPE_REACH_M: f64 = 2.0;

/// The size of a stone model, measured on the models of the game (`docs/formats/rail-water-objects.md`, section 6).
#[derive(Debug, Clone, Copy)]
struct Size {
    /// Half its extent across (x) and along (z), in metres.
    half: (f64, f64),
    /// How far the lowest of its stones reach under its middle at the least, in metres: by so much the ground may fall away
    /// under one side before its underside shows.
    foot_m: f64,
    /// How far the middle of its box, which the world file places, lies over the zero its author put on the ground, in
    /// metres.
    middle_m: f64,
    /// Whether it is a slab of soil with stones on it.
    slab: bool,
}

/// The size of the stone model `model` by its name.
fn size_of(model: &str) -> Size {
    if model.contains("_group_1") {
        Size {
            half: (1.94, 2.19),
            foot_m: 0.1,
            middle_m: 0.01,
            slab: false,
        }
    } else if model.contains("_group_2") {
        Size {
            half: (1.66, 1.8),
            foot_m: 0.4,
            middle_m: -0.05,
            slab: false,
        }
    } else if model.contains("_group_") {
        Size {
            half: (2.02, 2.4),
            foot_m: 0.4,
            middle_m: -0.35,
            slab: false,
        }
    } else {
        Size {
            half: (5.3, 4.11),
            foot_m: 0.15,
            middle_m: -0.1,
            slab: true,
        }
    }
}

/// The preset of the groups along a bed that carries water or is gentle enough to.
const ALONG: &str = "water-stones";

/// The preset of the boulders where a bed is too steep for water.
const STEEP: &str = "water-boulders";

/// Whether `id` is one of the stones of the water stage.
#[must_use]
pub fn is_stone(id: &ObjectId) -> bool {
    id.preset == ALONG || id.preset == STEEP
}

/// How a group lies on its ground.
#[derive(Debug, Clone, Copy)]
struct Lie {
    yaw: f64,
    level: Level,
}

/// How a group of `size` lies at `p` on `base`: turned by `turn`, or, a slab on a slope, with its length up or down the slope
/// and tilted by it; let into the ground by up to its foot where one side would show its underside. `None` where it does not
/// suit the ground.
fn lie(base: &Heightmap, p: Pt, size: Size, turn: f64, rocky: bool) -> Option<Lie> {
    let ground = |x: f64, y: f64| base.sample_game(x, y);
    let r = SLOPE_REACH_M;
    let (gx, gy) = (
        (ground(p.0 + r, p.1) - ground(p.0 - r, p.1)) / (2.0 * r),
        (ground(p.0, p.1 + r) - ground(p.0, p.1 - r)) / (2.0 * r),
    );
    let slope = gx.hypot(gy);
    let most = if size.slab {
        SLAB_MAX_SLOPE
    } else {
        BOULDERS_MAX_SLOPE
    };
    if !slope.is_finite() || slope > most || (size.slab && rocky) {
        return None;
    }
    let (yaw, tan) = if !size.slab || slope < LEVEL_MAX_SLOPE {
        (turn, 0.0)
    } else if turn < std::f64::consts::PI {
        (gx.atan2(gy), slope)
    } else {
        ((-gx).atan2(-gy), -slope)
    };
    let (sin, cos) = yaw.sin_cos();
    let middle = ground(p.0, p.1);
    // how far the group stands over the ground at its rim, at the worst place: it lies on the plane of the slope, a slab by
    // its own tilt and boulders by the game's
    let mut over = 0.0_f64;
    for (u, v) in [
        (-1.0, 0.0),
        (1.0, 0.0),
        (0.0, -1.0),
        (0.0, 1.0),
        (-0.8, -0.8),
        (0.8, -0.8),
        (-0.8, 0.8),
        (0.8, 0.8),
    ] {
        let (across, along) = (u * size.half.0, v * size.half.1);
        let (dx, dy) = (across * cos + along * sin, along * cos - across * sin);
        // the rim comes closer to the middle by the tilt
        let near = if slope > 0.0 {
            (dx * gx + dy * gy) * (1.0 - 1.0 / slope.hypot(1.0)) / (slope * slope)
        } else {
            0.0
        };
        let q = (p.0 + dx - gx * near, p.1 + dy - gy * near);
        let plane = middle + (q.0 - p.0) * gx + (q.1 - p.1) * gy;
        over = over.max(plane - ground(q.0, q.1));
    }
    let sink = (over - size.foot_m).max(0.0);
    (sink <= size.foot_m).then_some(Lie {
        yaw,
        level: Level {
            height: middle - sink + size.middle_m,
            pitch: tan.atan(),
            bank: 0.0,
        },
    })
}

/// A seeded number from the project's `seed` and a name: the same input gives the same number, in every build and on
/// every machine (FNV-1a, so that no hash map's order may leak into it).
fn seeded(seed: u64, name: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64 ^ seed;
    for byte in name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Whether the place `at` metres along a reach lies in one of the spans a crossing leaves out (ruling 11).
fn span_holds(spans: &[ReachSpan], at: f64) -> bool {
    spans.iter().any(|s| {
        let (start, end) = (s.from_m.min(s.to_m), s.from_m.max(s.to_m));
        start.is_finite() && end.is_finite() && at > start && at < end
    })
}

/// What the stones of a reach are laid from.
pub(super) struct Stones<'a> {
    pub(super) base: &'a Heightmap,
    /// The stone models of the catalog.
    pub(super) models: &'a [String],
    pub(super) seed: u64,
    pub(super) keep: &'a Keep<'a>,
    pub(super) beside: &'a Beside<'a>,
}

impl Stones<'_> {
    /// Lays the stones of `reach`, `total` metres long: a group every [`STONES_EVERY_M`] metres at a place across the bed
    /// that the seed and the reach's id pick (ruling 8), and boulders along the stretches `steep` (metres along the reach)
    /// that are too steep for water. None stands on a crossing of `spans`, on a road or beside one.
    pub(super) fn lay(
        &self,
        reach: &Reach,
        spans: &[ReachSpan],
        steep: &[(f64, f64)],
        beds: &[(f64, f64)],
        total: f64,
        out: &mut Surfaces,
    ) {
        if self.models.is_empty() || !(total.is_finite() && total > 0.0) {
            return;
        }
        let most = u32::try_from(MAX_LAID).unwrap_or(u32::MAX);
        let in_steep = |at: f64| steep.iter().any(|&(from, to)| at >= from && at <= to);
        // a streambed has stones of its own
        let in_bed = |at: f64| beds.iter().any(|&(from, to)| at >= from && at <= to);
        let mut slot = 0_u32;
        let mut at = STONES_EVERY_M / 2.0;
        while at < total && slot < most {
            if !span_holds(spans, at) && !in_steep(at) && !in_bed(at) {
                self.group(reach, ALONG, at, slot, false, out);
            }
            slot = slot.saturating_add(1);
            at += STONES_EVERY_M;
        }
        // where the water stops above a steep stretch and starts below it, and along it
        let mut slot = 0_u32;
        for &(from, to) in steep {
            let length = to - from;
            let count = (length / STEEP_STONES_EVERY_M).ceil().max(1.0);
            let mut k = 0.0_f64;
            while k <= count && slot < most {
                let at = from + length * k / count;
                if !span_holds(spans, at) {
                    self.group(reach, STEEP, at, slot, true, out);
                }
                slot = slot.saturating_add(1);
                k += 1.0;
            }
        }
    }

    /// Lays one group at `at` metres along `reach`, of the models that suit the place the one the seed picks.
    fn group(
        &self,
        reach: &Reach,
        preset: &str,
        at: f64,
        slot: u32,
        boulders: bool,
        out: &mut Surfaces,
    ) {
        let Some(p) = line_at(&reach.points, at) else {
            return;
        };
        let extent = f64::from(self.base.size.saturating_sub(1)) * f64::from(self.base.cell_m);
        if !on_map(p, extent) {
            return;
        }
        let pick = seeded(self.seed, &format!("{}:{at:.3}", reach.id));
        // the place across the bed, and the turn of the group
        let ahead = line_at(&reach.points, at + super::ACROSS_STEP_M).unwrap_or(p);
        let behind = line_at(&reach.points, (at - super::ACROSS_STEP_M).max(0.0)).unwrap_or(p);
        let (ax, ay) = (ahead.0 - behind.0, ahead.1 - behind.1);
        let along = ax.hypot(ay);
        let (dx, dy) = if along.is_finite() && along > 0.0 {
            (ax / along, ay / along)
        } else {
            (1.0, 0.0)
        };
        let bound = reach.channel.bed_m.abs().max(0.0) / 2.0;
        let fraction = f64::from(u32::try_from(pick % 1000).unwrap_or(0)) / 1000.0;
        let across = (fraction - 0.5) * 2.0 * bound;
        let place = (p.0 - dy * across, p.1 + dx * across);
        let turn = f64::from(u32::try_from(pick % 628).unwrap_or(0)) / 100.0;
        let bare = (self.beside.bare)(place);
        let mut suited: Vec<(&String, Lie)> = self
            .models
            .iter()
            .map(|model| (model, size_of(model)))
            .filter(|(_, size)| !(boulders && size.slab))
            .filter(|(_, size)| !self.keep.touches(place, size.half.0.hypot(size.half.1)))
            .filter_map(|(model, size)| Some((model, lie(self.base, place, size, turn, bare)?)))
            .collect();
        let count = u64::try_from(suited.len()).unwrap_or(1).max(1);
        let chosen = usize::try_from(pick % count).unwrap_or(0);
        let found = (chosen < suited.len()).then(|| suited.swap_remove(chosen));
        let Some((model, lie)) = found else {
            return;
        };
        out.counts.stones = out.counts.stones.saturating_add(1);
        out.counts.laid(model);
        let id = ObjectId {
            preset: preset.to_string(),
            feature: reach.id.clone(),
            slot,
        };
        out.levels.insert(id.clone(), lie.level);
        out.objects.push(GeneratedObject {
            id,
            model: model.clone(),
            x: place.0,
            y: place.1,
            yaw: lie.yaw,
            scale: 1.0,
        });
    }
}
