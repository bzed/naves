// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's edits of the poles (design 5.8): by id only, never by model or place. An edit moves, turns, replaces or
//! deletes its pole; no other pole is moved.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use super::models::{WOOD5, WOOD5_END, pole_model};
use super::poles::{Arm, Interruption, Pole, PowerNet, Span, arms_swapped, face, other_arm};
use super::wires::span_pieces;
use super::{LineClass, POWER_PRESET};
use crate::heightmap::Heightmap;
use crate::objects::{ObjectId, OrphanedEdit, Override, PinnedEdit};

/// An edit that changes the place by more than this moves the pole.
const MOVED_M: f64 = 0.01;
/// An edit that changes the heading by more than this turns the pole.
const TURNED_RAD: f64 = 1e-4;
/// The longest span that deleting a pole of a small line may make (design 5.8), a tower at any length; the margin is
/// rounding.
const JOINED_MAX_M: f64 = 126.0 + 1e-6;
/// A pole without a lower arm takes a line of that arm on its crossbar if the crossbar is at least this far across the
/// line (the sine of the angle between them).
const ACROSS_MIN: f64 = 0.5;

/// What became of the edits.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditedPower {
    /// The edits, other than deletions, that found no pole or could not be applied (a place off the map, a number
    /// that is not finite), in the order of their ids. They make no object.
    pub orphans: Vec<OrphanedEdit>,
    /// The ids of the edits that took a pole, in the order of the ids.
    pub applied: Vec<ObjectId>,
}

/// What an edit that took a pole set.
#[derive(Debug, Clone, Copy, Default)]
struct Set {
    turned: bool,
    moved: bool,
    replaced: bool,
}

fn finite(at: (f64, f64)) -> bool {
    at.0.is_finite() && at.1.is_finite()
}

fn angle_between(a: f64, b: f64) -> f64 {
    let turn = (a - b).rem_euclid(TAU);
    turn.min(TAU - turn)
}

fn distance(a: &Pole, b: &Pole) -> f64 {
    (a.at.0 - b.at.0).hypot(a.at.1 - b.at.1)
}

/// The spans of each pole.
fn spans_of(poles: usize, spans: &[Span]) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new(); poles];
    for (i, span) in spans.iter().enumerate() {
        for end in [span.from.0, span.to.0] {
            if let Some(list) = out.get_mut(end) {
                list.push(i);
            }
        }
    }
    out
}

/// Sets on the pole what the edit changes of it; `None` if the edit cannot be applied.
fn set(pole: &mut Pole, edit: &PinnedEdit, extent_m: f64) -> Option<Set> {
    match &edit.edit {
        Override::Deleted => Some(Set::default()),
        Override::Replaced { model } => {
            pole.model.clone_from(model);
            Some(Set {
                replaced: true,
                ..Set::default()
            })
        }
        &Override::Moved { x, y, yaw } => {
            let on_map = |v: f64| (0.0..=extent_m).contains(&v);
            if !(on_map(x) && on_map(y) && yaw.is_finite()) {
                return None;
            }
            // an edit holds place and heading: what differs from the pole it was made for is what the user did
            let (ex, ey) = edit.generated_at;
            let moved = (x - ex).hypot(y - ey) > MOVED_M;
            let turned = angle_between(yaw, edit.generated_yaw) > TURNED_RAD;
            if moved {
                pole.at = (x, y);
                pole.moved = true;
            }
            if turned {
                pole.yaw = yaw;
            }
            Some(Set {
                turned,
                moved,
                replaced: false,
            })
        }
    }
}

/// A run of deleted through poles and the two spans that lead out of it.
struct Gap {
    /// The deleted pole whose id comes first.
    first: usize,
    out: Vec<(usize, usize)>,
}

/// The deleted pole `start` and all deleted through poles connected to it.
fn gap(
    net: &PowerNet,
    of: &[Vec<usize>],
    through: &dyn Fn(usize) -> bool,
    seen: &mut BTreeSet<usize>,
    start: usize,
) -> Gap {
    let mut members = vec![start];
    let mut out = Vec::new();
    seen.insert(start);
    let mut at = 0;
    while let Some(&n) = members.get(at) {
        at += 1;
        for &i in of.get(n).into_iter().flatten() {
            let Some(span) = net.spans.get(i) else {
                continue;
            };
            let other = if span.from.0 == n {
                span.to.0
            } else {
                span.from.0
            };
            if !through(other) {
                out.push((i, other));
            } else if seen.insert(other) {
                members.push(other);
            }
        }
    }
    out.sort_unstable();
    let id = |n: &usize| net.poles.get(*n).map(|p| &p.id);
    let first = members
        .iter()
        .copied()
        .min_by(|a, b| id(a).cmp(&id(b)))
        .unwrap_or(start);
    Gap { first, out }
}

/// The arm of pole `n` on span `i`.
fn arm_at(span: &Span, n: usize) -> Arm {
    if span.from.0 == n {
        span.from.1
    } else {
        span.to.1
    }
}

/// Takes the poles `deleted` out of the net. A run of through poles joins what is left on both sides, on a small line
/// only if that makes a span of 126 m at most, on a high voltage line at any length; else the line is interrupted
/// there, as it is at a deleted joint pole. The indices of the spans that are new.
fn delete(net: &mut PowerNet, deleted: &BTreeSet<usize>) -> BTreeSet<usize> {
    let of = spans_of(net.poles.len(), &net.spans);
    let through = |n: usize| {
        deleted.contains(&n)
            && net.poles.get(n).is_some_and(|p| !p.joint)
            && of.get(n).is_some_and(|s| s.len() == 2)
    };
    let mut interruptions = Vec::new();
    for &n in deleted {
        let ways = of.get(n).into_iter().flatten();
        if let Some(pole) = net.poles.get(n).filter(|p| p.joint)
            && let Some(way) = ways.filter_map(|&i| net.spans.get(i).map(|s| s.way)).min()
        {
            interruptions.push(Interruption { way, at: pole.at });
        }
    }
    let mut connected: BTreeSet<(usize, usize)> = net
        .spans
        .iter()
        .map(|s| (s.from.0.min(s.to.0), s.from.0.max(s.to.0)))
        .collect();
    // the joined spans, at the place of the first span they replace
    let mut joins: BTreeMap<usize, Span> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for &n in deleted {
        if !through(n) || seen.contains(&n) {
            continue;
        }
        let Gap { first, out } = gap(net, &of, &through, &mut seen, n);
        let [(i, a), (j, b)] = out[..] else {
            continue;
        };
        if a == b || deleted.contains(&a) || deleted.contains(&b) {
            continue;
        }
        let ends = net.spans.get(i).zip(net.spans.get(j));
        let poles = net.poles.get(a).zip(net.poles.get(b));
        let (Some((one, two)), Some((pa, pb))) = (ends, poles) else {
            continue;
        };
        if connected.contains(&(a.min(b), a.max(b))) {
            continue;
        }
        let way = one.way.min(two.way);
        if one.class == LineClass::Minor && distance(pa, pb) > JOINED_MAX_M {
            if let Some(pole) = net.poles.get(first) {
                interruptions.push(Interruption { way, at: pole.at });
            }
            continue;
        }
        connected.insert((a.min(b), a.max(b)));
        let (near, far) = ((a, arm_at(one, a)), (b, arm_at(two, b)));
        let (from, to) = if one.from.0 == a {
            (near, far)
        } else {
            (far, near)
        };
        joins.insert(
            i,
            Span {
                from,
                to,
                class: one.class,
                way,
                wired: true,
            },
        );
    }
    let mut new = BTreeSet::new();
    let mut spans = Vec::with_capacity(net.spans.len());
    for (i, span) in std::mem::take(&mut net.spans).into_iter().enumerate() {
        if let Some(joined) = joins.remove(&i) {
            new.insert(spans.len());
            spans.push(joined);
        } else if !(deleted.contains(&span.from.0) || deleted.contains(&span.to.0)) {
            spans.push(span);
        }
    }
    // the poles move up
    let mut index = Vec::with_capacity(net.poles.len());
    let mut kept = 0;
    for n in 0..net.poles.len() {
        index.push(kept);
        kept += usize::from(!deleted.contains(&n));
    }
    for span in &mut spans {
        for end in [&mut span.from.0, &mut span.to.0] {
            if let Some(&now) = index.get(*end) {
                *end = now;
            }
        }
    }
    net.poles = std::mem::take(&mut net.poles)
        .into_iter()
        .enumerate()
        .filter(|(n, _)| !deleted.contains(n))
        .map(|(_, p)| p)
        .collect();
    net.spans = spans;
    net.interruptions.extend(interruptions);
    new
}

/// Where the neighbours of pole `n` stand, the arm of `n` and whether the span ends there.
fn wires_at(net: &PowerNet, of: &[usize], n: usize) -> Vec<((f64, f64), Arm, bool)> {
    of.iter()
        .filter_map(|&i| net.spans.get(i))
        .filter_map(|s| {
            let ends_here = s.from.0 != n;
            let other = if ends_here { s.from.0 } else { s.to.0 };
            Some((net.poles.get(other)?.at, arm_at(s, n), ends_here))
        })
        .collect()
}

/// Whether the crossbar of `pole` is far enough across the line to the other end of the span.
fn across(pole: &Pole, other: &Pole) -> bool {
    let (dx, dy) = (other.at.0 - pole.at.0, other.at.1 - pole.at.1);
    let (sin, cos) = pole.yaw.sin_cos();
    // the crossbar is the model's x axis: (cos, -sin)
    (dx * -sin - dy * cos).abs() >= ACROSS_MIN * dx.hypot(dy)
}

/// Hangs the spans `touched` on the poles as they are: a line of a lower arm that is gone goes on the crossbar where
/// that hangs it well, and the span is wired if all its wires can be made.
fn hang(net: &mut PowerNet, touched: &BTreeSet<usize>) {
    // the poles that have lost a lower arm
    let mut lost = BTreeSet::new();
    for span in &net.spans {
        for (n, arm) in [span.from, span.to] {
            if arm != Arm::Main
                && net
                    .poles
                    .get(n)
                    .and_then(|p| pole_model(&p.model))
                    .is_some_and(|m| m.lower.is_none())
            {
                lost.insert(n);
            }
        }
    }
    for i in 0..net.spans.len() {
        let Some(mut span) = net.spans.get(i).cloned() else {
            continue;
        };
        let mut hangs = true;
        if touched.contains(&i) {
            let (from, to) = (span.from.0, span.to.0);
            for (end, other) in [(&mut span.from, to), (&mut span.to, from)] {
                if !lost.contains(&end.0) {
                    continue;
                }
                end.1 = Arm::Main;
                hangs &= net
                    .poles
                    .get(end.0)
                    .zip(net.poles.get(other))
                    .is_some_and(|(a, b)| across(a, b));
            }
            span.wired = true;
        }
        let wired = span.wired;
        // a line hangs on no model of the other class, also where two of them would have conductors for each other
        hangs &= [span.from.0, span.to.0].iter().all(|&n| {
            net.poles
                .get(n)
                .and_then(|p| pole_model(&p.model))
                .is_some_and(|m| m.carries(span.class))
        });
        if let Some(slot) = net.spans.get_mut(i) {
            *slot = span;
        }
        if wired
            && !(hangs && span_pieces(net, i).is_some())
            && let Some(slot) = net.spans.get_mut(i)
        {
            slot.wired = false;
        }
    }
}

/// Hands each edit of the preset `power` to its pole: what became of the edits, what each pole was set, and the
/// poles to delete.
fn take(
    net: &mut PowerNet,
    edits: &[PinnedEdit],
    extent_m: f64,
) -> (EditedPower, BTreeMap<ObjectId, Set>, BTreeSet<usize>) {
    let by_id: BTreeMap<&ObjectId, &PinnedEdit> = edits
        .iter()
        .filter(|e| e.id.preset == POWER_PRESET)
        .map(|e| (&e.id, e))
        .collect();
    let index: BTreeMap<ObjectId, usize> = net
        .poles
        .iter()
        .enumerate()
        .map(|(n, p)| (p.id.clone(), n))
        .collect();
    let mut edited = EditedPower::default();
    let mut sets = BTreeMap::new();
    let mut deleted = BTreeSet::new();
    for (&id, &edit) in &by_id {
        let found = index
            .get(id)
            .and_then(|&n| Some((n, net.poles.get_mut(n)?)));
        let deletion = edit.edit == Override::Deleted;
        let done = found.and_then(|(n, pole)| Some((n, set(pole, edit, extent_m)?)));
        let Some((n, done)) = done else {
            if !deletion {
                let at = match edit.edit {
                    Override::Moved { x, y, .. } if finite((x, y)) => (x, y),
                    _ if finite(edit.generated_at) => edit.generated_at,
                    _ => (0.0, 0.0),
                };
                edited.orphans.push(OrphanedEdit { id: id.clone(), at });
            }
            continue;
        };
        edited.applied.push(id.clone());
        if deletion {
            deleted.insert(n);
        } else {
            sets.insert(id.clone(), done);
        }
    }
    (edited, sets, deleted)
}

/// The poles whose lines change: those whose neighbour moves or goes, and those moved or replaced.
fn changed(
    net: &PowerNet,
    sets: &BTreeMap<ObjectId, Set>,
    deleted: &BTreeSet<usize>,
) -> BTreeSet<ObjectId> {
    let changes = |n: usize| {
        deleted.contains(&n)
            || net
                .poles
                .get(n)
                .is_some_and(|p| sets.get(&p.id).is_some_and(|s| s.moved))
    };
    let mut out: BTreeSet<ObjectId> = sets
        .iter()
        .filter(|(_, s)| s.moved || s.replaced)
        .map(|(id, _)| id.clone())
        .collect();
    for span in &net.spans {
        for (here, there) in [(span.from.0, span.to.0), (span.to.0, span.from.0)] {
            if changes(there)
                && let Some(pole) = net.poles.get(here)
            {
                out.insert(pole.id.clone());
            }
        }
    }
    out
}

/// Makes end poles of the unedited through poles that had more than the one span they have now, turns the poles of
/// `turn` to their lines and takes the foot of every pole that changed.
fn restand(
    net: &mut PowerNet,
    sets: &BTreeMap<ObjectId, Set>,
    mut turn: BTreeSet<ObjectId>,
    before: &BTreeMap<ObjectId, usize>,
    heightmap: &Heightmap,
) {
    let of = spans_of(net.poles.len(), &net.spans);
    for (pole, spans) in net.poles.iter_mut().zip(&of) {
        if spans.len() == 1
            && before.get(&pole.id).is_some_and(|&b| b > 1)
            && !pole.joint
            && !sets.contains_key(&pole.id)
            && pole_model(&pole.model).is_some_and(|m| m.path == WOOD5.path)
        {
            pole.model = WOOD5_END.path.to_string();
            turn.insert(pole.id.clone());
        }
    }
    for n in 0..net.poles.len() {
        let wires = wires_at(net, of.get(n).map_or(&[][..], Vec::as_slice), n);
        let Some(pole) = net.poles.get_mut(n) else {
            continue;
        };
        let set = sets.get(&pole.id).copied().unwrap_or_default();
        // a pole of a model we do not know keeps its heading and foot unless it was moved
        if pole_model(&pole.model).is_none() && !set.moved {
            continue;
        }
        if set.turned {
            // the user's heading, and the foot under it
            face(heightmap, pole, &[]);
        } else if turn.contains(&pole.id) {
            face(heightmap, pole, &wires);
        }
    }
}

/// Puts the lines on the lower cross of each joint pole of `poles` on the arms that point to them, by its heading and
/// by where their neighbours stand now.
fn rearm(net: &mut PowerNet, poles: &BTreeSet<ObjectId>) {
    let of = spans_of(net.poles.len(), &net.spans);
    for (n, (pole, spans)) in net.poles.iter().zip(&of).enumerate() {
        if !poles.contains(&pole.id) || pole_model(&pole.model).is_none_or(|m| m.lower.is_none()) {
            continue;
        }
        let wires = wires_at(net, spans, n);
        let neighbour = |arm| wires.iter().find(|w| w.1 == arm).map(|w| w.0);
        let pair = [neighbour(Arm::LowerPlus), neighbour(Arm::LowerMinus)];
        if !arms_swapped(pole.at, pole.yaw, pair) {
            continue;
        }
        for &i in spans {
            let Some(span) = net.spans.get_mut(i) else {
                continue;
            };
            for end in [&mut span.from, &mut span.to] {
                if end.0 == n {
                    end.1 = other_arm(end.1);
                }
            }
        }
    }
}

/// Interrupts the lines at each pole that was replaced by a model without attachment points, or without those of
/// its lines (a tower in a small line).
fn interrupt_unknown(net: &mut PowerNet, sets: &BTreeMap<ObjectId, Set>) {
    let of = spans_of(net.poles.len(), &net.spans);
    for (pole, spans) in net.poles.iter().zip(&of) {
        let model = pole_model(&pole.model);
        let way = spans
            .iter()
            .filter_map(|&i| net.spans.get(i))
            .filter(|s| !model.is_some_and(|m| m.carries(s.class)))
            .map(|s| s.way);
        if sets.get(&pole.id).is_some_and(|s| s.replaced)
            && let Some(way) = way.min()
        {
            net.interruptions.push(Interruption { way, at: pole.at });
        }
    }
}

/// Applies the edits of the preset `power` to the poles of `net`; a later edit of a pole replaces an earlier one. The
/// result does not depend on the order of edits of different poles.
///
/// A move or turn is what differs between the edit and the pole it was made for (`generated_at`, `generated_yaw`): a
/// pole that was not moved stays where the build has it, one that was not turned heads for its lines, and its foot is
/// taken anew. A deleted pole with two spans joins its neighbours, on a small line only up to 126 m (else the line is
/// interrupted), a tower at any distance; a deleted end takes its span along, a deleted joint pole interrupts all its
/// lines. A neighbour that is left with one span becomes an end pole unless it was edited. All spans of an edited pole and the joined ones are wired,
/// whatever their height; those of a model that is not in the table are not, and the line is interrupted there.
///
/// An edited pole keeps what the user set: its place, its heading if the user turned it, its model if replaced. One
/// that was only replaced or only moved goes on facing its lines, so it turns when a neighbour moves or goes. The
/// lines on the lower cross of a joint pole that changed, or whose neighbour did, take the arms that point to them.
pub fn apply_power_edits(
    net: &mut PowerNet,
    edits: &[PinnedEdit],
    heightmap: &Heightmap,
) -> EditedPower {
    let extent_m = f64::from(heightmap.cell_m) * f64::from(heightmap.size);
    let (edited, sets, deleted) = take(net, edits, extent_m);
    if edited.applied.is_empty() {
        return edited;
    }
    let turn = changed(net, &sets, &deleted);
    // the joint poles whose arms may no longer point to their lines
    let joints: BTreeSet<ObjectId> = turn.iter().chain(sets.keys()).cloned().collect();
    let before: BTreeMap<ObjectId, usize> = spans_of(net.poles.len(), &net.spans)
        .iter()
        .zip(&net.poles)
        .map(|(spans, p)| (p.id.clone(), spans.len()))
        .collect();
    let mut touched = delete(net, &deleted);
    restand(net, &sets, turn, &before, heightmap);
    rearm(net, &joints);
    for (i, span) in net.spans.iter().enumerate() {
        if [span.from.0, span.to.0]
            .iter()
            .any(|&n| net.poles.get(n).is_some_and(|p| sets.contains_key(&p.id)))
        {
            touched.insert(i);
        }
    }
    hang(net, &touched);
    interrupt_unknown(net, &sets);
    edited
}
