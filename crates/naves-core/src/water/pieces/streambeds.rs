// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The streambed pieces of a small stream: a slab 14 m wide with stones along its middle and a sheet of shallow water over
//! it. Only the middle is to be seen; the sides, the ends and the corners lie in the banks of the V the stream is dug as
//! ([`crate::water::beds::is_small`]).
//!
//! The figures are those of the game's own map (`docs/formats/rail-water-objects.md`, section 9.7).

use super::OVERLAP_MIN_M;
use super::reaches::{Cand, Ctx, Run, TURN_MAX, chord_of, on_a_road, turns_at};
use crate::catalog::BedGround;
use crate::corridor::Pt;
use crate::water::crossings::SpanKind;

/// How far the middle of a streambed's box, which the world file places, lies under its water, in metres at scale 1.
pub(super) const BED_ORIGIN_BELOW_M: f64 = 0.34;

/// How far the flat top of the slab lies under its water, in metres at scale 1.
const SLAB_BELOW_M: f64 = 0.14;

/// How far the slab and its water bend down towards either end, and over how many metres, at scale 1.
pub(super) const SKIRT_M: f64 = 2.0;
pub(super) const SKIRT_DROP_M: f64 = 0.6;

/// The scales a streambed is laid at: Chernarus uses 0.51 to 1.55, nine in ten of them between 0.76 and 1.26.
pub(super) const BED_MIN_SCALE: f64 = 0.55;
pub(super) const BED_MAX_SCALE: f64 = 1.2;

/// How far from the line the stones of a piece lie, in metres: what has to meet at a bend.
const VISIBLE_HALF_M: f64 = 2.0;

/// The steepest a streambed is tilted, in degrees: a bed that falls faster is a wall, and the water goes on at its foot.
/// At 60 degrees the rough bed of a slope of about that much was left bare in patches.
pub(super) const BED_MAX_PITCH_DEG: f64 = 66.0;

/// The pitches, as rise over run, between which a bed starts to lean with ground that falls sideways, and leans all the way:
/// the water of a gentle stream is level across.
const LEAN_FROM: f64 = 0.18;
const LEAN_FULL: f64 = 0.45;

/// The most a bed leans sideways, as rise over run.
const LEAN_MAX: f64 = 0.6;

/// How far to each side the ground is read for that, in metres.
const LEAN_REACH_M: f64 = 2.5;

/// How far an edge of the slab or of its water may stand over the ground, in metres.
pub(super) const EDGE_OVER_M: f64 = 0.05;

/// What a metre of an edge over the ground past [`EDGE_OVER_M`] costs, in objects.
const PENALTY_EDGE_SHOWN: f64 = 60.0;

/// How far an end of the slab may stand over the ground under it, in metres: past a step the ground falls away from under
/// it, at the mouth of a culvert or a wall, and the water ends before it instead of on a slab in the air.
const END_IN_AIR_M: f64 = 1.5;

/// The same for a plain sheet, whose bare water shows as a pane.
const SHEET_IN_AIR_M: f64 = 0.5;

/// The same as [`PENALTY_EDGE_SHOWN`] for a plain sheet of water that lies in a small stream because no streambed can.
const PENALTY_SHEET_SHOWN: f64 = 15.0;

/// How much further than a piece its water is kept from a road, in metres to the side and up: a road is read at places.
pub(super) const ROAD_BESIDE_M: f64 = 0.5;
pub(super) const ROAD_UNDER_M: f64 = 0.1;

/// What a metre of ground over the slab on the line costs per metre of length, in objects: the water is to be seen.
const PENALTY_BURIED: f64 = 40.0;

/// How far the water may lie over and under the profile, in metres, and what a metre more costs per metre of length, in objects.
const OVER_M: f64 = 0.1;
const UNDER_M: f64 = 0.3;
const PENALTY_OFF_PROFILE: f64 = 60.0;

/// How far the line may lie from the middle of a piece, in metres, and what a metre more costs per metre of length.
const SIDEWAYS_M: f64 = 1.0;
const PENALTY_SIDEWAYS: f64 = 10.0;

/// What a metre past the end of a run where the water does not go on costs, in objects.
const PENALTY_OVERSHOOT: f64 = 10.0;

/// The ground of the beds of a block of a reach, and how long a block is, in metres.
pub(super) const GROUND_BLOCK_M: f64 = 96.0;

/// How much the ground at `at` rises for every metre to the right of `dir`, as far as a bed of the pitch `tan` leans with it.
fn lean(run: &Run<'_>, at: Pt, dir: Pt, tan: f64) -> f64 {
    let share = ((tan.abs() - LEAN_FROM) / (LEAN_FULL - LEAN_FROM)).clamp(0.0, 1.0);
    if share <= 0.0 {
        return 0.0;
    }
    let (rx, ry) = (dir.1, -dir.0);
    let mut rise = 0.0;
    for along in [-2.0, 0.0, 2.0] {
        let p = (at.0 + dir.0 * along, at.1 + dir.1 * along);
        let g = |side: f64| run.base.sample_game(p.0 + rx * side, p.1 + ry * side);
        rise += (g(LEAN_REACH_M) - g(-LEAN_REACH_M)) / (2.0 * LEAN_REACH_M) / 3.0;
    }
    if rise.is_finite() {
        rise.clamp(-LEAN_MAX, LEAN_MAX) * share
    } else {
        0.0
    }
}

/// The pieces of the streambed model `model` from node `from` of `run`: every span its scale can cover.
pub(super) fn candidates(
    run: &Run<'_>,
    ctx: &Ctx<'_>,
    from: usize,
    model: usize,
    out: &mut Vec<Cand>,
) {
    let Some(piece) = ctx.models.get(model) else {
        return;
    };
    let limit_tan = BED_MAX_PITCH_DEG.to_radians().tan();
    let longest = piece.length_m * BED_MAX_SCALE;
    let start = run.at(from);
    for to in from + 1..run.len() {
        let end = run.at(to);
        let (chord, d, dir) = chord_of(start.pos, end.pos);
        let tan = (end.prof - start.prof) / d;
        if d > longest || end.arc - start.arc > 2.0 * longest {
            break;
        }
        if tan.abs() > limit_tan {
            continue;
        }
        let cos = tan.atan().cos();
        let (turn_start, turn_end) = turns_at(run, (from, to), dir);
        let turn = turn_start.max(turn_end).min(TURN_MAX);
        let overlap = OVERLAP_MIN_M.max(VISIBLE_HALF_M * (turn / 2.0).tan());
        let scale = (d + 2.0 * overlap) / (piece.length_m * cos);
        if !(BED_MIN_SCALE..=BED_MAX_SCALE).contains(&scale) {
            continue;
        }
        // the road of a ford lies in the water, and the stones of a bed would lie on the road
        if run
            .fords
            .iter()
            .any(|&(a, b)| end.arc + overlap > a - 1.0 && start.arc - overlap < b + 1.0)
        {
            continue;
        }
        let half = piece.width_m * scale / 2.0;
        let middle = chord.middle(0.0);
        let laid = Bed {
            middle,
            dir,
            flat: piece.length_m * scale * cos / 2.0,
            skirt: SKIRT_M * scale * cos,
            half,
            mid: f64::midpoint(start.prof, end.prof),
            tan,
            bank: lean(run, middle, dir, tan),
            scale,
        };
        if on_a_road(
            &run.dry,
            (middle, dir),
            (laid.flat + ROAD_BESIDE_M, half + ROAD_BESIDE_M),
            (laid.mid + ROAD_UNDER_M, tan, laid.bank),
        ) {
            continue;
        }
        if laid.ends_in_the_air(run, END_IN_AIR_M) {
            continue;
        }
        out.push(Cand {
            from,
            to,
            model,
            scale,
            up: start.prof,
            down: end.prof,
            half,
            bank: laid.bank,
            aside: 0.0,
            cost: laid.cost(run, (from, to), (d, overlap)),
        });
    }
}

/// What the sheet `found` costs in a small stream for its edges that show and for its middle that lies in the ground;
/// no end to it where the sheet ends in the air.
pub(super) fn sheet_shown(run: &Run<'_>, ctx: &Ctx<'_>, found: &Cand) -> f64 {
    let Some(piece) = ctx.models.get(found.model) else {
        return 0.0;
    };
    let (chord, d, dir) = chord_of(run.at(found.from).pos, run.at(found.to).pos);
    let tan = (found.down - found.up) / d;
    let sheet = Bed {
        middle: chord.middle(0.0),
        dir,
        flat: piece.length_m * found.scale * tan.atan().cos() / 2.0,
        skirt: 0.0,
        half: piece.width_m * found.scale / 2.0,
        mid: f64::midpoint(found.up, found.down),
        tan,
        bank: 0.0,
        scale: found.scale,
    };
    if sheet.ends_in_the_air(run, SHEET_IN_AIR_M) {
        return f64::INFINITY;
    }
    let buried: f64 = (found.from..=found.to)
        .map(|k| {
            let node = run.at(k);
            let along =
                (node.pos.0 - sheet.middle.0) * dir.0 + (node.pos.1 - sheet.middle.1) * dir.1;
            let ground = run.base.sample_game(node.pos.0, node.pos.1);
            (ground - sheet.mid - tan * along).max(0.0)
        })
        .sum();
    PENALTY_SHEET_SHOWN * sheet.shown(run) + PENALTY_BURIED * buried * run.step
}

/// A streambed as it would lie.
struct Bed {
    middle: Pt,
    dir: Pt,
    /// Half the length of its flat part and the length of the part at each end that bends down, on the map.
    flat: f64,
    skirt: f64,
    /// Half its width.
    half: f64,
    /// Its water at the middle, its slope along and its rise to the right.
    mid: f64,
    tan: f64,
    bank: f64,
    scale: f64,
}

impl Bed {
    /// What it costs over the nodes `from` to `to`, `d` metres apart.
    fn cost(&self, run: &Run<'_>, (from, to): (usize, usize), (d, overlap): (f64, f64)) -> f64 {
        let mut cost = 1.0 + PENALTY_EDGE_SHOWN * self.shown(run);
        for k in from..=to {
            let node = run.at(k);
            let (px, py) = (node.pos.0 - self.middle.0, node.pos.1 - self.middle.1);
            let along = px * self.dir.0 + py * self.dir.1;
            let right = px * self.dir.1 - py * self.dir.0;
            let water = self.mid + self.tan * along;
            let off = (water - node.prof - OVER_M).max(node.prof - water - UNDER_M);
            let here = water + self.bank * right - SLAB_BELOW_M * self.scale;
            let buried = run.base.sample_game(node.pos.0, node.pos.1) - here;
            cost += run.step
                * (PENALTY_OFF_PROFILE * off.max(0.0)
                    + PENALTY_SIDEWAYS * (right.abs() - SIDEWAYS_M).max(0.0)
                    + PENALTY_BURIED * buried.max(0.0));
        }
        // over a run's own end only as far as an overlap reaches
        let out = (self.flat - d / 2.0).max(overlap);
        for (open, node, past) in [
            (!run.continues[0], from, 0),
            (!run.continues[1], to, run.len() - 1),
        ] {
            let inside = (run.at(node).arc - run.at(past).arc).abs();
            if open {
                cost += PENALTY_OVERSHOOT * (out - inside - 1.0).max(0.0);
            }
        }
        cost
    }

    /// Whether an end of its slab stands anywhere more than `limit` metres over the ground.
    fn ends_in_the_air(&self, run: &Run<'_>, limit: f64) -> bool {
        let full = self.flat + self.skirt;
        let low = if self.skirt > 0.0 {
            SKIRT_DROP_M * self.scale
        } else {
            0.0
        };
        [-full, full].into_iter().any(|along| {
            [-1.0, -0.5, 0.0, 0.5, 1.0].into_iter().any(|share| {
                let right = share * self.half;
                let x = self.middle.0 + self.dir.0 * along + self.dir.1 * right;
                let y = self.middle.1 + self.dir.1 * along - self.dir.0 * right;
                let end = self.mid + self.tan * along + self.bank * right - low;
                end - run.base.sample_game(x, y) > limit
            })
        })
    }

    /// How far the edges of its water and of its slab stand over the ground, added up over places around it.
    fn shown(&self, run: &Run<'_>) -> f64 {
        let full = self.flat + self.skirt;
        // a plain sheet has no skirt
        let low = if self.skirt > 0.0 {
            SKIRT_DROP_M * self.scale
        } else {
            0.0
        };
        let mut shown = 0.0;
        for (along, drop) in [
            (-full, low),
            (-self.flat, 0.0),
            (-self.flat / 2.0, 0.0),
            (0.0, 0.0),
            (self.flat / 2.0, 0.0),
            (self.flat, 0.0),
            (full, low),
        ] {
            for right in [self.half, -self.half] {
                let x = self.middle.0 + self.dir.0 * along + self.dir.1 * right;
                let y = self.middle.1 + self.dir.1 * along - self.dir.0 * right;
                let edge = self.mid + self.tan * along + self.bank * right - drop;
                shown += (edge - run.base.sample_game(x, y) - EDGE_OVER_M).max(0.0);
            }
        }
        shown
    }
}

/// The stretches of a reach the road of a ford takes.
pub(super) fn fords(spans: &[crate::water::crossings::ReachSpan]) -> Vec<(f64, f64)> {
    spans
        .iter()
        .filter(|s| s.kind == SpanKind::Ford)
        .map(|s| (s.from_m, s.to_m))
        .collect()
}

/// `model`, a streambed of any ground, as the one of `ground`.
pub(super) fn on_ground(model: &str, ground: BedGround) -> String {
    let mut out = model.to_string();
    for other in [BedGround::Sand, BedGround::Moss, BedGround::Leaf] {
        out = out.replace(
            &format!("streambed_{}_", other.name()),
            &format!("streambed_{}_", ground.name()),
        );
    }
    out
}
