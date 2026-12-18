// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Roadside features that follow the line as built (design 9.2 rule 3): a hedge, a row of trees or a single tree
//! that stood beside a road, a railway or a waterway of OpenStreetMap moves with that line, on its side, clear of
//! its keep-free strip; or it is dropped and counted.

use super::{
    BuiltLine, ExclusionMask, KeepKind, LineKind, Surroundings, keep_free_m, segment_distance,
};
use crate::fill::Form;

/// A feature follows a line that was this near to it, in real metres (times the horizontal scale).
pub const FOLLOW_REAL_M: f64 = 15.0;
/// A hedge or a row follows a line only along stretches within this angle of the line's direction.
pub const FOLLOW_ANGLE_DEG: f64 = 30.0;
/// The line as built is looked for this far from the point of the OpenStreetMap line, in map metres.
pub const FOLLOW_SEARCH_M: f64 = 25.0;
/// The gap between the keep-free strip of the line and a feature that was pushed to it, in map metres.
pub const FOLLOW_GAP_M: f64 = 0.5;
/// The spacing of the samples of a line, in map metres.
const SAMPLE_M: f64 = 2.0;
/// A feature that moves less than this stays.
const STAY_M: f64 = 0.1;

type Point = (f64, f64);

/// What happens to one point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Followed {
    /// It stays where it is (no line near, the line left, or it is already in place).
    Stays,
    /// It moves to this place.
    Moved(Point),
    /// There is no free place for it.
    Dropped,
}

/// A line of the OpenStreetMap near a point.
struct Near<'a> {
    line: &'a BuiltLine,
    /// The nearest point of the original line.
    on: Point,
    /// The direction of the original line there (unit).
    dir: Point,
    /// The distance of the point from it.
    d: f64,
    /// 1 when the point is left of the line's direction, else -1.
    side: f64,
}

fn unit(a: Point, b: Point) -> Option<Point> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    (len.is_finite() && len > 0.0).then(|| (dx / len, dy / len))
}

/// The nearest point of the polyline `line` to `at`, its direction there and the distance; the first of equals.
fn closest(line: &[Point], at: Point) -> Option<(Point, Point, f64)> {
    let mut best: Option<(Point, Point, f64)> = None;
    for w in line.windows(2) {
        let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
            continue;
        };
        let Some(dir) = unit(a, b) else { continue };
        let d = segment_distance(at, a, b);
        if !d.is_finite() {
            continue;
        }
        let along =
            ((at.0 - a.0) * dir.0 + (at.1 - a.1) * dir.1).clamp(0.0, (b.0 - a.0).hypot(b.1 - a.1));
        let on = (a.0 + along * dir.0, a.1 + along * dir.1);
        if best.is_none_or(|(_, _, bd)| d < bd) {
            best = Some((on, dir, d));
        }
    }
    best
}

fn nearest_line(at: Point, s: &Surroundings, reach_m: f64) -> Option<Near<'_>> {
    let mut best: Option<Near<'_>> = None;
    for line in &s.lines {
        if !matches!(line.kind, LineKind::Road | LineKind::Rail | LineKind::Water) {
            continue;
        }
        let Some((on, dir, d)) = closest(&line.original, at) else {
            continue;
        };
        if d <= reach_m && best.as_ref().is_none_or(|b| d < b.d) {
            let cross = dir.0 * (at.1 - on.1) - dir.1 * (at.0 - on.0);
            best = Some(Near {
                line,
                on,
                dir,
                d,
                side: if cross < 0.0 { -1.0 } else { 1.0 },
            });
        }
    }
    best
}

fn keep_kind(kind: LineKind) -> Option<KeepKind> {
    match kind {
        LineKind::Road => Some(KeepKind::Road),
        LineKind::Rail => Some(KeepKind::RailBed),
        LineKind::Water => Some(KeepKind::WaterBank),
        LineKind::Path => None,
    }
}

fn follow_near(at: Point, form: Form, near: &Near<'_>, mask: &ExclusionMask) -> Followed {
    let Some(keep) = keep_kind(near.line.kind) else {
        return Followed::Stays;
    };
    // the point of the line as built that is nearest to where the line was, and the way it runs there
    let mut best: Option<(Point, Point, f64)> = None;
    for run in &near.line.built {
        if let Some((b, dir, d)) = closest(run, near.on)
            && best.is_none_or(|(_, _, bd)| d < bd)
        {
            best = Some((b, dir, d));
        }
    }
    let Some((b, built_dir, gap)) = best else {
        return Followed::Stays;
    };
    if gap > FOLLOW_SEARCH_M {
        return Followed::Stays;
    }
    // the built line may run the other way: keep the side
    let flip = if built_dir.0 * near.dir.0 + built_dir.1 * near.dir.1 < 0.0 {
        -1.0
    } else {
        1.0
    };
    let normal = (
        -built_dir.1 * flip * near.side,
        built_dir.0 * flip * near.side,
    );
    let half = if near.line.half_width_m.is_finite() {
        near.line.half_width_m.max(0.0)
    } else {
        0.0
    };
    let out = near.d.max(half + keep_free_m(keep, form) + FOLLOW_GAP_M);
    let place = (b.0 + normal.0 * out, b.1 + normal.1 * out);
    if !(place.0.is_finite() && place.1.is_finite()) || mask.blocked(place, form) {
        Followed::Dropped
    } else if (place.0 - at.0).hypot(place.1 - at.1) < STAY_M {
        Followed::Stays
    } else {
        Followed::Moved(place)
    }
}

fn reach(scale_h: f64) -> Option<f64> {
    (scale_h.is_finite() && scale_h > 0.0).then_some(FOLLOW_REAL_M * scale_h)
}

/// Where the feature that stood at `at` goes: with the nearest road, railway or waterway of the OpenStreetMap
/// within [`FOLLOW_REAL_M`] real metres (`scale_h` is `scale.horizontal`), on the same side of it, at its old
/// distance from the line as built but not nearer than the line's half width, its keep-free distance for `form`
/// and [`FOLLOW_GAP_M`]. `Stays` when no line is near or the line as built is missing or further than
/// [`FOLLOW_SEARCH_M`] away (the mask decides then); `Dropped` when the new place is not free.
#[must_use]
pub fn follow_point(
    at: (f64, f64),
    form: Form,
    s: &Surroundings,
    mask: &ExclusionMask,
    scale_h: f64,
) -> Followed {
    let Some(reach_m) = reach(scale_h) else {
        return Followed::Stays;
    };
    if !(at.0.is_finite() && at.1.is_finite()) {
        return Followed::Stays;
    }
    match nearest_line(at, s, reach_m) {
        Some(near) => follow_near(at, form, &near, mask),
        None => Followed::Stays,
    }
}

/// A line of features after it followed the roads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FollowedLine {
    /// What is left of it, as runs of at least two points.
    pub runs: Vec<Vec<(f64, f64)>>,
    /// The length (map metres) of the line that moved.
    pub moved_m: f64,
    /// The length (map metres) that was dropped: it found no free place or lies where nothing may stand.
    pub dropped_m: f64,
}

/// The line `points` resampled every 2 m, each with the direction of the segment it lies on and the length it
/// stands for.
fn samples(points: &[Point]) -> Vec<(Point, Point, f64)> {
    let mut out: Vec<(Point, Point, f64)> = Vec::new();
    let mut carried = 0.0;
    for w in points.windows(2) {
        let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
            continue;
        };
        let (Some(dir), true) = (
            unit(a, b),
            [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite()),
        ) else {
            continue;
        };
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let mut t = carried;
        while t < len {
            out.push(((a.0 + dir.0 * t, a.1 + dir.1 * t), dir, SAMPLE_M));
            t += SAMPLE_M;
        }
        carried = t - len;
    }
    if let (Some(&last), Some(&(prev, _, _))) = (points.last(), out.last())
        && last.0.is_finite()
        && last.1.is_finite()
        && (last.0 - prev.0).hypot(last.1 - prev.1) > 1e-9
    {
        let dir = points
            .windows(2)
            .rev()
            .find_map(|w| unit(*w.first()?, *w.get(1)?))
            .unwrap_or((1.0, 0.0));
        let weight = (last.0 - prev.0).hypot(last.1 - prev.1);
        out.push((last, dir, weight));
    } else if out.is_empty()
        && let Some(&only) = points.first()
        && only.0.is_finite()
        && only.1.is_finite()
    {
        out.push((only, (1.0, 0.0), 0.0));
    }
    out
}

/// A hedge or a row of trees, `points`, after it followed the lines as built: it is cut every 2 m and every cut
/// within [`FOLLOW_REAL_M`] real metres of a line, along a stretch within [`FOLLOW_ANGLE_DEG`] of that line's
/// direction, is moved as [`follow_point`] says; the others stay. The line is cut into runs where a cut is dropped
/// or stands where nothing may stand.
#[must_use]
pub fn follow_line(
    points: &[(f64, f64)],
    form: Form,
    s: &Surroundings,
    mask: &ExclusionMask,
    scale_h: f64,
) -> FollowedLine {
    let reach_m = reach(scale_h);
    let min_cos = FOLLOW_ANGLE_DEG.to_radians().cos();
    let mut out = FollowedLine::default();
    let mut run: Vec<Point> = Vec::new();
    let close = |run: &mut Vec<Point>, runs: &mut Vec<Vec<Point>>| {
        if run.len() >= 2 {
            runs.push(std::mem::take(run));
        } else {
            run.clear();
        }
    };
    for (at, dir, weight) in samples(points) {
        let near = reach_m.and_then(|r| nearest_line(at, s, r));
        let result = match near {
            Some(near) if (dir.0 * near.dir.0 + dir.1 * near.dir.1).abs() >= min_cos => {
                follow_near(at, form, &near, mask)
            }
            _ => Followed::Stays,
        };
        match result {
            Followed::Moved(place) => {
                out.moved_m += weight;
                run.push(place);
            }
            Followed::Stays if !mask.blocked(at, form) => run.push(at),
            Followed::Stays | Followed::Dropped => {
                out.dropped_m += weight;
                close(&mut run, &mut out.runs);
            }
        }
    }
    close(&mut run, &mut out.runs);
    out
}
