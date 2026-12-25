// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The water surface the pieces of a reach follow, limited by the ground the build finished (water plan Task 6, fix round 2).
//!
//! The level solve gives a reach the surface its design asks for, and the carve digs the bed for it. Where the lowest claim
//! wins a vertex, a deeper channel beside a reach digs the bed of a higher one away, and the surface of the reach then hangs
//! over its own ground: 2,193 m of the streams of a real map had a bed more than 1 m deeper under the water than designed.
//! [`lowered_surface`] takes the surface down to the bed that is there: at no place higher than the finished ground on the
//! centre line plus the water depth of the channel ([`Channel::depth_m`] less [`BANK_FREEBOARD_M`]) once it stands more than
//! [`LOWER_MIN_M`] over that, except that a pit holds the water up to its sill: the surface at a station is the highest
//! capped value at or below it downstream, so that a bed that is intact again past a dug-away stretch carries its own water
//! (fix round 3). Creeks, which carry no surface, are clamped from their bank profile less the freeboard. It never rises downstream, and never lower than the level the reach ends at (a confluence or a
//! lake), nor within the stretches a lake holds the water of the reach up in. Where a reach flows into another, the level it
//! ends at is where the lowered surface of that one begins, so that a tributary meets the main water; [`lowered_levels`] works
//! from the mouth upstream for it. The level solve, the carve and the ties of roads
//! and rails are not changed; only what the pieces, the wet stretches of a creek and the leak measurement read is.

use std::collections::BTreeMap;

use super::reaches::profile_at;
use super::{line_at, line_length};
use crate::corridor::{Pt, WaterClass};
use crate::heightmap::Heightmap;
use crate::roadnet::NO_NODE;
use crate::water::BANK_FREEBOARD_M;
use crate::water::levels::{Levels, RIVER_EASY_PITCH_DEG, RIVER_MAX_PITCH_DEG};
use crate::water::network::{FlowNetwork, Reach};

/// How far over the finished ground plus the water depth the surface of a reach may stand before it is taken down, in
/// metres: a surface within it is the level solve's own.
pub const LOWER_MIN_M: f64 = 0.5;

/// The metres between two stations of the lowered surface, at least.
pub const LOWER_STATION_M: f64 = 1.0;

/// The most stations of one reach; a longer reach has them further apart.
pub const LOWER_STATIONS_MAX: usize = 4_096;

/// The surface of `reach`, given as `knots` of (metres from where the water enters, height), lowered to the finished ground
/// `base` as the module says. `backed` are the stretches, as (from, to) in the same metres, where a lake holds the water up:
/// they keep the level solve's surface. `end_floor` is the level the surface ends at and may not fall under: the lowered
/// start of the reach it flows into, or the last knot where it flows into a lake or nowhere. The result is `knots` itself where nothing is
/// lowered, and in no case higher than it.
#[must_use]
pub fn lowered_surface(
    base: &Heightmap,
    reach: &Reach,
    knots: &[(f64, f64)],
    backed: &[(f64, f64)],
    end_floor: f64,
) -> Vec<(f64, f64)> {
    let total = line_length(&reach.points);
    let readable =
        base.size >= 2 && f64::from(base.cell_m) > 0.0 && f64::from(base.cell_m).is_finite();
    if !(readable && total.is_finite() && total > 0.0 && !knots.is_empty() && end_floor.is_finite())
    {
        return knots.to_vec();
    }
    let depth = if reach.channel.depth_m.is_finite() {
        (reach.channel.depth_m - BANK_FREEBOARD_M).max(0.0)
    } else {
        0.0
    };
    let stations = stations_of(total);
    let extent = f64::from(base.size - 1) * f64::from(base.cell_m);
    let mut lowered: Vec<(f64, f64)> = Vec::with_capacity(stations.len());
    let mut changed = false;
    // the level a stretch holds is the one its sill downstream holds up: the highest capped value at or below it
    let cap_at = |along: f64, level: f64| -> f64 {
        let held = backed
            .iter()
            .any(|&(from, to)| along >= from && along <= to);
        match line_at(&reach.points, along) {
            Some(p) if !held && on_map(p, extent) => {
                let cap = f64::from(base.sample(p.0, p.1).height) + depth;
                if level - cap > LOWER_MIN_M {
                    cap
                } else {
                    level
                }
            }
            _ => level,
        }
    };
    let mut sills: Vec<f64> = Vec::with_capacity(stations.len());
    for &along in &stations {
        let Some(level) = profile_at(knots, along) else {
            return knots.to_vec();
        };
        sills.push(cap_at(along, level));
    }
    let mut sill = f64::NEG_INFINITY;
    for value in sills.iter_mut().rev() {
        sill = sill.max(*value);
        *value = sill;
    }
    for (n, &along) in stations.iter().enumerate() {
        let Some(level) = profile_at(knots, along) else {
            return knots.to_vec();
        };
        let running = sills.get(n).copied().unwrap_or(level);
        // never under the level the reach ends at, and never above what the level solve gave
        let surface = if n + 1 == stations.len() {
            // the end is where the next reach begins
            end_floor.min(level)
        } else {
            running.max(end_floor).min(level)
        };
        if surface < level - 1e-9 {
            changed = true;
        }
        lowered.push((along, surface));
    }
    if reach.class == WaterClass::River {
        changed |= ease(&mut lowered, (depth - RIVER_WATER_MIN_M).max(0.0));
    }
    if changed { lowered } else { knots.to_vec() }
}

/// The least water a river keeps over its bed where its surface is taken down ahead of a drop, in metres.
pub const RIVER_WATER_MIN_M: f64 = 0.5;

/// How far the surface of a river is taken down ahead of a drop to run at [`RIVER_EASY_PITCH_DEG`], in metres; for more it
/// runs steeper, at [`RIVER_MAX_PITCH_DEG`].
const EASY_LOWER_M: f64 = 1.0;

/// Takes the surface of a river, falling `knots` of (metres along, height), down ahead of its drops, so that it runs no
/// steeper than the pieces are tilted instead of stepping down at a joint: at [`RIVER_EASY_PITCH_DEG`], and where that takes
/// more than [`EASY_LOWER_M`], at [`RIVER_MAX_PITCH_DEG`]. It is taken down by at most `most_m`; what is left of a higher
/// drop stays one. Whether anything changed.
fn ease(knots: &mut [(f64, f64)], most_m: f64) -> bool {
    let given: Vec<f64> = knots.iter().map(|knot| knot.1).collect();
    // the highest surface under the given one that falls no faster than `tan`: from the end up, no knot stands higher over
    // the next than that
    let hold = |knots: &mut [(f64, f64)], degrees: f64| {
        let tan = degrees.to_radians().tan();
        let mut below: Option<(f64, f64)> = None;
        for knot in knots.iter_mut().rev() {
            if let Some((along, height)) = below {
                knot.1 = knot.1.min(height + tan * (along - knot.0));
            }
            below = Some(*knot);
        }
    };
    let floor = |knots: &mut [(f64, f64)], most: f64| {
        for (knot, given) in knots.iter_mut().zip(&given) {
            knot.1 = knot.1.max(given - most);
        }
    };
    hold(knots, RIVER_EASY_PITCH_DEG);
    floor(knots, EASY_LOWER_M.min(most_m));
    hold(knots, RIVER_MAX_PITCH_DEG);
    floor(knots, most_m);
    knots
        .iter()
        .zip(&given)
        .any(|(knot, given)| knot.1 < given - 1e-9)
}

/// `levels` with the surface of every reach of `net` lowered by [`lowered_surface`] to the finished ground `base`, from the
/// mouths upstream: the level a reach ends at is where the lowered surface of the reach it flows into begins. A loop the
/// level solve cut, which has no mouth to start from, keeps the level it ends at. A creek that is taken down has an entry
/// in `reach_surface` of the result, although the level solve gives it none.
#[must_use]
pub fn lowered_levels(base: &Heightmap, net: &FlowNetwork, levels: &Levels) -> Levels {
    let n = net.reaches.len();
    let mut starting_at: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (index, reach) in net.reaches.iter().enumerate() {
        if reach.nodes[0] != NO_NODE {
            starting_at.entry(reach.nodes[0]).or_default().push(index);
        }
    }
    // the reaches each reach flows into, and how many of them are not lowered yet
    let mut flows_into: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut fed_by: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (index, reach) in net.reaches.iter().enumerate() {
        if reach.nodes[1] == NO_NODE || reach.cut {
            continue;
        }
        for &next in starting_at
            .get(&reach.nodes[1])
            .map_or(&[][..], Vec::as_slice)
        {
            if next != index
                && let (Some(into), Some(from)) = (flows_into.get_mut(index), fed_by.get_mut(next))
            {
                into.push(next);
                from.push(index);
            }
        }
    }
    let mut waiting: Vec<usize> = flows_into.iter().map(Vec::len).collect();
    let mut ready: Vec<usize> = (0..n).filter(|&i| waiting.get(i) == Some(&0)).collect();
    let mut out = levels.clone();
    let mut done = vec![false; n];
    let mut order: Vec<usize> = Vec::with_capacity(n);
    while let Some(index) = ready.pop() {
        order.push(index);
        if let Some(flag) = done.get_mut(index) {
            *flag = true;
        }
        for &up in fed_by.get(index).map_or(&[][..], Vec::as_slice) {
            if let Some(count) = waiting.get_mut(up) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    ready.push(up);
                }
            }
        }
    }
    // what a loop leaves: lowered last, with the level it ends at
    order.extend((0..n).filter(|&i| done.get(i) == Some(&false)));
    for index in order {
        let Some(reach) = net.reaches.get(index) else {
            continue;
        };
        // a creek carries no surface: its banks' top less the freeboard is the bed its water would hold
        let creek: Vec<(f64, f64)>;
        let (knots, is_creek) = if let Some(knots) = levels.reach_surface.get(&reach.id) {
            (knots, false)
        } else {
            let Some(bank) = levels
                .reach_bank_top
                .get(&reach.id)
                .filter(|_| reach.class == WaterClass::Creek)
            else {
                continue;
            };
            creek = bank
                .iter()
                .map(|&(along, top)| (along, top - BANK_FREEBOARD_M))
                .collect();
            (&creek, true)
        };
        let own_end = knots.last().map_or(f64::NEG_INFINITY, |k| k.1);
        // the lowest start among the reaches it flows into that are lowered, but not above its own end
        let into: Vec<&Reach> = flows_into
            .get(index)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(|&next| net.reaches.get(next))
            .collect();
        // at a fork the water goes on in the branch that carries some: a creek beside it does not pull the mouth down
        let wet = into.iter().any(|next| next.class != WaterClass::Creek);
        let mouth = into
            .iter()
            .filter(|next| !wet || next.class != WaterClass::Creek)
            .filter_map(|next| {
                // a creek that was not taken down has no surface: its water starts at its banks' top less the freeboard
                out.reach_surface
                    .get(&next.id)
                    .and_then(|surface| surface.first().map(|k| k.1))
                    .or_else(|| {
                        let bank = out.reach_bank_top.get(&next.id)?;
                        bank.first().map(|k| k.1 - BANK_FREEBOARD_M)
                    })
            })
            .fold(f64::INFINITY, f64::min);
        let floor = if mouth.is_finite() {
            mouth.min(own_end)
        } else {
            own_end
        };
        let backed = levels.backed.get(&reach.id).map_or(&[][..], Vec::as_slice);
        let surface = lowered_surface(base, reach, knots, backed, floor);
        // a creek keeps no surface of its own unless it was taken down
        if !is_creek || surface != *knots {
            out.reach_surface.insert(reach.id.clone(), surface);
        }
    }
    out
}

/// Whether `p` lies on the map.
pub(super) fn on_map(p: Pt, extent: f64) -> bool {
    p.0.is_finite() && p.1.is_finite() && p.0 >= 0.0 && p.1 >= 0.0 && p.0 <= extent && p.1 <= extent
}

/// The places along a line of `total` metres the surface is looked at: every [`LOWER_STATION_M`], or further apart for a
/// line that would take more than [`LOWER_STATIONS_MAX`], and its end.
fn stations_of(total: f64) -> Vec<f64> {
    let max_gaps = f64::from(u32::try_from(LOWER_STATIONS_MAX - 1).unwrap_or(u32::MAX));
    let step = LOWER_STATION_M.max(total / max_gaps);
    let mut stations = Vec::new();
    let mut along = 0.0_f64;
    while along < total && stations.len() < LOWER_STATIONS_MAX - 1 {
        stations.push(along);
        along += step;
    }
    stations.push(total);
    stations
}
