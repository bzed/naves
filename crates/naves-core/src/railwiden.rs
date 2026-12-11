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
use crate::roadplace::{RailLine, place_rail_lines};
use crate::smooth::widen_line;

/// The radii a curve is widened to, as multiples of the tightest arc of the set, the smallest first (the least move, the fewest
/// arcs). The first that the widening reaches for every curve of a stretch is tried by the fit; one that the fit cannot follow
/// (a curve is followed by arcs of a few radii only, and the widening is not exact) gives way to the next.
pub const RAIL_WIDEN_MARGINS: [f64; 6] = [1.0, 1.05, 1.1, 1.15, 1.25, 0.97];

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

/// What the stretches' lines may be, best first: widened to each of `margins` (a multiple of the set's tightest arc) where every
/// tight zone reaches that radius, and the line of OpenStreetMap last. The second is `Some` with the number of zones that
/// could not be widened where none of the radii is reached for a stretch that has a tight curve.
fn candidates(
    catalog: &PieceCatalog,
    s: &Stretch,
    margins: &[f64],
) -> (Vec<Candidate>, Option<usize>) {
    let original = Candidate {
        points: s.points.clone(),
        zones: 0,
        max_move_m: 0.0,
    };
    let Some(minimum) = min_rail_radius(catalog, s.family) else {
        return (vec![original], None);
    };
    let mut out = Vec::new();
    let mut unreached = None;
    for &margin in margins {
        let Some(widened) = widen_line(&s.points, minimum * margin, &|_| false) else {
            break;
        };
        if widened.zones == 0 {
            break;
        }
        if widened.reached == widened.zones {
            out.push(Candidate {
                points: widened.line,
                zones: widened.zones,
                max_move_m: widened.max_move_m,
            });
        } else {
            unreached = Some(widened.zones - widened.reached);
        }
    }
    let unreached = if out.is_empty() { unreached } else { None };
    out.push(original);
    (out, unreached)
}

/// Whether `s` is widened at all.
fn widenable(s: &Stretch, skip: &dyn Fn(&Stretch) -> bool) -> bool {
    !(skip(s) || s.bridge || s.tunnel || !Family::RAILS.contains(&s.family))
}

/// Widens the tight curves of the `stretches` that `skip` does not name (trackbeds, tunnels, bridges) to the radius of the
/// tightest arc of their set, to the first of [`RAIL_WIDEN_MARGINS`] that every curve of a stretch reaches; see the module.
/// Returns what was done.
pub fn widen_rail_curves(
    catalog: &PieceCatalog,
    stretches: &mut [Stretch],
    skip: &dyn Fn(&Stretch) -> bool,
) -> RailWidenReport {
    let mut report = RailWidenReport::default();
    for s in stretches.iter_mut() {
        if !widenable(s, skip) {
            continue;
        }
        let (mut options, unreached) = candidates(catalog, s, &RAIL_WIDEN_MARGINS);
        report.unreached += unreached.unwrap_or(0);
        if let Some(first) = options.drain(..).next()
            && first.zones > 0
        {
            report.curves += first.zones;
            report.max_move_m = report.max_move_m.max(first.max_move_m);
            s.points = first.points;
        }
    }
    report
}

/// The most rounds of [`place_widened_rails`] (each moves the stretches that were left out to their next line).
const ROUNDS: usize = 7;

/// Widens the tight curves of `stretches` (see [`widen_rail_curves`]) and fits the track ([`place_rail_lines`]); a stretch that
/// is left out is tried again on its next line (a smaller radius, finally the line of OpenStreetMap), as the widening that
/// the fit can follow depends on the curve. Returns the stretches as they were fitted (widened), the lines and what was widened.
#[must_use]
pub fn place_widened_rails(
    catalog: &PieceCatalog,
    stretches: &[Stretch],
    small_ok: &dyn Fn(&Stretch) -> bool,
    skip_widen: &dyn Fn(&Stretch) -> bool,
    skip: &dyn Fn(&Stretch) -> bool,
) -> (Vec<Stretch>, Vec<RailLine>, RailWidenReport) {
    let mut report = RailWidenReport::default();
    let mut options: Vec<Vec<Candidate>> = Vec::new();
    for s in stretches {
        if widenable(s, skip_widen) {
            let (list, unreached) = candidates(catalog, s, &RAIL_WIDEN_MARGINS);
            report.unreached += unreached.unwrap_or(0);
            options.push(list);
        } else {
            options.push(Vec::new());
        }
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
    let mut lines = place_rail_lines(catalog, &current, small_ok, skip);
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
        lines = place_rail_lines(catalog, &current, small_ok, skip);
    }
    for (list, &c) in options.iter().zip(&chosen) {
        if let Some(candidate) = list.get(c) {
            report.curves += candidate.zones;
            report.max_move_m = report.max_move_m.max(candidate.max_move_m);
        }
    }
    (current, lines, report)
}
