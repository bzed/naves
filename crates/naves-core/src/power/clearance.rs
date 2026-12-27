// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Heights under the wires (design 5.5): what each place asks for, the fixes of spans that hang too low, and lines
//! that cross.

use std::collections::{BTreeMap, BTreeSet};

use super::models::{HV_TOWER, WOOD4_A, WOOD5, pole_model};
use super::poles::{Arm, Places, Pole, PoleGround, PowerNet, Span};
use super::wires::{Curve, paired, wire_height};
use super::{LineClass, POWER_PRESET};
use crate::fill::Form;
use crate::heightmap::Heightmap;
use crate::objects::ObjectId;
use crate::surround::{
    ExclusionMask, KeepKind, KeptShape, Outline, Surroundings, ring_contains, segment_distance,
};

/// The least height of a wire over ground, paths and water.
const GROUND_M: f64 = 5.0;
/// Over roads, tracks, lots and bridge decks.
const ROAD_M: f64 = 6.0;
/// Over a rail bed.
const RAIL_M: f64 = 7.0;
/// Between the wires of two lines.
const WIRES_APART_M: f64 = 1.0;
/// Over the roof of a building that stands.
const ROOF_M: f64 = 1.0;
/// A shape counts this far beyond its edge.
const BEYOND_M: f64 = 0.5;
/// A path wider than this is a track.
const TRACK_WIDTH_M: f64 = 2.0;
/// The wire is looked at this often, and never more often than the most per span.
const SAMPLE_M: f64 = 1.0;
const SAMPLES_MAX: f64 = 100_000.0;
/// A pole moves in these steps.
const STEP_M: f64 = 1.0;
/// The spans a moved pole of a small line may leave: with room, and at most (the longest the official maps have).
const SPAN_SOFT_M: f64 = 90.0 + 1e-6;
const SPAN_MAX_M: f64 = 126.0;
/// The longest span a moved tower may leave; an added one may leave the halves of a longer span.
const TOWER_SPAN_M: f64 = 300.0 + 1e-6;
/// How far along a span a tower is looked for.
const TOWER_REACH_M: f64 = 2000.0;
/// A tower moves in these steps: its spans are long, and each place is dear to look at.
const TOWER_STEP_M: f64 = 3.0;
/// Spans whose lengths differ by less are of one length.
const SAME_LENGTH_M: f64 = 0.01;
/// A margin that is lower by less than this is no lower: turning a pole by a rounding error is no harm.
const NOISE_M: f64 = 1e-6;
/// The side of a cell of the search for crossing spans, and the most cells of one span along an axis.
const CROSS_CELL_M: f64 = 128.0;
const CROSS_CELLS_MAX: i64 = 64;
/// How far the conductors of a span of `class` reach beside the line between its two poles.
pub(crate) fn arm_reach_m(class: LineClass) -> f64 {
    match class {
        LineClass::Minor => 2.0,
        LineClass::High => HV_TOWER.half_box_m[2],
    }
}

/// The step in which poles of a line of `class` are moved and added.
fn step_m(class: LineClass) -> f64 {
    match class {
        LineClass::Minor => STEP_M,
        LineClass::High => TOWER_STEP_M,
    }
}

type Point = (f64, f64);

/// The deck of a bridge as built.
#[derive(Debug, Clone, PartialEq)]
pub struct DeckSurface {
    /// The outline, in map metres.
    pub outline: Vec<(f64, f64)>,
    /// The height of its top.
    pub height_m: f64,
}

/// A mask of the shapes that `wanted` picks, each counting [`BEYOND_M`] beyond its edge.
fn mask(
    surroundings: &Surroundings,
    size: f64,
    wanted: impl Fn(&KeptShape) -> bool,
) -> ExclusionMask {
    let kept = surroundings
        .kept
        .iter()
        .filter(|s| wanted(s))
        .map(|s| KeptShape {
            trees_m: BEYOND_M,
            bushes_m: 0.0,
            ..s.clone()
        })
        .collect();
    ExclusionMask::new(
        &Surroundings {
            lines: Vec::new(),
            kept,
        },
        size,
    )
}

/// Whether `at` is on the deck, or within [`BEYOND_M`] of it.
fn on_deck(deck: &DeckSurface, at: Point) -> bool {
    let outline = &deck.outline;
    ring_contains(outline, at)
        || outline
            .iter()
            .zip(outline.iter().cycle().skip(1))
            .any(|(&a, &b)| segment_distance(at, a, b) < BEYOND_M)
}

/// What lies under the wires.
pub struct Under<'a> {
    heightmap: &'a Heightmap,
    road: ExclusionMask,
    rail: ExclusionMask,
    /// Where any deck is, to look at the decks only there.
    any_deck: ExclusionMask,
    decks: &'a [DeckSurface],
    /// The roofs of the buildings that stand, by the cell of the map they reach into.
    roofs: Roofs<'a>,
}

/// The roofs of the buildings that stand, by a cell of [`CROSS_CELL_M`] metres: a map has thousands of them and a span
/// is sampled every metre, so a place looks at the few in its own cell instead of at all of them. A roof that reaches
/// over more cells than [`CROSS_CELLS_MAX`] along an axis is looked at at every place.
#[derive(Debug, Clone, Default)]
struct Roofs<'a> {
    cells: BTreeMap<(i64, i64), Vec<usize>>,
    everywhere: Vec<usize>,
    surfaces: &'a [DeckSurface],
}

impl<'a> Roofs<'a> {
    fn of(surfaces: &'a [DeckSurface]) -> Roofs<'a> {
        let mut cells: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
        let mut everywhere = Vec::new();
        for (i, roof) in surfaces.iter().enumerate() {
            let mut low = (f64::INFINITY, f64::INFINITY);
            let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for &(x, y) in &roof.outline {
                low = (low.0.min(x), low.1.min(y));
                high = (high.0.max(x), high.1.max(y));
            }
            if !(low.0.is_finite() && low.1.is_finite() && high.0.is_finite() && high.1.is_finite())
            {
                // a roof no outline can say where is looked at at every place
                everywhere.push(i);
                continue;
            }
            let (x0, x1) = (cross_cell(low.0 - BEYOND_M), cross_cell(high.0 + BEYOND_M));
            let (y0, y1) = (cross_cell(low.1 - BEYOND_M), cross_cell(high.1 + BEYOND_M));
            if x1 - x0 >= CROSS_CELLS_MAX || y1 - y0 >= CROSS_CELLS_MAX {
                everywhere.push(i);
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    cells.entry((x, y)).or_default().push(i);
                }
            }
        }
        Roofs {
            cells,
            everywhere,
            surfaces,
        }
    }

    /// The highest top of the roofs over `at`, or within [`BEYOND_M`] of one; NaN for a roof of no height, which no
    /// wire clears.
    fn top_at(&self, at: Point) -> Option<f64> {
        let cell = (cross_cell(at.0), cross_cell(at.1));
        let found = self.cells.get(&cell).into_iter().flatten();
        let mut highest: Option<f64> = None;
        for &i in self.everywhere.iter().chain(found) {
            let Some(roof) = self.surfaces.get(i).filter(|r| on_deck(r, at)) else {
                continue;
            };
            if !roof.height_m.is_finite() {
                return Some(f64::NAN);
            }
            highest = Some(highest.map_or(roof.height_m, |top| top.max(roof.height_m)));
        }
        highest
    }
}

impl<'a> Under<'a> {
    /// The terrain, the roads, tracks, lots, decks and rail beds of `ground`, and the tops of `decks`.
    #[must_use]
    pub fn new(ground: &PoleGround<'a>, decks: &'a [DeckSurface]) -> Under<'a> {
        let size = ground.map_size_m;
        // what asks for a height under a wire: the ground in front of a door asks for none
        let road = mask(ground.surroundings, size, |s| match s.kind {
            KeepKind::Road | KeepKind::Lot | KeepKind::Deck => true,
            KeepKind::Path => {
                matches!(s.outline, Outline::Strip { half_m, .. } if 2.0 * half_m > TRACK_WIDTH_M)
            }
            _ => false,
        });
        let rail = mask(ground.surroundings, size, |s| s.kind == KeepKind::RailBed);
        let outlines = Surroundings {
            lines: Vec::new(),
            kept: decks
                .iter()
                .map(|d| KeptShape {
                    kind: KeepKind::Deck,
                    outline: Outline::Ring {
                        outer: d.outline.clone(),
                        holes: Vec::new(),
                    },
                    trees_m: 0.0,
                    bushes_m: 0.0,
                    way: None,
                    crown_air_m: None,
                })
                .collect(),
        };
        Under {
            heightmap: ground.heightmap,
            road,
            rail,
            any_deck: mask(&outlines, size, |_| true),
            decks,
            roofs: Roofs::default(),
        }
    }

    /// The same, and the roofs of the buildings that stand (`roofs`, the tops of their outlines): a wire keeps a metre
    /// above the highest top there, where that is more than the ground, a road, a lot or a rail bed asks.
    #[must_use]
    pub fn with_roofs(mut self, roofs: &'a [DeckSurface]) -> Under<'a> {
        self.roofs = Roofs::of(roofs);
        self
    }

    /// What asks for the height `need` at the place, in words.
    #[must_use]
    pub fn name(&self, at: Point, need: f64) -> &'static str {
        if need > ROAD_M {
            "a rail bed"
        } else if need < ROAD_M {
            // a roof asks for less than the ground does: it is told from the shape there, not from the size of the need
            if need <= ROOF_M && self.roofs.top_at(at).is_some() {
                "a roof"
            } else {
                "the ground"
            }
        } else if self.decks.iter().any(|d| on_deck(d, at)) {
            "a bridge deck"
        } else {
            match self.road.nearest(at, BEYOND_M) {
                Some((KeepKind::Lot, _)) => "a lot",
                Some((KeepKind::Deck, _)) => "a bridge deck",
                _ => "a road",
            }
        }
    }

    /// The surface at the place and the height the wire needs over it. Where two things are, the one that asks for
    /// the higher wire counts. The surface is NaN, which no wire clears, on a deck of no height.
    #[must_use]
    pub fn need(&self, at: (f64, f64)) -> (f64, f64) {
        let terrain = self.heightmap.sample_game(at.0, at.1);
        let mut need = GROUND_M;
        if self.road.blocked(at, Form::Tree) {
            need = ROAD_M;
        }
        if self.rail.blocked(at, Form::Tree) {
            need = RAIL_M;
        }
        let mut best = (terrain, need);
        if self.any_deck.blocked(at, Form::Tree) {
            for deck in self.decks.iter().filter(|d| on_deck(d, at)) {
                if !deck.height_m.is_finite() {
                    return (f64::NAN, ROAD_M);
                }
                // a deck below the terrain is no surface
                let top = if deck.height_m > terrain {
                    deck.height_m
                } else {
                    terrain
                };
                if top + ROAD_M > best.0 + best.1 {
                    best = (top, ROAD_M);
                }
            }
        }
        if let Some(top) = self.roofs.top_at(at) {
            if !top.is_finite() {
                return (f64::NAN, ROOF_M);
            }
            // a roof below the terrain is no surface
            let top = if top > terrain { top } else { terrain };
            if top + ROOF_M > best.0 + best.1 {
                best = (top, ROOF_M);
            }
        }
        best
    }
}

/// The lowest margin of the wires from the arm of one pole to the arm of another and the place of it; minus infinity
/// where it is no number, `None` where the poles have no conductors. Stops at the first margin below `floor`.
fn margin_between(
    (from, from_arm): (&Pole, Arm),
    (to, to_arm): (&Pole, Arm),
    class: LineClass,
    under: &Under<'_>,
    floor: f64,
) -> Option<(f64, Point)> {
    let mut lowest = (f64::INFINITY, from.at);
    for [a, b] in paired(from, from_arm, to, to_arm)? {
        let length = (b[0] - a[0]).hypot(b[2] - a[2]);
        if !length.is_finite() {
            return Some((f64::NEG_INFINITY, from.at));
        }
        let steps = (length / SAMPLE_M).ceil().clamp(1.0, SAMPLES_MAX);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a whole number from 1 to SAMPLES_MAX"
        )]
        let steps = steps as u32;
        let curve = Curve::new(a, b, class);
        for k in 0..=steps {
            let t = f64::from(k) / f64::from(steps);
            let at = (a[0] + t * (b[0] - a[0]), a[2] + t * (b[2] - a[2]));
            let (surface, need) = under.need(at);
            let spare = curve.height(t) - surface - need;
            if spare.is_nan() {
                return Some((f64::NEG_INFINITY, at));
            }
            if spare < lowest.0 {
                lowest = (spare, at);
                if spare < floor {
                    return Some(lowest);
                }
            }
        }
    }
    Some(lowest)
}

/// The lowest margin of a span (wire height minus surface minus need) over all its conductors, sampled every metre
/// with both ends. Minus infinity where the height or the surface is no number; `None` for a span that is not there
/// or a pole without conductors. Whether the span is wired does not matter.
#[must_use]
pub fn margin(net: &PowerNet, span: usize, under: &Under<'_>) -> Option<f64> {
    lowest(net, span, under).map(|(margin, _)| margin)
}

/// [`margin`] and the place where it is.
pub(super) fn lowest(net: &PowerNet, span: usize, under: &Under<'_>) -> Option<(f64, Point)> {
    let span = net.spans.get(span)?;
    let from = net.poles.get(span.from.0)?;
    let to = net.poles.get(span.to.0)?;
    margin_between(
        (from, span.from.1),
        (to, span.to.1),
        span.class,
        under,
        f64::NEG_INFINITY,
    )
}

/// The place where the segments cross, as the share along each.
fn crossing(one: [[f64; 3]; 2], other: [[f64; 3]; 2]) -> Option<(f64, f64)> {
    let ([from, to], [start, end]) = (one, other);
    let (one_x, one_y) = (to[0] - from[0], to[2] - from[2]);
    let (other_x, other_y) = (end[0] - start[0], end[2] - start[2]);
    let across = one_x * other_y - one_y * other_x;
    if !(across.is_finite() && across.abs() > 1e-9) {
        return None;
    }
    let (dx, dy) = (start[0] - from[0], start[2] - from[2]);
    let share = (dx * other_y - dy * other_x) / across;
    let other_share = (dx * one_y - dy * one_x) / across;
    ((0.0..=1.0).contains(&share) && (0.0..=1.0).contains(&other_share))
        .then_some((share, other_share))
}

/// Two spans that cross: the margin to 1 m between them, the wire of a line of high voltage above the other's.
/// `None` if no two of their conductors cross on the map, if they share a pole, or if one has no wires.
#[must_use]
pub fn crossing_margin(net: &PowerNet, one: usize, another: usize) -> Option<f64> {
    crossing_lowest(net, one, another).map(|(margin, _)| margin)
}

/// [`crossing_margin`] and the place where it is.
pub(super) fn crossing_lowest(net: &PowerNet, one: usize, another: usize) -> Option<(f64, Point)> {
    let (first, second) = (net.spans.get(one)?, net.spans.get(another)?);
    let ends = |s: &Span| [s.from.0, s.to.0];
    if one == another
        || !(first.wired && second.wired)
        || ends(first).iter().any(|p| ends(second).contains(p))
    {
        return None;
    }
    let of = |s: &Span| {
        paired(
            net.poles.get(s.from.0)?,
            s.from.1,
            net.poles.get(s.to.0)?,
            s.to.1,
        )
    };
    let (one, other) = (of(first)?, of(second)?);
    let mut lowest: Option<(f64, Point)> = None;
    for wire in one {
        for &under in &other {
            let Some((share, under_share)) = crossing(wire, under) else {
                continue;
            };
            let [from, to] = wire;
            let [start, end] = under;
            let above = wire_height(from, to, first.class, share)
                - wire_height(start, end, second.class, under_share);
            let between = match first.class.cmp(&second.class) {
                std::cmp::Ordering::Equal => above.abs(),
                std::cmp::Ordering::Greater => above,
                std::cmp::Ordering::Less => -above,
            };
            let room = if between.is_nan() {
                f64::NEG_INFINITY
            } else {
                between - WIRES_APART_M
            };
            if lowest.is_none_or(|(l, _)| room < l) {
                let at = (
                    from[0] + share * (to[0] - from[0]),
                    from[2] + share * (to[2] - from[2]),
                );
                lowest = Some((room, at));
            }
        }
    }
    lowest
}

fn length(net: &PowerNet, span: &Span) -> f64 {
    net.poles
        .get(span.from.0)
        .zip(net.poles.get(span.to.0))
        .map_or(0.0, |(a, b)| (a.at.0 - b.at.0).hypot(a.at.1 - b.at.1))
}

pub(super) fn cross_cell(v: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to ±1e7: far inside i64"
    )]
    let c = (v.clamp(-1.0e7, 1.0e7) / CROSS_CELL_M).floor() as i64;
    c
}

/// The cells of the index that the box around the line from `a` to `b` covers, widened by `reach`.
pub(super) fn cells_along(a: Point, b: Point, reach: f64) -> impl Iterator<Item = (i64, i64)> {
    let range = move |p: f64, q: f64| {
        let low = cross_cell(p.min(q) - reach);
        let high = cross_cell(p.max(q) + reach).min(low + CROSS_CELLS_MAX);
        low..=high
    };
    range(a.0, b.0).flat_map(move |x| range(a.1, b.1).map(move |y| (x, y)))
}

/// The pairs of wired spans that come near each other on the map, the smaller index first.
pub(super) fn neighbouring(net: &PowerNet) -> BTreeSet<(usize, usize)> {
    let mut cells: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let mut pairs = BTreeSet::new();
    for (i, span) in net.spans.iter().enumerate().filter(|(_, s)| s.wired) {
        let Some((a, b)) = net.poles.get(span.from.0).zip(net.poles.get(span.to.0)) else {
            continue;
        };
        for cell in cells_along(a.at, b.at, arm_reach_m(span.class)) {
            let found = cells.entry(cell).or_default();
            pairs.extend(found.iter().map(|&other| (other, i)));
            found.push(i);
        }
    }
    pairs
}

/// The spans from the longest to the shortest, each with its place in that order. Spans whose lengths differ by
/// less than [`SAME_LENGTH_M`] are of one length, and there the earlier comes first.
fn ranks(net: &PowerNet, spans: BTreeSet<usize>) -> BTreeMap<usize, usize> {
    let mut sorted: Vec<(f64, usize)> = spans
        .into_iter()
        .filter_map(|i| Some((length(net, net.spans.get(i)?), i)))
        .collect();
    sorted.sort_by(|p, q| q.0.total_cmp(&p.0));
    // groups of one length, each in the order of the spans
    let mut first = f64::INFINITY;
    let mut group = 0_usize;
    let mut grouped: Vec<(usize, usize)> = sorted
        .into_iter()
        .map(|(long, i)| {
            if first - long >= SAME_LENGTH_M {
                (first, group) = (long, group + 1);
            }
            (group, i)
        })
        .collect();
    grouped.sort_unstable();
    grouped
        .into_iter()
        .enumerate()
        .map(|(rank, (_, i))| (i, rank))
        .collect()
}

/// Takes the wires of one of every two spans that cross less than 1 m apart: the one of the lower voltage, of two of
/// one class the shorter, of equally long ones the later. A span that lost its wires takes none from another.
fn unwire_crossing(net: &mut PowerNet) {
    let conflicts: Vec<(usize, usize)> = neighbouring(net)
        .into_iter()
        .filter(|&(a, b)| crossing_margin(net, a, b).is_some_and(|m| m < 0.0))
        .collect();
    let rank = ranks(net, conflicts.iter().flat_map(|&(a, b)| [a, b]).collect());
    // (whether the loser is of the lower voltage, its rank, the loser, the winner): a winner's own fate is settled
    // before it counts, and only a high voltage span loses to none of the lower ones
    let order = |i: usize| {
        let class = net.spans.get(i)?.class;
        Some((std::cmp::Reverse(class), *rank.get(&i)?))
    };
    let mut conflicts: Vec<(bool, usize, usize, usize)> = conflicts
        .into_iter()
        .filter_map(|(a, b)| {
            let (oa, ob) = (order(a)?, order(b)?);
            let (last, loser, winner) = if oa > ob { (oa, a, b) } else { (ob, b, a) };
            Some((last.0.0 == LineClass::Minor, last.1, loser, winner))
        })
        .collect();
    conflicts.sort_unstable();
    for (_, _, loser, winner) in conflicts {
        if net.spans.get(winner).is_some_and(|s| s.wired)
            && let Some(span) = net.spans.get_mut(loser)
        {
            span.wired = false;
        }
    }
}

/// One way of fixing a span.
#[derive(Debug, Clone, Copy)]
enum Fix {
    Move { tall: bool },
    Add { tall: bool },
    Tall,
}

/// The fixes in the order they are tried: all that keep spans at 90 m, then the moves that need up to 126 m.
const FIXES: [(Fix, f64); 7] = [
    (Fix::Move { tall: false }, SPAN_SOFT_M),
    (Fix::Add { tall: false }, SPAN_SOFT_M),
    (Fix::Tall, SPAN_SOFT_M),
    (Fix::Move { tall: true }, SPAN_SOFT_M),
    (Fix::Add { tall: true }, SPAN_SOFT_M),
    (Fix::Move { tall: false }, SPAN_MAX_M),
    (Fix::Move { tall: true }, SPAN_MAX_M),
];

/// Those of a span of high voltage: there is no taller tower, and at most one is added.
const TOWER_FIXES: [(Fix, f64); 2] = [
    (Fix::Move { tall: false }, TOWER_SPAN_M),
    (Fix::Add { tall: false }, TOWER_SPAN_M),
];

/// What a fix changes: the poles that are different afterwards, and the one it adds.
#[derive(Debug, Default)]
struct Change {
    poles: BTreeMap<usize, Pole>,
    added: Option<Pole>,
}

impl Change {
    /// The pole `n` after the change; the added one is the next after those of the net.
    fn pole<'a>(&'a self, net: &'a PowerNet, n: usize) -> Option<&'a Pole> {
        self.poles
            .get(&n)
            .or_else(|| net.poles.get(n))
            .or_else(|| self.added.as_ref().filter(|_| n == net.poles.len()))
    }
}

/// The two spans that span `span` becomes with the pole `n` in it.
fn split(span: &Span, n: usize) -> [Span; 2] {
    let (mut first, mut second) = (span.clone(), span.clone());
    first.to = (n, Arm::Main);
    second.from = (n, Arm::Main);
    [first, second]
}

/// A pole of the three-wire models that stand in a line, which may be exchanged for the taller one. A pole that
/// lines share at a joint keeps its model.
fn through(pole: &Pole) -> bool {
    !pole.joint
        && pole_model(&pole.model).is_some_and(|m| m.path == WOOD5.path || m.path == WOOD4_A.path)
}

/// A pole that may be moved along its line: one of [`through`] or a tower, not one that lines share.
fn moves(pole: &Pole) -> bool {
    through(pole) || !pole.joint && pole_model(&pole.model).is_some_and(|m| m.path == HV_TOWER.path)
}

struct Fixer<'a, 'u> {
    net: &'a mut PowerNet,
    under: &'a Under<'u>,
    places: Places<'u>,
    /// The spans of each pole.
    spans_of: Vec<Vec<usize>>,
    /// The ids of all poles.
    ids: BTreeSet<ObjectId>,
}

impl Fixer<'_, '_> {
    fn index(&mut self) {
        self.spans_of = vec![Vec::new(); self.net.poles.len()];
        for (i, span) in self.net.spans.iter().enumerate() {
            for end in [span.from.0, span.to.0] {
                if let Some(list) = self.spans_of.get_mut(end) {
                    list.push(i);
                }
            }
        }
    }

    /// Stands in a line, not at its end, a joint or the map edge.
    fn movable(&self, n: usize) -> bool {
        self.net.poles.get(n).is_some_and(moves)
            && self.spans_of.get(n).is_some_and(|s| s.len() == 2)
    }

    /// Turns the poles `which` of the change to their wires. Span `i` is split by the added pole, if there is one.
    fn face(&self, change: &mut Change, which: &[usize], i: usize) {
        let new = self.net.poles.len();
        for &n in which {
            let Some(mut pole) = change.pole(self.net, n).cloned() else {
                continue;
            };
            let halves = change
                .added
                .as_ref()
                .and_then(|_| self.net.spans.get(i))
                .map(|s| split(s, new));
            let own = self.spans_of.get(n).map_or(&[][..], Vec::as_slice);
            let spans: Vec<Span> = match &halves {
                Some(halves) if n == new => halves.to_vec(),
                _ => own
                    .iter()
                    .flat_map(|&s| match &halves {
                        Some(halves) if s == i => halves.to_vec(),
                        _ => self.net.spans.get(s).cloned().into_iter().collect(),
                    })
                    .collect(),
            };
            let wires: Vec<(Point, Arm, bool)> = spans
                .iter()
                .filter_map(|s| {
                    let (arm, other, ends_here) = if s.from.0 == n {
                        (s.from.1, s.to.0, false)
                    } else if s.to.0 == n {
                        (s.to.1, s.from.0, true)
                    } else {
                        return None;
                    };
                    Some((change.pole(self.net, other)?.at, arm, ends_here))
                })
                .collect();
            self.places.face(&mut pole, &wires);
            if n == new {
                change.added = Some(pole);
            } else if self.net.poles.get(n) != Some(&pole) {
                change.poles.insert(n, pole);
            }
        }
    }

    fn margin_of(&self, change: &Change, span: &Span, floor: f64) -> Option<f64> {
        let from = change.pole(self.net, span.from.0)?;
        let to = change.pole(self.net, span.to.0)?;
        margin_between(
            (from, span.from.1),
            (to, span.to.1),
            span.class,
            self.under,
            floor,
        )
        .map(|(margin, _)| margin)
    }

    /// The lowest margin of span `i` after the change (of its halves), if the change is good: span `i` high enough,
    /// and every other wired span it touches too, or, one that was too low before, no lower.
    fn judge(&self, change: &Change, i: usize) -> Option<f64> {
        let span = self.net.spans.get(i)?;
        let own = if change.added.is_some() {
            split(span, self.net.poles.len()).to_vec()
        } else {
            vec![span.clone()]
        };
        let mut lowest = f64::INFINITY;
        for half in &own {
            // below 0 the change is no good, however low it goes
            let m = self.margin_of(change, half, 0.0)?;
            if m < 0.0 {
                return None;
            }
            lowest = lowest.min(m);
        }
        let touched: BTreeSet<usize> = change
            .poles
            .keys()
            .flat_map(|&n| self.spans_of.get(n).into_iter().flatten().copied())
            .filter(|&s| s != i)
            .collect();
        for s in touched {
            let Some(other) = self.net.spans.get(s).filter(|o| o.wired) else {
                continue;
            };
            let Some(after) = self.margin_of(change, other, f64::NEG_INFINITY) else {
                continue;
            };
            if after < 0.0 {
                let before = self.margin_of(&Change::default(), other, f64::NEG_INFINITY)?;
                if before >= 0.0 || after < before - NOISE_M {
                    return None;
                }
            }
        }
        Some(lowest)
    }

    /// Puts the taller pole on both sides of span `i` into the change; false if one side may not have it, or both
    /// have it already.
    fn make_tall(&self, change: &mut Change, span: &Span) -> bool {
        let ends = [span.from.0, span.to.0];
        let mut changed = false;
        for n in ends {
            let Some(pole) = change.pole(self.net, n).filter(|p| through(p)) else {
                return false;
            };
            if pole.model != WOOD4_A.path {
                let mut tall = pole.clone();
                tall.model = WOOD4_A.path.to_string();
                change.poles.insert(n, tall);
                changed = true;
            }
        }
        changed
    }

    /// The first good move of one of the poles of span `i`, the smallest first.
    fn moved(&self, i: usize, tall: bool, limit_m: f64) -> Option<Change> {
        let span = self.net.spans.get(i)?;
        let ends = [(span.from.0, span.to.0), (span.to.0, span.from.0)];
        // bounded also for a span no line has
        let longest = match span.class {
            LineClass::Minor => SPAN_MAX_M,
            LineClass::High => TOWER_SPAN_M,
        };
        let low = length(self.net, span).min(longest);
        let step = step_m(span.class);
        let mut distance = step;
        while distance <= low / 3.0 {
            for (n, far) in ends {
                if !self.movable(n) {
                    continue;
                }
                let neighbours: Vec<usize> = self
                    .spans_of
                    .get(n)?
                    .iter()
                    .filter_map(|&s| self.net.spans.get(s))
                    .map(|s| if s.from.0 == n { s.to.0 } else { s.from.0 })
                    .collect();
                let towards =
                    std::iter::once(far).chain(neighbours.iter().copied().filter(|&m| m != far));
                for m in towards {
                    let (pole, other) = (self.net.poles.get(n)?, self.net.poles.get(m)?);
                    let (dx, dy) = (other.at.0 - pole.at.0, other.at.1 - pole.at.1);
                    let away = dx.hypot(dy);
                    if away.is_nan() || away <= 1e-9 {
                        continue;
                    }
                    let to = (
                        pole.at.0 + distance * dx / away,
                        pole.at.1 + distance * dy / away,
                    );
                    // no farther than a third of the span, nor of the one it moves into
                    if distance > low.min(away) / 3.0 || !self.places.free(n, to, limit_m) {
                        continue;
                    }
                    let mut moved = pole.clone();
                    (moved.at, moved.moved) = (to, true);
                    let mut change = Change::default();
                    change.poles.insert(n, moved);
                    if tall && !self.make_tall(&mut change, span) {
                        continue;
                    }
                    let mut turned = vec![n];
                    turned.extend(&neighbours);
                    self.face(&mut change, &turned, i);
                    if self.judge(&change, i).is_some() {
                        return Some(change);
                    }
                }
            }
            distance += step;
        }
        None
    }

    /// The id of a pole added to span `span`: named after its first pole, numbered where that name is taken.
    fn raised_id(&self, span: &Span) -> Option<ObjectId> {
        let first = self.net.poles.get(span.from.0)?;
        let last = first.id.feature.rsplit('/').next()?;
        let mut id = ObjectId {
            preset: POWER_PRESET.to_string(),
            feature: format!("way/{}/raised/{last}", span.way),
            slot: first.id.slot.saturating_add(1),
        };
        while self.ids.contains(&id) {
            id.slot = id.slot.checked_add(1)?;
        }
        Some(id)
    }

    /// The good added pole on span `i` that leaves the most room, the one nearest the middle among equals.
    fn added(&mut self, i: usize, tall: bool, limit_m: f64) -> Option<Change> {
        let span = self.net.spans.get(i)?.clone();
        let (a, b) = (span.from.0, span.to.0);
        let (from, to) = (self.net.poles.get(a)?.at, self.net.poles.get(b)?.at);
        let whole = length(self.net, &span);
        // bounded also for a span no line has; a tower may leave halves longer than 300 m of a longer span
        let (reach, limit_m, model) = match span.class {
            LineClass::Minor if tall => (whole.min(2.0 * SPAN_MAX_M), limit_m, &WOOD4_A),
            LineClass::Minor => (whole.min(2.0 * SPAN_MAX_M), limit_m, &WOOD5),
            LineClass::High => (whole.min(TOWER_REACH_M), limit_m.max(whole), &HV_TOWER),
        };
        let id = self.raised_id(&span)?;
        let new = self.net.poles.len();
        let mut best: Option<(f64, f64, Change)> = None;
        let step = step_m(span.class);
        let mut along = step;
        while along < reach {
            let t = along / whole;
            let at = (from.0 + t * (to.0 - from.0), from.1 + t * (to.1 - from.1));
            let off_middle = (along - whole / 2.0).abs();
            along += step;
            if !self.places.free_between(a, b, model, at, limit_m) {
                continue;
            }
            let mut change = Change {
                added: Some(Pole {
                    id: id.clone(),
                    at,
                    yaw: 0.0,
                    model: model.path.to_string(),
                    class: span.class,
                    foot_m: 0.0,
                    added: true,
                    moved: false,
                    joint: false,
                }),
                ..Change::default()
            };
            if tall && !self.make_tall(&mut change, &span) {
                continue;
            }
            self.face(&mut change, &[new, a, b], i);
            let Some(room) = self.judge(&change, i) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|(r, o, _)| room.total_cmp(r).then(o.total_cmp(&off_middle)).is_gt())
            {
                best = Some((room, off_middle, change));
            }
        }
        best.map(|(_, _, change)| change)
    }

    fn attempt(&mut self, i: usize, fix: Fix, limit_m: f64) -> Option<Change> {
        match fix {
            Fix::Move { tall } => self.moved(i, tall, limit_m),
            Fix::Add { tall } => self.added(i, tall, limit_m),
            Fix::Tall => {
                let span = self.net.spans.get(i)?;
                let mut change = Change::default();
                (self.make_tall(&mut change, span) && self.judge(&change, i).is_some())
                    .then_some(change)
            }
        }
    }

    /// Takes the change into the net; the number of spans that span `i` is now.
    fn apply(&mut self, change: Change, i: usize) -> usize {
        for (n, pole) in change.poles {
            if let Some(slot) = self.net.poles.get_mut(n) {
                if slot.at != pole.at {
                    self.places.moved(n, pole.at);
                }
                *slot = pole;
            }
        }
        let (Some(pole), Some(span)) = (change.added, self.net.spans.get(i).cloned()) else {
            return 1;
        };
        let [first, second] = split(&span, self.net.poles.len());
        if let Some(slot) = self.net.spans.get_mut(i) {
            *slot = first;
        }
        self.net.spans.insert(i + 1, second);
        self.places.added(&pole, span.from.0, span.to.0);
        self.ids.insert(pole.id.clone());
        self.net.poles.push(pole);
        self.index();
        2
    }
}

/// Fixes every span whose wires hang too low (design 5.5), each in its order, once. Tried on the poles as they are,
/// the first that helps is kept: one of the two poles moves along the line, a pole is added, both become the taller
/// one, a move or an added pole with the taller ones; a span of high voltage is moved or gets one tower more. A fix
/// leaves the span and every other span it touches high enough; one that was too low before may stay so, but no
/// lower, and has its own turn. What cannot be fixed gets no wires. Then of every two spans that cross less than 1 m
/// apart one loses its wires: that of the lower voltage, else the shorter one.
///
/// An added pole goes to the end of [`PowerNet::poles`]; its two spans take the place of the one it divides. Spans
/// without wires, and poles without conductors, are left as they are.
pub fn fix_heights(net: &mut PowerNet, ground: &PoleGround<'_>, under: &Under<'_>) {
    let places = Places::new(net, ground);
    let ids = net.poles.iter().map(|p| p.id.clone()).collect();
    let mut fixer = Fixer {
        net,
        under,
        places,
        spans_of: Vec::new(),
        ids,
    };
    fixer.index();
    let mut i = 0;
    // an added pole makes one span into two, which are high enough
    while i < fixer.net.spans.len() {
        let low = fixer.net.spans.get(i).is_some_and(|s| s.wired)
            && margin(fixer.net, i, under).is_some_and(|m| m < 0.0);
        let mut done = 1;
        if low {
            let tries: &[(Fix, f64)] = match fixer.net.spans.get(i).map(|s| s.class) {
                Some(LineClass::High) => &TOWER_FIXES,
                _ => &FIXES,
            };
            let change = tries
                .iter()
                .find_map(|&(fix, limit_m)| fixer.attempt(i, fix, limit_m));
            match change {
                Some(change) => done = fixer.apply(change, i),
                None => {
                    if let Some(span) = fixer.net.spans.get_mut(i) {
                        span.wired = false;
                    }
                }
            }
        }
        i += done;
    }
    unwire_crossing(fixer.net);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edge_of_a_lot_is_the_lot() {
        let surroundings = Surroundings {
            lines: Vec::new(),
            kept: vec![KeptShape {
                kind: KeepKind::Lot,
                outline: Outline::Ring {
                    outer: vec![(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)],
                    holes: Vec::new(),
                },
                trees_m: 1.0,
                bushes_m: 1.0,
                way: None,
                crown_air_m: None,
            }],
        };
        let heightmap = Heightmap {
            size: 2,
            cell_m: 50.0,
            h: vec![0.0; 4],
        };
        let ground = PoleGround {
            surroundings: &surroundings,
            heightmap: &heightmap,
            map_size_m: 100.0,
            scale_h: 1.0,
        };
        let under = Under::new(&ground, &[]);
        let (_, need) = under.need((20.3, 15.0));
        assert!((need - ROAD_M).abs() < 1e-9);
        assert_eq!(under.name((20.3, 15.0), need), "a lot");
    }
}
