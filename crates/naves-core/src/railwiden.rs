// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later
//! Widening of tight railway curves before the fit (ruling R18).
//!
//! A railway line whose curve is tighter than the tightest arc of its track set cannot be laid with that set: the
//! fit strays from the line and the stretch is left out. Before the fit, such a line is widened toward the
//! **outside** of the bend to the radius of the set's tightest arc (the radius of the ports of the arc piece:
//! chord over twice the sine of half the turn, never a constant), by the widening pass of the road smoothing
//! ([`crate::smooth::widen_line`]). The first and last point of a stretch (a switch, a crossing at a shared node, the end of a
//! bridge, the cut at the map edge) are held. The widened line replaces the OpenStreetMap line of the stretch for the
//! fit and for the bed and the earthwork. A stretch whose bend cannot be widened to the radius (an end too close to the
//! bend) is left as it is: the fallbacks of the fit apply (the small set for a spur or industrial line, then `rail_gap`).

use crate::catalog::{Family, PieceCatalog};
use crate::roadfit::rail_pieces;
use crate::roadnet::Stretch;
use crate::roadplace::{RailLine, place_rail_lines_strict};
use crate::smooth::{WidenOptions, widen_line};
use std::collections::{BTreeMap, BTreeSet};

/// The radii a curve is widened to, as multiples of the tightest arc of the set, the smallest first (the least move, the fewest
/// arcs). The first that the widening reaches for every curve of a stretch is tried by the fit; one that the fit cannot follow
/// (a curve is followed by arcs of a few radii only, and the widening is not exact) gives way to the next. The last, 0.97, is
/// the smallest: a curve may end up widened to **at least 0.97 times the radius of the tightest arc** (the solver reaches a
/// target within 1 %), the remaining 3 % taken by the lateral tolerance of the fit (1 m).
pub const RAIL_WIDEN_MARGINS: [f64; 6] = [1.0, 1.05, 1.1, 1.15, 1.25, 0.97];

/// A line without a sample tighter than this multiple of the tightest arc is not widened at all, so that a line that was
/// widened is left as it is when it is looked at again (the widened lines are at least 0.97 x 0.99 of the radius).
const RAIL_WIDEN_FLOOR: f64 = 0.96;

/// What the widening did to the stretches of a railway.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RailWidenReport {
    /// How many curves (tight zones) were widened to their radius.
    pub curves: usize,
    /// How many curves could not be widened to the radius; their stretches were left as they are.
    pub unreached: usize,
    /// The furthest any point of a widened line lies from the line of OpenStreetMap, in metres.
    pub max_move_m: f64,
}

/// The radius of the tightest arc of a rail set in metres (chord over twice the sine of half the turn of the arc's ports),
/// `None` if the set has no arc.
#[must_use]
pub fn min_rail_radius(catalog: &PieceCatalog, family: Family) -> Option<f64> {
    rail_pieces(catalog, family)
        .iter()
        .filter(|p| p.kind == crate::catalog::PieceKind::Arc)
        .filter_map(|p| {
            let half_turn = p.heading_change().abs() / 2.0;
            (half_turn.sin() > 1e-9).then(|| p.chord() / (2.0 * half_turn.sin()))
        })
        .filter(|r| r.is_finite() && *r > 0.0)
        .min_by(f64::total_cmp)
}

/// One way a stretch may be widened: its line and what that cost.
#[derive(Debug, Clone)]
struct Candidate {
    points: Vec<(f64, f64)>,
    zones: usize,
    max_move_m: f64,
}

/// What the stretches' lines may be, best first: widened outward to each of `margins` (a multiple of the set's tightest arc)
/// where every tight zone reaches that radius, then the same where the widening may also cut an open corner inward (as the
/// roads' widening does; only where the outward one cannot reach), and the line of OpenStreetMap last. `hold` says which
/// ends of the stretch keep their heading (the ones where a stretch of a line joins pose to pose). The second is `Some` with the
/// number of zones that could not be widened where none of the radii is reached for a stretch that has a tight curve.
fn candidates(
    catalog: &PieceCatalog,
    s: &Stretch,
    margins: &[f64],
    hold: (bool, bool),
) -> (Vec<Candidate>, Option<usize>) {
    let original = Candidate {
        points: s.points.clone(),
        zones: 0,
        max_move_m: 0.0,
    };
    let Some(minimum) = min_rail_radius(catalog, s.family) else {
        return (vec![original], None);
    };
    let options = |inward_ok, hold: (bool, bool)| WidenOptions {
        hold_start_heading: hold.0,
        hold_end_heading: hold.1,
        inward_ok,
    };
    // nothing is tighter than the floor: nothing to widen (and a widened line is not widened again)
    if widen_line(
        &s.points,
        minimum * RAIL_WIDEN_FLOOR,
        &|_| false,
        options(false, hold),
    )
    .is_none_or(|w| w.zones == 0)
    {
        return (vec![original], None);
    }
    // the heading held where a stretch joins another pose to pose, and failing that free ends, whose heading is then looked at
    let mut variants = vec![hold];
    if hold != (false, false) {
        variants.push((false, false));
    }
    let mut out = Vec::new();
    // widened lines whose heading at a joined end moved: the last choice before the line of OpenStreetMap (a kink there is
    // reported as `rail_kink`, which beats a stretch left out)
    let mut bent = Vec::new();
    let mut unreached = None;
    for inward_ok in [false, true] {
        for &margin in margins {
            for &variant in &variants {
                let Some(widened) = widen_line(
                    &s.points,
                    minimum * margin,
                    &|_| false,
                    options(inward_ok, variant),
                ) else {
                    continue;
                };
                if widened.zones == 0 {
                    continue;
                }
                if widened.reached == widened.zones {
                    let kept = heading_kept(&s.points, &widened.line, hold);
                    let list = if kept { &mut out } else { &mut bent };
                    list.push(Candidate {
                        points: widened.line,
                        zones: widened.zones,
                        max_move_m: widened.max_move_m,
                    });
                } else {
                    unreached = Some(widened.zones - widened.reached);
                }
            }
        }
    }
    out.extend(bent);
    let unreached = if out.is_empty() { unreached } else { None };
    out.push(original);
    (out, unreached)
}

/// The largest change of heading at an end where a stretch joins another pose to pose that a widened line may have, in degrees
/// (the kink the checks tolerate, [`crate::roadfit::KINK_TOLERATED_DEG`]).
const HEADING_KEPT_DEG: f64 = crate::roadfit::KINK_TOLERATED_DEG;

/// The heading of the line at its start or end: the direction over the first (last) 2 m.
fn end_heading(points: &[(f64, f64)], at_start: bool) -> Option<f64> {
    let ordered: Vec<(f64, f64)> = if at_start {
        points.to_vec()
    } else {
        points.iter().rev().copied().collect()
    };
    let first = *ordered.first()?;
    let far = ordered
        .iter()
        .find(|p| (p.0 - first.0).hypot(p.1 - first.1) >= 2.0)?;
    Some((far.0 - first.0).atan2(far.1 - first.1))
}

/// Whether the widened line has the heading of the original at each end in `hold` (within [`HEADING_KEPT_DEG`]).
fn heading_kept(original: &[(f64, f64)], widened: &[(f64, f64)], hold: (bool, bool)) -> bool {
    [(hold.0, true), (hold.1, false)]
        .into_iter()
        .filter(|(held, _)| *held)
        .all(|(_, at_start)| {
            match (
                end_heading(original, at_start),
                end_heading(widened, at_start),
            ) {
                (Some(a), Some(b)) => {
                    let turn = (b - a + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
                        - std::f64::consts::PI;
                    turn.to_degrees().abs() <= HEADING_KEPT_DEG
                }
                _ => true,
            }
        })
}

/// Whether `s` is widened at all.
fn widenable(s: &Stretch, skip: &dyn Fn(&Stretch) -> bool) -> bool {
    !(skip(s) || s.bridge || s.tunnel || !Family::RAILS.contains(&s.family))
}

/// How far a road may lie from a stretch and still be looked at for the crossings of its candidates, in metres: more
/// than a widening ever moves a line.
const ROAD_NEAR_M: f64 = 40.0;

/// The extent of a line: the smallest and the largest x and y of its points.
fn bounds(points: &[(f64, f64)]) -> (f64, f64, f64, f64) {
    points
        .iter()
        .fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, p| {
            (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
        })
}

/// The indices of those of `roads` that lie within [`ROAD_NEAR_M`] of `own` ([`bounds`]): the only roads
/// [`without_new_crossings`] reads, so the only ones the key of a widening has to carry.
fn near_roads(own: (f64, f64, f64, f64), roads: &[Vec<(f64, f64)>]) -> Vec<usize> {
    roads
        .iter()
        .enumerate()
        .filter(|(_, road)| {
            let b = bounds(road);
            !(b.0 > own.2 + ROAD_NEAR_M
                || own.0 > b.2 + ROAD_NEAR_M
                || b.1 > own.3 + ROAD_NEAR_M
                || own.1 > b.3 + ROAD_NEAR_M)
        })
        .map(|(index, _)| index)
        .collect()
}

/// `list` without the candidates (all but the last, the line of OpenStreetMap) whose widened line crosses a road a different
/// number of times than the OpenStreetMap line of `stretch` does: a widened curve must not cut across a road that runs
/// beside the rail, nor leave one that the rail really crosses. `roads` are the lines of the roads.
fn without_new_crossings(
    list: Vec<Candidate>,
    stretch: &Stretch,
    roads: &[Vec<(f64, f64)>],
) -> Vec<Candidate> {
    let near: Vec<&Vec<(f64, f64)>> = near_roads(bounds(&stretch.points), roads)
        .into_iter()
        .filter_map(|index| roads.get(index))
        .collect();
    if near.is_empty() {
        return list;
    }
    let osm: Vec<usize> = near
        .iter()
        .map(|road| crate::roadnet::lines_cross_at(road, &stretch.points).len())
        .collect();
    let final_one = list.len().saturating_sub(1);
    let crosses_alike = |candidate: &Candidate| {
        near.iter().zip(&osm).all(|(road, &count)| {
            crate::roadnet::lines_cross_at(road, &candidate.points).len() == count
        })
    };
    let alike: Vec<bool> = list.iter().map(crosses_alike).collect();
    // when no widened candidate passes, the stretch keeps them all (the line of OpenStreetMap alone cannot be fitted on a
    // tight curve, and the track would be lost): a crossing it makes is then dropped by the join and reported
    if !alike.iter().take(final_one).any(|&ok| ok) {
        return list;
    }
    list.into_iter()
        .zip(alike)
        .enumerate()
        .filter(|(i, (_, ok))| *i == final_one || *ok)
        .map(|(_, (candidate, _))| candidate)
        .collect()
}

/// The most rounds of [`place_widened_rails`] (each moves the stretches that were left out to their next line).
const ROUNDS: usize = 30;

/// A line as a key compares it: the bit patterns of its points, so that a key is exact and never a tolerance.
type LineBits = Vec<(u64, u64)>;

/// The numbers of `points`, bit for bit.
fn line_bits(points: &[(f64, f64)]) -> LineBits {
    points
        .iter()
        .map(|&(x, y)| (x.to_bits(), y.to_bits()))
        .collect()
}

/// Everything the widening of one stretch reads, so that a stretch whose inputs did not change is not widened again: the
/// stretch's id (its alternative line is looked up by it), its family and whether it is a bridge or a tunnel (what
/// [`widenable`] and [`min_rail_radius`] read), whether it may be widened at all (the result of [`widenable`], so that a
/// switch the build changes misses too), the node of each end and whether the heading is held there (the degree the fit
/// works out), its line, the radius of the tightest arc of its set, the line of its alternative and the lines of the roads
/// near it (the only ones [`without_new_crossings`] reads).
///
/// Every number is in its bit pattern: two lines are the same for the widening or they are not. A road that moved far
/// from the stretch, or a sample no field of the key makes a difference for, is a hit all the same.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct WidenKey {
    /// The id of the stretch, which the line of its alternative is looked up by.
    id: String,
    /// Its surface.
    family: Family,
    /// Whether it is a bridge.
    bridge: bool,
    /// Whether it is a tunnel.
    tunnel: bool,
    /// Whether it may be widened at all ([`widenable`]).
    widenable: bool,
    /// The node at its start and at its end.
    ends: (i64, i64),
    /// Whether the heading is held at its start and at its end.
    joined: (bool, bool),
    /// Its line, as the bit patterns of map metres.
    points: LineBits,
    /// The radius of the tightest arc of its set ([`min_rail_radius`]), as a bit pattern.
    radius: Option<u64>,
    /// The line of its alternative ([`place_widened_rails_with`]), if it has one.
    alternative: Option<LineBits>,
    /// The lines of the roads near it, in the order of the roads they come from.
    roads: Vec<LineBits>,
}

impl WidenKey {
    /// The key of the widening of `s`, which `widenable` says may be widened or not, with the heading held where `joined`
    /// says, the line of its `alternative` and the lines of `roads`.
    fn of(
        catalog: &PieceCatalog,
        s: &Stretch,
        widenable: bool,
        joined: (bool, bool),
        alternative: Option<&Vec<(f64, f64)>>,
        roads: &[Vec<(f64, f64)>],
    ) -> WidenKey {
        // the roads near either line: the widening of the alternative reads the ones near it as well
        let mut near = near_roads(bounds(&s.points), roads);
        if let Some(line) = alternative {
            near.extend(near_roads(bounds(line), roads));
            near.sort_unstable();
            near.dedup();
        }
        let near: Vec<LineBits> = near
            .into_iter()
            .filter_map(|index| roads.get(index))
            .map(|road| line_bits(road))
            .collect();
        WidenKey {
            id: s.id.clone(),
            family: s.family,
            bridge: s.bridge,
            tunnel: s.tunnel,
            widenable,
            ends: (s.start, s.end),
            joined,
            points: line_bits(&s.points),
            radius: min_rail_radius(catalog, s.family).map(f64::to_bits),
            alternative: alternative.map(|line| line_bits(line)),
            roads: near,
        }
    }
}

/// What the curves of one line may be widened to, before the crossings of the roads take their candidates out: the inputs of
/// [`candidates`], which are the radius of the tightest arc of the set (all of what `catalog` and the family contribute), the
/// line and the ends whose heading is held.
///
/// The roads are no input of it, and the crossing filter ([`without_new_crossings`]) is cheap next to the widening of a
/// curve: a fit that only moved a road beside the track asks for the same curves again, and gets them ([`WidenCache`]).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CandidatesKey {
    /// The radius of the tightest arc of the set ([`min_rail_radius`]), as a bit pattern.
    radius: Option<u64>,
    /// The line, as the bit patterns of map metres.
    points: LineBits,
    /// Whether the heading is held at its start and at its end.
    joined: (bool, bool),
}

/// The candidate searches of one build, by what they read: the widening of a curve is the expensive part of a widening, and a
/// fit that only moved a road beside the stretch asks for the same curves again.
#[derive(Debug, Default)]
struct CandidatesCache {
    /// The lines of each stretch the fit may widen, before the crossing filter, with the zones no radius reached.
    made: BTreeMap<CandidatesKey, (Vec<Candidate>, Option<usize>)>,
    /// How many candidate searches the fits asked for, and how many of those the cache held.
    calls: u64,
    hits: u64,
}

impl CandidatesCache {
    /// [`candidates`] for the line of `s` (of a set whose tightest arc `catalog` and `s.family` give), the search that a fit
    /// that only moved a road does not make again.
    fn of(
        &mut self,
        catalog: &PieceCatalog,
        s: &Stretch,
        joined: (bool, bool),
    ) -> (Vec<Candidate>, Option<usize>) {
        let key = CandidatesKey {
            radius: min_rail_radius(catalog, s.family).map(f64::to_bits),
            points: line_bits(&s.points),
            joined,
        };
        self.calls = self.calls.saturating_add(1);
        if let Some(made) = self.made.get(&key) {
            self.hits = self.hits.saturating_add(1);
            return made.clone();
        }
        let made = candidates(catalog, s, &RAIL_WIDEN_MARGINS, joined);
        self.made.insert(key, made.clone());
        made
    }

    /// `(calls, hits)`: how many candidate searches the fits asked for, and how many of those the cache held.
    fn counts(&self) -> (u64, u64) {
        (self.calls, self.hits)
    }
}

/// What the widening of one stretch came to.
#[derive(Debug, Clone)]
struct Widened {
    /// The lines the stretch may be fitted on, best first ([`candidates`] and [`without_new_crossings`]): none at all for a
    /// stretch that may not be widened.
    options: Vec<Candidate>,
    /// How many of its curves no radius of [`RAIL_WIDEN_MARGINS`] reached.
    unreached: usize,
}

/// The widening of `s` — the body of the `fn.railwiden.widen_stretch` span — for a stretch whose [`WidenKey`] the cache
/// does not hold: the lines it may be fitted on and what was not reached. `joined` is where the heading is held, `roads`
/// the lines of the roads.
fn widen_stretch(
    catalog: &PieceCatalog,
    s: &Stretch,
    widenable: bool,
    joined: (bool, bool),
    alternative: Option<&Vec<(f64, f64)>>,
    roads: &[Vec<(f64, f64)>],
    curves: &mut CandidatesCache,
) -> Widened {
    if !widenable {
        // a line that is not widened is fitted as it is. Where it has an alternative — the line of OpenStreetMap of a line an
        // earlier fit chose, given when the track is fitted again — the widenings of that come after it, so that a stretch its
        // chosen line no longer carries (the track before it ends elsewhere now) is not lost: the fit falls back to them
        let fallback =
            alternative.filter(|_| !(s.bridge || s.tunnel || !Family::RAILS.contains(&s.family)));
        let Some(line) = fallback else {
            return Widened {
                options: Vec::new(),
                unreached: 0,
            };
        };
        let mut other = s.clone();
        other.points.clone_from(line);
        let (list, _) = curves.of(catalog, &other, joined);
        let mut options = vec![Candidate {
            points: s.points.clone(),
            zones: 0,
            max_move_m: 0.0,
        }];
        options.extend(without_new_crossings(list, &other, roads));
        return Widened {
            options,
            unreached: 0,
        };
    }
    let (list, unreached) = curves.of(catalog, s, joined);
    let unreached = unreached.unwrap_or(0);
    let mut options = without_new_crossings(list, s, roads);
    // the lines of the alternative, after every candidate of the moved line
    if let Some(line) = alternative {
        let mut other = s.clone();
        other.points.clone_from(line);
        let (list, _) = curves.of(catalog, &other, joined);
        options.extend(without_new_crossings(list, &other, roads));
    }
    Widened { options, unreached }
}

/// The widenings of one build, so that a stretch whose inputs did not change is not widened again: the corridor step fits
/// the railway up to eleven times and every fit widens every stretch (plan Task 16, part B2).
///
/// The build makes one of these and hands it to every fit of the step; nothing outlives the build and nothing is global.
/// The key of a widening is exact — every number it holds as its bit pattern — so a hit is the widening the fit would have
/// made, bit for bit.
#[derive(Debug, Default)]
pub struct WidenCache {
    widenings: BTreeMap<WidenKey, Widened>,
    curves: CandidatesCache,
    calls: u64,
    hits: u64,
}

impl WidenCache {
    /// An empty cache: no stretch is widened yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `(calls, hits)`: how many widenings the fits asked for and how many of those the cache held, which is what the hit
    /// rate of the fits of a build is made of.
    #[must_use]
    pub fn counts(&self) -> (u64, u64) {
        (self.calls, self.hits)
    }

    /// `(calls, hits)` of the candidate searches alone: the widenings of the curves, which a fit that only moved a road
    /// beside the track gets from the cache although the widening itself is made again (the roads decide what may be fitted).
    #[must_use]
    pub fn curve_counts(&self) -> (u64, u64) {
        self.curves.counts()
    }

    /// What the widening of the stretch whose key is `key` came to. `widen` is asked only where the cache holds nothing for
    /// the key, and its answer is kept for the fits that follow.
    fn widening_of(
        &mut self,
        key: WidenKey,
        widen: impl FnOnce(&mut CandidatesCache) -> Widened,
    ) -> Widened {
        self.calls = self.calls.saturating_add(1);
        if let Some(widened) = self.widenings.get(&key) {
            self.hits = self.hits.saturating_add(1);
            return widened.clone();
        }
        let widened = widen(&mut self.curves);
        self.widenings.insert(key, widened.clone());
        widened
    }
}

/// Widens the tight curves of the stretches that `skip_widen` does not name (a trackbed, a bridge, a tunnel are never widened)
/// to the radius of the tightest arc of their set, the ends of a stretch held in position and heading, and fits the track
/// ([`place_rail_lines_strict`]; `strict_nodes` are the nodes where a stretch must close exactly). A stretch that is left out is
/// tried again on its next line (the next radius of [`RAIL_WIDEN_MARGINS`], finally the line of OpenStreetMap), as the
/// widening that the fit can follow depends on the curve; a stretch is never moved back to an earlier line, and one that is
/// still left out after the last round keeps the line it was tried on last (it is not counted as widened).
///
/// Returns the stretches as they were fitted (with the widened lines, in the order they came), the lines and what was widened.
/// A line that was widened comes back unchanged when it is given again.
#[must_use]
pub fn place_widened_rails(
    catalog: &PieceCatalog,
    stretches: &[Stretch],
    small_ok: &dyn Fn(&Stretch) -> bool,
    skip_widen: &dyn Fn(&Stretch) -> bool,
    skip: &dyn Fn(&Stretch) -> bool,
    strict_nodes: &BTreeSet<i64>,
    roads: &[Vec<(f64, f64)>],
) -> (Vec<Stretch>, Vec<RailLine>, RailWidenReport) {
    place_widened_rails_with(
        catalog,
        stretches,
        &BTreeMap::new(),
        small_ok,
        skip_widen,
        skip,
        strict_nodes,
        roads,
        &mut WidenCache::new(),
    )
}

/// [`place_widened_rails`] where a stretch may have an `alternative` line (by its id): the lines it is tried on after every
/// candidate of its own line has failed in the fit. The build gives the line of OpenStreetMap of a stretch that was moved away
/// from a road, so that the track is kept (and the clearance reported as short) where no track can follow the moved line. A
/// stretch that `skip_widen` names keeps its own line as its first and only own candidate, and an alternative of it (one that
/// is no bridge or tunnel of a rail set) adds the widenings of the alternative after it: a placement that fits the lines an
/// earlier fit chose again does not widen them a second time, and falls back to the line of OpenStreetMap where one of them no
/// longer fits.
///
/// `widen` is the cache of the widenings: a stretch whose inputs did not change is not widened again
/// ([`WidenCache`]). A single fit makes a cache of its own; the corridor step hands the same one to every fit it makes.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the arguments of place_widened_rails, the alternative lines and the cache"
)]
pub fn place_widened_rails_with(
    catalog: &PieceCatalog,
    stretches: &[Stretch],
    alternatives: &BTreeMap<String, Vec<(f64, f64)>>,
    small_ok: &dyn Fn(&Stretch) -> bool,
    skip_widen: &dyn Fn(&Stretch) -> bool,
    skip: &dyn Fn(&Stretch) -> bool,
    strict_nodes: &BTreeSet<i64>,
    roads: &[Vec<(f64, f64)>],
    widen: &mut WidenCache,
) -> (Vec<Stretch>, Vec<RailLine>, RailWidenReport) {
    let _span = tracing::debug_span!("fn.railwiden.place_widened_rails_with").entered();
    let mut report = RailWidenReport::default();
    let mut options: Vec<Vec<Candidate>> = Vec::new();
    // how many placed stretches meet at each node: the heading is held where it is two (the stretches of a line join pose to
    // pose there); at a switch, the end of a line or a cut at the edge of the map it is not
    let mut degree: std::collections::BTreeMap<i64, usize> = std::collections::BTreeMap::new();
    for s in stretches.iter().filter(|s| !skip(s)) {
        *degree.entry(s.start).or_default() += 1;
        *degree.entry(s.end).or_default() += 1;
    }
    let joined = |node: i64| degree.get(&node) == Some(&2);
    for s in stretches {
        let _stretch =
            tracing::debug_span!("fn.railwiden.widen_stretch", stretch = %s.id).entered();
        // the widening of a stretch is redone only where something it reads changed: the step fits the railway up to
        // eleven times, and the fits differ in one group's lines, not in the whole railway's
        let widenable = widenable(s, skip_widen);
        let hold = (joined(s.start), joined(s.end));
        let alternative = alternatives.get(&s.id);
        let key = WidenKey::of(catalog, s, widenable, hold, alternative, roads);
        let widened = widen.widening_of(key, |curves| {
            widen_stretch(catalog, s, widenable, hold, alternative, roads, curves)
        });
        report.unreached += widened.unreached;
        options.push(widened.options);
    }
    let mut chosen: Vec<usize> = vec![0; stretches.len()];
    let build = |chosen: &[usize]| -> Vec<Stretch> {
        stretches
            .iter()
            .zip(&options)
            .zip(chosen)
            .map(|((s, list), &c)| {
                let mut s = s.clone();
                if let Some(candidate) = list.get(c) {
                    s.points.clone_from(&candidate.points);
                }
                s
            })
            .collect()
    };
    let mut current = build(&chosen);
    let mut lines = place_rail_lines_strict(catalog, &current, small_ok, skip, strict_nodes);
    for _ in 0..ROUNDS {
        let mut moved = false;
        for line in &lines {
            if line.outcome.is_ok() {
                continue;
            }
            if let Some(i) = stretches.iter().position(|s| s.id == line.stretch)
                && let (Some(c), Some(list)) = (chosen.get_mut(i), options.get(i))
                && *c + 1 < list.len()
            {
                *c += 1;
                moved = true;
            }
        }
        if !moved {
            break;
        }
        current = build(&chosen);
        lines = place_rail_lines_strict(catalog, &current, small_ok, skip, strict_nodes);
    }
    // only a stretch that carries track counts: one that is left out after the last round is not a widened curve
    for ((list, &c), s) in options.iter().zip(&chosen).zip(stretches) {
        let placed = lines.iter().any(|l| l.stretch == s.id && l.outcome.is_ok());
        if let Some(candidate) = list.get(c).filter(|_| placed) {
            report.curves += candidate.zones;
            report.max_move_m = report.max_move_m.max(candidate.max_move_m);
        }
    }
    (current, lines, report)
}
