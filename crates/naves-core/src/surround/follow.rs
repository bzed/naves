// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Roadside features that follow the line as built (design 9.2 rule 3): a hedge, a row of trees or a single tree
//! that stood beside a road, a railway or a waterway of OpenStreetMap moves with that line, on its side, clear of
//! its keep-free strip; or it is dropped and counted.
//!
//! [`Followers`] is made once from the [`Surroundings`] (it indexes the lines in a grid of buckets) and passed to
//! [`follow_point`] and [`follow_line`], which look only at the lines within reach of a point.

use std::collections::BTreeMap;

use super::{
    ExclusionMask, KeepKind, LineKind, RUN_JOIN_M, Surroundings, keep_free_m, segment_distance,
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
/// Two points of a run closer than this are one.
const DUPLICATE_M: f64 = 0.01;

type Point = (f64, f64);

/// The side of a bucket of the line index, in map metres.
const BUCKET_M: f64 = 32.0;
/// Coordinates are clamped to this before they are put in a bucket.
const COORD_LIMIT: f64 = 1.0e7;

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

#[derive(Debug, Clone, Copy)]
struct Seg {
    line: u32,
    a: Point,
    b: Point,
    dir: Point,
}

/// Segments in a grid of buckets, in the order they were added.
#[derive(Debug, Clone, Default)]
struct SegGrid {
    segs: Vec<Seg>,
    buckets: BTreeMap<(i64, i64), Vec<u32>>,
}

fn bucket_of(v: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped to ±1e7 and divided by 32: far inside i64"
    )]
    let i = (v.clamp(-COORD_LIMIT, COORD_LIMIT) / BUCKET_M).floor() as i64;
    i
}

impl SegGrid {
    fn add_line(&mut self, line: u32, points: &[Point]) {
        for w in points.windows(2) {
            let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
                continue;
            };
            let (Some(dir), Ok(id)) = (unit(a, b), u32::try_from(self.segs.len())) else {
                continue;
            };
            self.segs.push(Seg { line, a, b, dir });
            let (i0, i1) = (bucket_of(a.0.min(b.0)), bucket_of(a.0.max(b.0)));
            let (j0, j1) = (bucket_of(a.1.min(b.1)), bucket_of(a.1.max(b.1)));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    self.buckets.entry((i, j)).or_default().push(id);
                }
            }
        }
    }

    /// The nearest segment to `at` within `reach_m` (of `only_line` if given): its line, the nearest point, the
    /// direction there and the distance. The first of equals.
    fn nearest(
        &self,
        at: Point,
        reach_m: f64,
        only_line: Option<u32>,
    ) -> Option<(u32, Point, Point, f64)> {
        self.nearest_of(at, reach_m, |seg| only_line.is_none_or(|l| l == seg.line))
    }

    /// The segments in the buckets within `reach_m` of `at`, each once, in the order they were added: all that
    /// come that near, and some that do not.
    fn ids_near(&self, at: Point, reach_m: f64) -> Vec<u32> {
        let (i0, i1) = (bucket_of(at.0 - reach_m), bucket_of(at.0 + reach_m));
        let (j0, j1) = (bucket_of(at.1 - reach_m), bucket_of(at.1 + reach_m));
        let mut ids: Vec<u32> = Vec::new();
        for j in j0..=j1 {
            for i in i0..=i1 {
                if let Some(found) = self.buckets.get(&(i, j)) {
                    ids.extend_from_slice(found);
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// As [`SegGrid::nearest`], of the segments that `fits`.
    fn nearest_of(
        &self,
        at: Point,
        reach_m: f64,
        fits: impl Fn(&Seg) -> bool,
    ) -> Option<(u32, Point, Point, f64)> {
        let mut best: Option<(u32, Point, Point, f64)> = None;
        for id in self.ids_near(at, reach_m) {
            let Some(seg) = self.segs.get(id as usize) else {
                continue;
            };
            if !fits(seg) {
                continue;
            }
            let d = segment_distance(at, seg.a, seg.b);
            if !d.is_finite() || d > reach_m || best.is_some_and(|(_, _, _, bd)| d >= bd) {
                continue;
            }
            let len = (seg.b.0 - seg.a.0).hypot(seg.b.1 - seg.a.1);
            let along =
                ((at.0 - seg.a.0) * seg.dir.0 + (at.1 - seg.a.1) * seg.dir.1).clamp(0.0, len);
            let on = (seg.a.0 + along * seg.dir.0, seg.a.1 + along * seg.dir.1);
            best = Some((seg.line, on, seg.dir, d));
        }
        best
    }
}

#[derive(Debug, Clone, Copy)]
struct LineInfo {
    keep: KeepKind,
    half_m: f64,
    /// The line as built is a main road, whatever its family: what a building keeps further from.
    main: bool,
}

/// The roads, railways and waterways of a [`Surroundings`], indexed for [`follow_point`] and [`follow_line`]:
/// build it once per map. Footpaths are not followed.
#[derive(Debug, Clone, Default)]
pub struct Followers {
    lines: Vec<LineInfo>,
    original: SegGrid,
    built: SegGrid,
}

impl Followers {
    /// Indexes the road, rail and water lines of `s` (their OpenStreetMap course and their course as built).
    #[must_use]
    pub fn new(s: &Surroundings) -> Followers {
        let mut out = Followers::default();
        for line in &s.lines {
            let keep = match line.kind {
                LineKind::Road => KeepKind::Road,
                LineKind::Rail => KeepKind::RailBed,
                LineKind::Water => KeepKind::WaterBank,
                LineKind::Path => continue,
            };
            let Ok(index) = u32::try_from(out.lines.len()) else {
                break;
            };
            let half_m = if line.half_width_m.is_finite() {
                line.half_width_m.max(0.0)
            } else {
                0.0
            };
            out.lines.push(LineInfo {
                keep,
                half_m,
                main: line.main,
            });
            out.original.add_line(index, &line.original);
            for run in &line.built {
                out.built.add_line(index, run);
            }
        }
        out
    }

    /// The course of OpenStreetMap nearest to `at` within `reach_m` that runs within the angle of cosine `cos_min`
    /// of the unit direction `along`, either way.
    pub(crate) fn course_near(
        &self,
        at: Point,
        reach_m: f64,
        along: Point,
        cos_min: f64,
    ) -> Option<Course> {
        let parallel = |s: &Seg| (s.dir.0 * along.0 + s.dir.1 * along.1).abs() >= cos_min;
        let (line, on, dir, d) = self.original.nearest_of(at, reach_m, parallel)?;
        let info = self.lines.get(line as usize)?;
        let half_m = info.half_m;
        // the foot of `at` on the line of some segment of this course lies on the segment, as near as the nearest
        let inside = self
            .original
            .ids_near(at, reach_m + SAME_FOOT_M)
            .into_iter()
            .filter_map(|id| self.original.segs.get(id as usize))
            .any(|s| s.line == line && foot_on(s, at, d));
        Some(Course {
            line,
            on,
            dir,
            d,
            half_m,
            main: info.main,
            inside,
        })
    }

    /// The point of the line as built nearest to `on` within `reach_m`, a point of the course of `line`.
    pub(crate) fn built_at(&self, line: u32, on: Point, reach_m: f64) -> Option<Point> {
        self.built
            .nearest(on, reach_m, Some(line))
            .map(|(_, at, _, _)| at)
    }

    /// The point of the line as built that `at` lies beside; `None` where `at` is past an end of it, or no line was
    /// built within `reach_m`.
    pub(crate) fn built_beside(&self, line: u32, at: Point, reach_m: f64) -> Option<Point> {
        let (_, on, dir, _) = self.built.nearest(at, reach_m, Some(line))?;
        // the foot of a point beside a segment is square to it
        if ((at.0 - on.0) * dir.0 + (at.1 - on.1) * dir.1).abs() <= SAME_FOOT_M {
            return Some(on);
        }
        // at a bend another segment goes on from here
        let ends = self
            .built
            .ids_near(on, RUN_JOIN_M)
            .into_iter()
            .filter_map(|id| self.built.segs.get(id as usize))
            .filter(|s| s.line == line)
            .flat_map(|s| [s.a, s.b])
            .filter(|p| (p.0 - on.0).hypot(p.1 - on.1) <= RUN_JOIN_M)
            .count();
        (ends > 1).then_some(on)
    }

    /// Where a tree at `at` goes with `course`, to the side `side` (1 left of its direction, -1 right), if it moves
    /// at all. The caller checks that the place is free.
    pub(crate) fn course_place(&self, at: Point, course: &Course, side: f64) -> Option<Point> {
        let near = Near {
            line: course.line,
            on: course.on,
            dir: course.dir,
            d: course.d,
            side,
        };
        near_place(Form::Tree, &near, self)
            .filter(|p| p.0.is_finite() && p.1.is_finite())
            .filter(|p| (p.0 - at.0).hypot(p.1 - at.1) >= STAY_M)
    }
}

/// How far a foot may be off the end of a segment and still count as on it.
const SAME_FOOT_M: f64 = 1e-6;

/// Whether the foot of `at` on the line of `s` lies on the segment, at most `d` from `at`.
fn foot_on(s: &Seg, at: Point, d: f64) -> bool {
    let length = (s.b.0 - s.a.0).hypot(s.b.1 - s.a.1);
    let t = (at.0 - s.a.0) * s.dir.0 + (at.1 - s.a.1) * s.dir.1;
    (-SAME_FOOT_M..=length + SAME_FOOT_M).contains(&t)
        && segment_distance(at, s.a, s.b) <= d + SAME_FOOT_M
}

/// A course of the OpenStreetMap beside a point.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Course {
    line: u32,
    /// The nearest point of the course.
    pub(crate) on: Point,
    /// The direction of the course there (unit).
    pub(crate) dir: Point,
    /// The distance of the point from the course.
    pub(crate) d: f64,
    /// Half the width of the line as built.
    pub(crate) half_m: f64,
    /// The line as built is a main road.
    pub(crate) main: bool,
    /// The point lies beside the course, not beyond its end or outside a corner.
    pub(crate) inside: bool,
}

impl Course {
    /// The line of the [`Followers`] this is the course of.
    pub(crate) fn line(&self) -> u32 {
        self.line
    }
}

fn unit(a: Point, b: Point) -> Option<Point> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    (len.is_finite() && len > 0.0).then(|| (dx / len, dy / len))
}

/// A line of the OpenStreetMap near a point.
struct Near {
    line: u32,
    /// The nearest point of the original line.
    on: Point,
    /// The direction of the original line there (unit).
    dir: Point,
    /// The distance of the point from it.
    d: f64,
    /// 1 when the point is left of the line's direction, else -1.
    side: f64,
}

fn nearest_line(at: Point, f: &Followers, reach_m: f64) -> Option<Near> {
    let (line, on, dir, d) = f.original.nearest(at, reach_m, None)?;
    let cross = dir.0 * (at.1 - on.1) - dir.1 * (at.0 - on.0);
    Some(Near {
        line,
        on,
        dir,
        d,
        side: if cross < 0.0 { -1.0 } else { 1.0 },
    })
}

/// The place beside the line as built that goes with `near`; `None` without a line as built to go with.
fn near_place(form: Form, near: &Near, f: &Followers) -> Option<Point> {
    let info = f.lines.get(near.line as usize)?;
    // the point of the line as built that is nearest to where the line was, and the way it runs there
    let (_, b, built_dir, _) = f.built.nearest(near.on, FOLLOW_SEARCH_M, Some(near.line))?;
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
    let out = near
        .d
        .max(info.half_m + keep_free_m(info.keep, form) + FOLLOW_GAP_M);
    Some((b.0 + normal.0 * out, b.1 + normal.1 * out))
}

fn follow_near(
    at: Point,
    form: Form,
    near: &Near,
    f: &Followers,
    mask: &ExclusionMask,
) -> Followed {
    let Some(place) = near_place(form, near, f) else {
        return Followed::Stays;
    };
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
    f: &Followers,
    mask: &ExclusionMask,
    scale_h: f64,
) -> Followed {
    let Some(reach_m) = reach(scale_h) else {
        return Followed::Stays;
    };
    if !(at.0.is_finite() && at.1.is_finite()) {
        return Followed::Stays;
    }
    match nearest_line(at, f, reach_m) {
        Some(near) => follow_near(at, form, &near, f, mask),
        None => Followed::Stays,
    }
}

/// A line of features after it followed the roads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FollowedLine {
    /// What is left of it, as runs of at least two points. A run is cut where a part of the line moved and the next
    /// did not, and where two neighbouring points are far apart, so that no segment of a run crosses a road.
    pub runs: Vec<Vec<(f64, f64)>>,
    /// The length (map metres) of the line that moved.
    pub moved_m: f64,
    /// The length (map metres) that was dropped: it found no free place, lies where nothing may stand, or is a
    /// single point between two cuts.
    pub dropped_m: f64,
}

/// One sample of a line: the place, the direction of the segment it lies on and the length it stands for.
struct Sample {
    at: Point,
    dir: Point,
    weight: f64,
}

/// The line `points` resampled every 2 m (and at its end), the weights adding up to the length of the line.
fn samples(points: &[Point]) -> Vec<Sample> {
    struct Piece {
        a: Point,
        dir: Point,
        start: f64,
        len: f64,
    }
    let mut pieces: Vec<Piece> = Vec::new();
    let mut total = 0.0;
    for w in points.windows(2) {
        let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
            continue;
        };
        let Some(dir) = unit(a, b) else { continue };
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        pieces.push(Piece {
            a,
            dir,
            start: total,
            len,
        });
        total += len;
    }
    if pieces.is_empty() {
        return points
            .first()
            .filter(|p| p.0.is_finite() && p.1.is_finite())
            .map(|&at| {
                vec![Sample {
                    at,
                    dir: (1.0, 0.0),
                    weight: 0.0,
                }]
            })
            .unwrap_or_default();
    }
    let mut ts: Vec<f64> = Vec::new();
    let mut t = 0.0;
    while t < total {
        ts.push(t);
        t += SAMPLE_M;
    }
    if ts.last().is_none_or(|&l| total - l > 1e-9) {
        ts.push(total);
    }
    let mut out = Vec::with_capacity(ts.len());
    let mut at_piece = 0;
    for (i, &t) in ts.iter().enumerate() {
        while pieces
            .get(at_piece)
            .is_some_and(|p| t > p.start + p.len + 1e-9)
        {
            at_piece += 1;
        }
        let Some(p) = pieces.get(at_piece).or(pieces.last()) else {
            break;
        };
        let along = (t - p.start).clamp(0.0, p.len);
        let before = i
            .checked_sub(1)
            .and_then(|k| ts.get(k))
            .copied()
            .unwrap_or(t);
        let after = ts.get(i + 1).copied().unwrap_or(t);
        out.push(Sample {
            at: (p.a.0 + p.dir.0 * along, p.a.1 + p.dir.1 * along),
            dir: p.dir,
            weight: (after - before) / 2.0,
        });
    }
    out
}

/// A run being built: its points and the length that it stands for, and how much of that moved.
#[derive(Default)]
struct Run {
    points: Vec<Point>,
    length: f64,
    moved: f64,
    /// Whether the last point was moved by following a line.
    last_moved: bool,
}

/// A hedge or a row of trees, `points`, after it followed the lines as built: it is cut every 2 m and every cut
/// within [`FOLLOW_REAL_M`] real metres of a line, along a stretch within [`FOLLOW_ANGLE_DEG`] of that line's
/// direction, is moved as [`follow_point`] says; the others stay. The line is cut into runs where a cut is dropped
/// or stands where nothing may stand, where a moved cut meets one that stayed, and where two neighbouring points
/// are more than twice the sample distance apart. `moved_m` plus `dropped_m` plus the length that stayed is the
/// length of `points`.
#[must_use]
pub fn follow_line(
    points: &[(f64, f64)],
    form: Form,
    f: &Followers,
    mask: &ExclusionMask,
    scale_h: f64,
) -> FollowedLine {
    let reach_m = reach(scale_h);
    let min_cos = FOLLOW_ANGLE_DEG.to_radians().cos();
    let mut out = FollowedLine::default();
    let mut run = Run::default();
    let close = |run: &mut Run, out: &mut FollowedLine| {
        let done = std::mem::take(run);
        if done.points.len() >= 2 {
            out.moved_m += done.moved;
            out.runs.push(done.points);
        } else {
            out.dropped_m += done.length;
        }
    };
    for sample in samples(points) {
        let near = reach_m.and_then(|r| nearest_line(sample.at, f, r));
        let result = match near {
            Some(near)
                if (sample.dir.0 * near.dir.0 + sample.dir.1 * near.dir.1).abs() >= min_cos =>
            {
                follow_near(sample.at, form, &near, f, mask)
            }
            _ => Followed::Stays,
        };
        let (place, moved) = match result {
            Followed::Moved(place) => (place, true),
            Followed::Stays if !mask.blocked(sample.at, form) => (sample.at, false),
            Followed::Stays | Followed::Dropped => {
                out.dropped_m += sample.weight;
                close(&mut run, &mut out);
                continue;
            }
        };
        if let Some(&last) = run.points.last() {
            let step = (place.0 - last.0).hypot(place.1 - last.1);
            if run.last_moved != moved || step > 2.0 * SAMPLE_M {
                close(&mut run, &mut out);
            } else if step < DUPLICATE_M {
                // the same place twice (the line as built ends here): one point stands for both
                run.length += sample.weight;
                if moved {
                    run.moved += sample.weight;
                }
                continue;
            }
        }
        run.points.push(place);
        run.length += sample.weight;
        run.last_moved = moved;
        if moved {
            run.moved += sample.weight;
        }
    }
    close(&mut run, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::super::BuiltLine;
    use super::*;

    /// Numbers in `0..1` from a fixed seed.
    struct Seeded(u64);

    impl Seeded {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            f64::from(u32::try_from(self.0 >> 32).unwrap_or(0)) / f64::from(u32::MAX)
        }
    }

    #[test]
    fn the_course_beside_a_point_is_the_one_a_full_scan_finds() {
        let mut random = Seeded(7);
        let mut lines = Vec::new();
        for _ in 0..60 {
            let mut at = (600.0 * random.next(), 600.0 * random.next());
            let original: Vec<Point> = (0..12)
                .map(|_| {
                    at = (
                        at.0 + 80.0 * random.next() - 40.0,
                        at.1 + 80.0 * random.next() - 40.0,
                    );
                    at
                })
                .collect();
            lines.push(BuiltLine {
                id: String::new(),
                kind: LineKind::Road,
                built: vec![original.clone()],
                original,
                half_width_m: 3.0,
                unpaved: false,
                main: false,
            });
        }
        let followers = Followers::new(&Surroundings {
            lines,
            kept: Vec::new(),
        });
        let (mut beside, mut past) = (0, 0);
        for _ in 0..3000 {
            let at = (600.0 * random.next(), 600.0 * random.next());
            let angle = std::f64::consts::TAU * random.next();
            let along = (angle.cos(), angle.sin());
            let Some(course) = followers.course_near(at, 15.0, along, 0.866) else {
                continue;
            };
            let full = followers
                .original
                .segs
                .iter()
                .any(|s| s.line == course.line && foot_on(s, at, course.d));
            assert_eq!(course.inside, full, "{at:?}");
            if full {
                beside += 1;
            } else {
                past += 1;
            }
        }
        assert!(beside > 100 && past > 50, "{beside} {past}");
    }
}
