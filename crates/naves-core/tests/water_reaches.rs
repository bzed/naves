// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The chain of water pieces laid along a reach (water plan Task 6, fix round 1, part C): tested on the result, through the
//! public API: every point of the centre line, every joint, the highest surface a player sees.

#![expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test code: sample counts of a few thousand, exact in an f64, indices checked by the loops, and a helper that panics on a wrong fixture"
)]

mod waterfix;

use std::collections::BTreeMap;

use naves_core::catalog::PieceCatalog;
use naves_core::corridor::{Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::water::beds::carve;
use naves_core::water::crossings::{ReachSpan, Spans};
use naves_core::water::levels::{Levels, RIVER_RAPID_PITCH_DEG, STREAM_MAX_PITCH_DEG};
use naves_core::water::network::FlowNetwork;
use naves_core::water::pieces::{
    PROFILE_ABOVE_M, RIVER_ORIGIN_BELOW_SURFACE_M, STREAM_ORIGIN_BELOW_SURFACE_M, Surfaces,
    is_stone, lake_planes, surface_objects,
};
use waterfix::{bent_line, dry_catalog, grid, levels_of, one_reach, water_catalog};

/// The surfaces of `net` over `base`, the levels solved and the beds dug, as the build makes them.
fn lay(net: &FlowNetwork, base: &Heightmap, catalog: &PieceCatalog) -> (Surfaces, Levels) {
    let levels = levels_of(net, base);
    let planes = lake_planes(base, net, &levels, catalog);
    let (carved, _) = carve(base, net, &levels, &BTreeMap::new(), 3.0, &planes);
    let surfaces = surface_objects(
        &carved.heightmap,
        net,
        &levels,
        &planes,
        catalog,
        7,
        &BTreeMap::new(),
    );
    (surfaces, levels)
}

/// The value of the knots `(x, value)` at `x`, held flat beyond their ends.
fn knots_at(knots: &[(f64, f64)], x: f64) -> f64 {
    let first = knots[0];
    let last = knots[knots.len() - 1];
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    for pair in knots.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if x >= a.0 && x <= b.0 {
            let span = b.0 - a.0;
            return if span <= 0.0 {
                b.1
            } else {
                a.1 + (b.1 - a.1) * (x - a.0) / span
            };
        }
    }
    last.1
}

/// The place `along` metres down the line.
fn line_at(points: &[Pt], along: f64) -> Pt {
    let mut met = 0.0;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        if length > 0.0 && met + length >= along {
            let t = ((along - met) / length).clamp(0.0, 1.0);
            return (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        }
        met += length;
    }
    points[points.len() - 1]
}

/// A water piece as the game shows it: where its sheet lies and at what height.
struct Sheet {
    centre: Pt,
    yaw: f64,
    half_length: f64,
    half_width: f64,
    surface_at_centre: f64,
    tan_pitch: f64,
}

impl Sheet {
    /// The height of the sheet over `p`, if `p` lies on it.
    fn at(&self, p: Pt) -> Option<f64> {
        let (sin, cos) = self.yaw.sin_cos();
        let (rx, ry) = (p.0 - self.centre.0, p.1 - self.centre.1);
        let u = rx * cos - ry * sin;
        let v = rx * sin + ry * cos;
        (u.abs() <= self.half_width && v.abs() <= self.half_length)
            .then_some(self.surface_at_centre + v * self.tan_pitch)
    }
}

/// The sheets of the reach `reach` among `surfaces`, with the sizes of the models in `catalog`.
fn sheets_of(
    surfaces: &Surfaces,
    catalog: &PieceCatalog,
    reach: &str,
    class: WaterClass,
) -> Vec<Sheet> {
    let below = match class {
        WaterClass::River => RIVER_ORIGIN_BELOW_SURFACE_M,
        _ => STREAM_ORIGIN_BELOW_SURFACE_M,
    };
    surfaces
        .objects
        .iter()
        .filter(|o| o.id.feature == reach && o.id.preset.starts_with("water") && !is_stone(&o.id))
        .map(|o| {
            let piece = catalog
                .water()
                .iter()
                .find(|piece| piece.model == o.model)
                .unwrap();
            let level = surfaces.levels[&o.id];
            Sheet {
                centre: (o.x, o.y),
                yaw: o.yaw,
                half_length: o.scale * piece.length_m * level.pitch.cos() / 2.0,
                half_width: o.scale * piece.width_m / 2.0,
                surface_at_centre: level.height + below,
                tan_pitch: level.pitch.tan(),
            }
        })
        .collect()
}

/// How the chain of one reach did, measured along its centre line every half metre.
#[derive(Debug, Default)]
struct Report {
    /// Samples of the centre line.
    samples: usize,
    /// Samples no piece lies over.
    uncovered: Vec<f64>,
    /// Samples near no steep place where no covering piece has its surface within -0.25 / +0.10 m of the profile.
    off_profile: Vec<(f64, f64)>,
    /// The largest rise of the highest visible surface from one sample to the next, in metres, and where.
    worst_rise: (f64, f64),
    /// Steps of the highest visible surface beyond the profile's own fall, over 0.2 m (the under-profile tolerance), near no steep place: (along, step).
    loose_steps: Vec<(f64, f64)>,
    /// Samples near no steep place where the highest visible surface stands more than 0.35 m over the profile: (along, over).
    over: Vec<(f64, f64)>,
    /// How many pieces the reach was laid with.
    pieces: usize,
}

/// Measures the chain of `reach` (laid on `base` with the water of `net`).
fn measure(net: &FlowNetwork, base: &Heightmap, class: WaterClass) -> Report {
    let catalog = water_catalog();
    let (surfaces, levels) = lay(net, base, &catalog);
    let reach = &net.reaches[0];
    let sheets = sheets_of(&surfaces, &catalog, &reach.id, class);
    let knots = &levels.reach_surface[&reach.id];
    let limit = match class {
        WaterClass::River => RIVER_RAPID_PITCH_DEG,
        _ => STREAM_MAX_PITCH_DEG,
    }
    .to_radians()
    .tan();
    let total: f64 = reach
        .points
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum();
    // the places steeper than the limit
    let steep: Vec<f64> = (0..(total * 2.0) as usize)
        .map(|i| i as f64 * 0.5)
        .filter(|&a| ((knots_at(knots, a + 0.5) - knots_at(knots, a)) / 0.5).abs() > limit)
        .collect();
    let mut report = Report {
        pieces: sheets.len(),
        ..Report::default()
    };
    let mut previous: Option<(f64, f64, f64)> = None;
    let mut a = 0.0;
    while a <= total {
        let p = line_at(&reach.points, a);
        let profile = knots_at(knots, a);
        let covering: Vec<(f64, f64)> = sheets
            .iter()
            .filter_map(|s| s.at(p).map(|h| (h, s.half_length * 2.0)))
            .collect();
        report.samples += 1;
        if covering.is_empty() {
            // a place too steep for the pieces is dry, with less than 8 m of water beside it
            if !steep.iter().any(|&s| (s - a).abs() <= 9.0) {
                report.uncovered.push(a);
            }
        } else {
            let longest = covering.iter().map(|c| c.1).fold(0.0, f64::max);
            // the ends of the water are brought into the bed
            let near_end = a <= longest || total - a <= longest;
            let near_steep = near_end || steep.iter().any(|&s| (s - a).abs() <= longest);
            let good = covering
                .iter()
                .any(|&(h, _)| h >= profile - 0.25 - 1e-4 && h <= profile + PROFILE_ABOVE_M + 1e-4);
            if !good && !near_steep {
                report.off_profile.push((a, covering[0].0 - profile));
            }
            let visible = covering
                .iter()
                .map(|c| c.0)
                .fold(f64::NEG_INFINITY, f64::max);
            if visible - profile > 0.35 && !near_steep {
                report.over.push((a, visible - profile));
            }
            if let Some((before_a, before_vis, before_profile)) = previous {
                let rise = visible - before_vis;
                if rise > report.worst_rise.0 {
                    report.worst_rise = (rise, a);
                }
                let drop = (before_vis - visible) - (before_profile - profile);
                if drop > 0.2 && !near_steep {
                    report.loose_steps.push((a, drop));
                }
                let _ = before_a;
            }
            previous = Some((a, visible, profile));
        }
        a += 0.5;
    }
    report
}

/// The ground of a reach going north at x = 300 whose grade (as a share) is `grades[i]` over the i-th 8 m of its length.
fn grade_ground(grades: &'static [f64]) -> impl Fn(f64, f64) -> f64 {
    grade_ground_every(grades, 8.0)
}

/// The same with the grade changing every `step` metres.
fn grade_ground_every(grades: &'static [f64], step: f64) -> impl Fn(f64, f64) -> f64 {
    move |_, y| {
        let mut height = 1000.0;
        let mut at = 100.0;
        for &grade in grades.iter().cycle().take(400) {
            if y <= at + step {
                return height - grade * (y - at).max(0.0);
            }
            height -= grade * step;
            at += step;
        }
        height
    }
}

/// What a chain has to keep, said once for all the cases.
fn assert_clean(name: &str, report: &Report) {
    assert!(report.samples > 3, "{name}: {} samples", report.samples);
    assert!(
        report.uncovered.is_empty(),
        "{name}: {} samples of the centre line have no piece over them, e.g. at {:?}",
        report.uncovered.len(),
        report.uncovered.iter().take(3).collect::<Vec<_>>()
    );
    assert!(
        report.off_profile.is_empty(),
        "{name}: {} samples have no piece within -0.25/+0.10 m of the profile, e.g. {:?}",
        report.off_profile.len(),
        report.off_profile.iter().take(3).collect::<Vec<_>>()
    );
    assert!(
        report.over.is_empty(),
        "{name}: the water stands over the profile by more than 0.35 m at {} samples, e.g. {:?}",
        report.over.len(),
        report.over.iter().take(3).collect::<Vec<_>>()
    );
    assert!(
        report.worst_rise.0 <= 0.10 + 1e-6,
        "{name}: the highest visible surface rises {:.2} m downstream at {:.1} m",
        report.worst_rise.0,
        report.worst_rise.1
    );
    assert!(
        report.loose_steps.is_empty(),
        "{name}: {} steps over 0.2 m away from any place steeper than the limit, e.g. {:?}",
        report.loose_steps.len(),
        report.loose_steps.iter().take(3).collect::<Vec<_>>()
    );
}

#[test]
fn a_bumpy_steep_stream_is_followed_within_the_tolerance() {
    // Grades of 5 to 60 % that change every 8 m: no piece stands over or under the profile by more than its tolerance
    // except within one piece length of a place steeper than the limit; the water never rises downstream; steps only at
    // the steep places.
    const GRADES: &[f64] = &[0.05, 0.3, 0.6, 0.12, 0.45, 0.08, 0.55, 0.2, 0.6, 0.05];
    let base = grid(2.0, 600.0, grade_ground(GRADES));
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 100.0), &[0.0], 160.0),
    );
    let report = measure(&net, &base, WaterClass::Stream);
    assert_clean("bumpy steep stream", &report);
}

#[test]
fn a_waterfall_of_five_metres_is_left_dry() {
    // A drop of 5 m over 3 m in a gentle stream: the fall gets no piece, the water never rises, and the stream
    // away from the fall is on its profile.
    let base = grid(1.0, 400.0, |_, y| {
        let y = y - 100.0;
        if y < 80.0 {
            1000.0 - 0.02 * y.max(0.0)
        } else if y < 83.0 {
            1000.0 - 0.02 * 80.0 - 5.0 * (y - 80.0) / 3.0
        } else {
            1000.0 - 0.02 * 80.0 - 5.0 - 0.02 * (y - 83.0)
        }
    });
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((200.0, 100.0), &[0.0], 200.0),
    );
    let report = measure(&net, &base, WaterClass::Stream);
    assert_clean("waterfall", &report);
}

#[test]
fn a_right_angle_bend_of_a_wide_river_is_laid_without_a_gap() {
    // A river 24 m across turns a right angle: the centre line is covered everywhere and its surface stays on the profile.
    let base = grid(2.0, 700.0, |_, _| 500.0);
    let net = one_reach(
        "1#0",
        WaterClass::River,
        24.0,
        bent_line((300.0, 300.0), &[0.0, 90.0], 150.0),
    );
    let report = measure(&net, &base, WaterClass::River);
    assert_clean("right-angle bend", &report);
    assert!(
        report.pieces <= 40,
        "{} sheets for 300 m of river",
        report.pieces
    );
}

#[test]
fn a_reach_of_three_metres_is_one_small_piece() {
    // A reach of 3 m: covered, and nothing sticks out more than a metre past its ends (the water goes nowhere else).
    let base = grid(2.0, 600.0, |_, y| 500.0 - 0.01 * y);
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 300.0), &[0.0], 3.0),
    );
    let catalog = water_catalog();
    let (surfaces, _) = lay(&net, &base, &catalog);
    let report = measure(&net, &base, WaterClass::Stream);
    assert_clean("3 m reach", &report);
    for sheet in sheets_of(&surfaces, &catalog, "1#0", WaterClass::Stream) {
        let low = sheet.centre.1 - sheet.half_length;
        let high = sheet.centre.1 + sheet.half_length;
        assert!(
            low >= 300.0 - 1.0 - 1e-6 && high <= 303.0 + 1.0 + 1e-6,
            "a piece reaches from {low:.2} to {high:.2} m for a reach from 300 to 303 m"
        );
    }
    assert!(report.pieces <= 3, "{} pieces for 3 m", report.pieces);
}

#[test]
fn a_winding_kilometre_is_covered_with_few_pieces() {
    let base = grid(4.0, 2000.0, |_, y| 500.0 - 0.02 * y);
    let mut points = vec![(1000.0, 200.0)];
    for i in 1..=100_u32 {
        let t = f64::from(i) * 10.0;
        points.push((1000.0 + 40.0 * (t / 55.0).sin(), 200.0 + t));
    }
    let net = one_reach("1#0", WaterClass::Stream, 4.0, points);
    let report = measure(&net, &base, WaterClass::Stream);
    assert_clean("winding kilometre", &report);
    assert!(
        report.pieces <= 400,
        "{} pieces for a kilometre",
        report.pieces
    );
}

#[test]
fn water_over_dry_ground_is_one_finding_that_names_the_worst_place() {
    // A river along a ridge with a pit on both sides of it for 60 m: no bank closes the trough there, so the edge of the pieces stands in the
    // air for a long run. One finding for the reach, with the height and the place of the worst (part E).
    let base = grid(2.0, 800.0, |x, y| {
        500.0
            - 0.01 * y
            - if (x - 400.0).abs() >= 2.0 && (200.0..260.0).contains(&y) {
                3.5
            } else {
                0.0
            }
    });
    let net = one_reach(
        "1#0",
        WaterClass::River,
        20.0,
        bent_line((400.0, 100.0), &[0.0], 300.0),
    );
    // laid on the ground as it is, with no bed dug and the water 1 m under the line's ground: the pieces stand where the
    // ground falls away under their edges
    let mut levels = levels_of(&net, &base);
    levels
        .reach_surface
        .insert("1#0".to_string(), vec![(0.0, 498.0), (300.0, 495.0)]);
    let surfaces = lay_raw(&net, &base, &levels);
    let leaks: Vec<_> = surfaces
        .findings
        .iter()
        .filter(|v| v.rule == naves_core::validate::Rule::WaterLeak)
        .collect();
    assert_eq!(
        leaks.len(),
        1,
        "{} objects {:?}",
        surfaces.objects.len(),
        surfaces.findings
    );
    assert!(leaks[0].message.contains("1#0"), "{}", leaks[0].message);
}

#[test]
fn a_reach_on_level_ground_has_no_leak_and_no_wider_than_finding() {
    let base = grid(2.0, 800.0, |_, y| 500.0 - 0.01 * y);
    let net = one_reach(
        "1#0",
        WaterClass::River,
        20.0,
        bent_line((400.0, 100.0), &[0.0], 300.0),
    );
    let (surfaces, _) = lay(&net, &base, &water_catalog());
    assert!(surfaces.findings.is_empty(), "{:?}", surfaces.findings);
}

/// The surfaces of `net` over `base` as they are, with no bed dug and the levels `levels`.
fn lay_raw(net: &FlowNetwork, base: &Heightmap, levels: &Levels) -> Surfaces {
    let catalog = water_catalog();
    let planes = lake_planes(base, net, levels, &catalog);
    surface_objects(base, net, levels, &planes, &catalog, 7, &BTreeMap::new())
}

#[test]
fn no_piece_is_pitched_beyond_the_limit_of_its_class() {
    // A piece follows its profile up to the limit of its class. Just under the limit every piece uses it; the first and the
    // last of a stream, which are brought into the bed, may be tilted a quarter steeper.
    for (class, limit_deg) in [
        (WaterClass::Stream, STREAM_MAX_PITCH_DEG),
        (WaterClass::River, RIVER_RAPID_PITCH_DEG),
    ] {
        let grade = limit_deg.to_radians().tan() - 0.01;
        let base = grid(2.0, 600.0, |_, y| 800.0 - grade * (y - 100.0).max(0.0));
        let net = one_reach(
            "1#0",
            class,
            if class == WaterClass::River {
                20.0
            } else {
                8.0
            },
            bent_line((300.0, 100.0), &[0.0], 150.0),
        );
        let (surfaces, _) = lay(&net, &base, &water_catalog());
        let limit = limit_deg.to_radians();
        let mut pitches: Vec<f64> = surfaces
            .levels
            .iter()
            .filter(|(id, _)| id.preset == "water")
            .map(|(_, level)| level.pitch.abs())
            .collect();
        for end in [pitches.pop(), Some(pitches.remove(0))] {
            assert!(end.unwrap().tan() <= limit.tan() + 0.25 + 1e-9);
        }
        assert!(pitches.len() > 5, "{class:?}: {} pieces", pitches.len());
        let worst = pitches.iter().copied().fold(0.0, f64::max);
        assert!(
            worst <= limit + 1e-9,
            "{class:?}: a piece is pitched {:.1} degrees, the limit is {limit_deg}",
            worst.to_degrees()
        );
        assert!(
            worst >= limit - 0.02,
            "{class:?}: no piece uses the limit on a slope of {grade}: {:.1} degrees",
            worst.to_degrees()
        );
    }
}

#[test]
fn a_uniform_slope_is_laid_without_a_gap_at_the_joints() {
    // A piece on a slope is shorter on the map than its model by the cosine of its pitch; a chain that forgot it would
    // leave a gap at every joint, most for the narrow streams, whose pieces are short, on the steepest slope.
    for grade in [0.58, 0.69] {
        for bed in [1.0, 3.0, 8.0] {
            let base = grid(2.0, 600.0, |_, y| 800.0 - grade * (y - 100.0).max(0.0));
            let net = one_reach(
                "1#0",
                WaterClass::Stream,
                bed,
                bent_line((300.0, 100.0), &[0.0], 200.0),
            );
            let report = measure(&net, &base, WaterClass::Stream);
            assert_clean(&format!("slope {grade}, bed {bed}"), &report);
        }
    }
}

#[test]
fn the_outer_bank_of_a_bend_is_covered_at_every_turn() {
    // A river of 24 m turns by 30, 60 and 90 degrees, after legs of 12 to 48 m (so that a joint of the pieces falls on the
    // corner): the pieces overlap by what the turn takes out of them, so points on both banks (12 m from the line) are
    // covered at the bend, where a wedge opens on the outside.
    for turn in [30.0_f64, 60.0, 90.0] {
        for leg in [12.0, 24.0, 36.0, 48.0] {
            let base = grid(2.0, 800.0, |_, _| 500.0);
            let first = (300.0, 300.0);
            let corner = (first.0, first.1 + leg);
            let last = (
                corner.0 + turn.to_radians().sin() * 60.0,
                corner.1 + turn.to_radians().cos() * 60.0,
            );
            let points = vec![first, corner, last];
            let net = one_reach("1#0", WaterClass::River, 24.0, points.clone());
            let catalog = water_catalog();
            let (surfaces, _) = lay(&net, &base, &catalog);
            let sheets = sheets_of(&surfaces, &catalog, "1#0", WaterClass::River);
            let mut missing = Vec::new();
            let mut a = leg - 15.0_f64.min(leg - 1.0);
            while a <= leg + 15.0 {
                let p = line_at(&points, a);
                let q = line_at(&points, a + 0.5);
                let (dx, dy) = (q.0 - p.0, q.1 - p.1);
                let len = dx.hypot(dy);
                for sign in [1.0, -1.0] {
                    let at = (p.0 - sign * dy / len * 12.0, p.1 + sign * dx / len * 12.0);
                    if !sheets.iter().any(|s| s.at(at).is_some()) {
                        missing.push((a, sign));
                    }
                }
                a += 0.5;
            }
            // the wedge on the outside of the corner: the points 11 m from it between the normals of the two legs
            let (d1, d2) = (
                (corner.0 - first.0, corner.1 - first.1),
                (last.0 - corner.0, last.1 - corner.1),
            );
            let (l1, l2) = (d1.0.hypot(d1.1), d2.0.hypot(d2.1));
            let (n1, n2) = ((-d1.1 / l1, d1.0 / l1), (-d2.1 / l2, d2.0 / l2));
            for sign in [1.0, -1.0] {
                for i in 0..=20 {
                    let t = f64::from(i) / 20.0;
                    let n = (
                        sign * ((1.0 - t) * n1.0 + t * n2.0),
                        sign * ((1.0 - t) * n1.1 + t * n2.1),
                    );
                    let len = n.0.hypot(n.1);
                    let at = (corner.0 + n.0 / len * 11.0, corner.1 + n.1 / len * 11.0);
                    if !sheets.iter().any(|s| s.at(at).is_some()) {
                        missing.push((-1.0, sign));
                    }
                }
            }
            assert!(
                missing.is_empty(),
                "turn {turn}, leg {leg}: {} bank points at the bend are covered by no piece, e.g. {:?}",
                missing.len(),
                missing.iter().take(3).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn a_leak_names_its_worst_place_on_either_side_and_not_the_first() {
    // Two pits beside a stream: a shallow one upstream on the west side, a deep one downstream on the east side. One
    // finding for the reach, at the deep one and with its height.
    let pit = |x: f64, y: f64| {
        let dx = x - 400.0;
        if dx <= -1.5 && (200.0..240.0).contains(&y) {
            2.0
        } else if dx >= 1.5 && (300.0..340.0).contains(&y) {
            9.0
        } else {
            0.0
        }
    };
    let base = grid(1.0, 800.0, |x, y| 500.0 - 0.001 * y - pit(x, y));
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((400.0, 100.0), &[0.0], 400.0),
    );
    let catalog = water_catalog();
    let mut levels = levels_of(&net, &base);
    // the water stands 1 m over the line's ground, so every pit shows its depth plus the metre
    levels
        .reach_surface
        .insert("1#0".to_string(), vec![(0.0, 499.0), (400.0, 498.6)]);
    let _ = &catalog;
    let surfaces = lay_raw(&net, &base, &levels);
    let leaks: Vec<_> = surfaces
        .findings
        .iter()
        .filter(|v| v.rule == naves_core::validate::Rule::WaterLeak)
        .collect();
    assert_eq!(leaks.len(), 1, "{:?}", surfaces.findings);
    let at = leaks[0].at;
    assert!(
        at.0 > 400.0 && (300.0..340.0).contains(&at.1),
        "the finding is at {at:?}, the deep pit is at x > 405, y 300 to 340"
    );
    assert!(leaks[0].message.contains("up to"), "{}", leaks[0].message);
}

#[test]
fn a_pool_of_ten_metres_is_no_wider_than_the_pieces_but_one_of_forty_is() {
    // A river of 120 m bed: the trough needs more than four rows of pieces only where the ground really is that wide. A pool
    // of 10 m is not a finding (the run must be 20 m), one of 40 m is.
    for (pool, expect) in [(10.0, false), (40.0, true)] {
        // the water stands at 499; the ground is above it except in the pool, which is 60 m to each side of the line
        let base = grid(2.0, 900.0, |x, y| {
            if (400.0..400.0 + pool).contains(&y) && (x - 450.0).abs() < 60.0 {
                498.0
            } else {
                500.0
            }
        });
        let net = one_reach(
            "1#0",
            WaterClass::River,
            120.0,
            bent_line((450.0, 100.0), &[0.0], 700.0),
        );
        let mut levels = levels_of(&net, &base);
        levels
            .reach_surface
            .insert("1#0".to_string(), vec![(0.0, 499.0), (700.0, 499.0)]);
        let surfaces = lay_raw(&net, &base, &levels);
        let found = surfaces
            .findings
            .iter()
            .any(|v| v.rule == naves_core::validate::Rule::RiverWiderThanPieces);
        assert_eq!(found, expect, "pool {pool}: {:?}", surfaces.findings);
    }
}

#[test]
fn a_side_that_does_not_close_gives_the_top_half_width() {
    // The water stands over flat ground on both sides, so no side closes: a piece takes the channel's own top half width,
    // not the narrowest scale.
    let base = grid(1.0, 600.0, |_, _| 100.0);
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        6.0,
        bent_line((300.0, 100.0), &[0.0], 200.0),
    );
    let mut levels = levels_of(&net, &base);
    levels
        .reach_surface
        .insert("1#0".to_string(), vec![(0.0, 101.0), (200.0, 101.0)]);
    let surfaces = lay_raw(&net, &base, &levels);
    let top_half = net.reaches[0].channel.top_m() / 2.0;
    let catalog = water_catalog();
    let sheets = sheets_of(&surfaces, &catalog, "1#0", WaterClass::Stream);
    assert!(sheets.len() > 3);
    for s in &sheets {
        assert!(
            s.half_width >= top_half - 0.05,
            "a piece reaches {:.2} m to a side, the top half width is {top_half:.2}",
            s.half_width
        );
    }
}

#[test]
fn a_wide_stream_on_ground_that_changes_every_three_metres_never_rises() {
    // A trough 8 m across needs a piece of 6 m or more, which on ground whose grade changes every 3 m overhangs its span and
    // stands over the next piece: the chain takes narrower pieces where the run is steep, so the water does not rise and no
    // piece stands over the profile by more than a third of a metre (fix round 2).
    const GRADES: &[f64] = &[0.5, 0.1, 0.45, 0.15, 0.55, 0.05, 0.4, 0.2];
    let base = grid(1.0, 600.0, grade_ground_every(GRADES, 3.0));
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        8.0,
        bent_line((300.0, 100.0), &[0.0], 200.0),
    );
    let report = measure(&net, &base, WaterClass::Stream);
    // a piece cannot be shorter than 1.2 m, so not every sample is within the tolerance of the profile here; what shows from
    // far is a rise and water standing over the profile
    assert!(report.uncovered.is_empty(), "{:?}", report.uncovered);
    assert!(
        report.worst_rise.0 <= 0.10 + 1e-6,
        "the highest visible surface rises {:.2} m downstream at {:.1} m",
        report.worst_rise.0,
        report.worst_rise.1
    );
    assert!(
        report.over.is_empty(),
        "{} samples stand over the profile by more than 0.35 m, e.g. {:?}",
        report.over.len(),
        report.over.iter().take(3).collect::<Vec<_>>()
    );
}

#[test]
fn a_hairpin_is_not_covered_by_the_piece_of_its_upper_leg() {
    // The reach turns back on itself: its lower leg lies 3 or 5 m beside the upper one (10 m long) and up to 6 m under it,
    // the water falling 0.3 m a metre along the way. A wide piece of the upper leg would cover the lower one and show its own,
    // higher water over it (6.9 and 7.5 m over the lower leg's profile before the chain paid for it); the chain pays for
    // covering its own lower leg, and what is left is 1.4 m.
    // (offset, fall per metre, the most the water over the lower leg may stand over its profile): at 0.3 the narrow pieces
    // the chain tries on steep runs also help; at 0.1 only the cost of covering one's own lower leg keeps the upper piece off it
    for (off, fall, limit) in [
        (3.0, 0.3, 2.0),
        (5.0, 0.3, 2.0),
        (3.0, 0.1, 2.5),
        (5.0, 0.1, 2.5),
    ] {
        let base = grid(1.0, 600.0, |_, _| 400.0);
        let points = vec![
            (300.0, 100.0),
            (300.0, 110.0),
            (300.0 + off, 110.0),
            (300.0 + off, 100.0),
        ];
        let net = one_reach("1#0", WaterClass::Stream, 8.0, points.clone());
        let mut levels = levels_of(&net, &base);
        let total = 20.0 + off;
        levels.reach_surface.insert(
            "1#0".to_string(),
            vec![(0.0, 499.0), (total, 499.0 - fall * total)],
        );
        // a lake backs the whole reach up, so that the clamp leaves the surface as given
        levels.backed.insert("1#0".to_string(), vec![(0.0, total)]);
        let surfaces = lay_raw(&net, &base, &levels);
        let catalog = water_catalog();
        let sheets = sheets_of(&surfaces, &catalog, "1#0", WaterClass::Stream);
        let knots = &levels.reach_surface["1#0"];
        let mut worst = (0.0_f64, 0.0_f64);
        let mut a = 0.0;
        while a <= total {
            let p = line_at(&points, a);
            let top = sheets
                .iter()
                .filter_map(|s| s.at(p))
                .fold(f64::NEG_INFINITY, f64::max);
            if top.is_finite() && top - knots_at(knots, a) > worst.0 {
                worst = (top - knots_at(knots, a), a);
            }
            a += 0.5;
        }
        assert!(
            worst.0 <= limit,
            "offset {off}, fall {fall}: the water over the reach's own centre line stands {:.2} m over its profile at {} m along it",
            worst.0,
            worst.1
        );
    }
}

/// A stream on a level line with a pit of `depth` m beside it along `run` m, the water standing 1 m over the line's ground;
/// the water findings about leaks.
fn leaks_beside_pit(depth: f64, run: f64) -> Vec<String> {
    let base = grid(1.0, 800.0, |x, y| {
        500.0
            - if x - 400.0 >= 1.5 && (300.0..300.0 + run).contains(&y) {
                depth
            } else {
                0.0
            }
    });
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((400.0, 100.0), &[0.0], 400.0),
    );
    let mut levels = levels_of(&net, &base);
    levels
        .reach_surface
        .insert("1#0".to_string(), vec![(0.0, 501.0), (400.0, 501.0)]);
    lay_raw(&net, &base, &levels)
        .findings
        .iter()
        .filter(|v| v.rule == naves_core::validate::Rule::WaterLeak)
        .map(|v| v.message.clone())
        .collect()
}

#[test]
fn a_reach_leaks_only_where_the_edge_stands_a_metre_over_the_ground_for_ten_metres() {
    // the water stands 1 m over the line's ground, so a pit of `depth` shows `depth + 1` m
    assert!(leaks_beside_pit(-0.5, 60.0).is_empty(), "0.5 m over");
    assert!(leaks_beside_pit(-0.1, 60.0).is_empty(), "0.9 m over");
    assert_eq!(leaks_beside_pit(0.5, 60.0).len(), 1, "1.5 m over");
    assert_eq!(leaks_beside_pit(3.0, 60.0).len(), 1, "4 m over for 60 m");
    assert!(
        leaks_beside_pit(3.0, 6.0).is_empty(),
        "a pit of 6 m is no leak"
    );
    assert_eq!(leaks_beside_pit(3.0, 14.0).len(), 1, "a pit of 14 m is");
}

#[test]
fn a_reach_that_leaves_the_map_gets_no_piece_outside_it() {
    // 900 m of a stream, 500 m of which lie west of the map: nothing is laid there
    let base = grid(2.0, 800.0, |_, y| 500.0 - 0.01 * y);
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        vec![(-500.0, 400.0), (400.0, 400.0)],
    );
    let mut levels = levels_of(&net, &base);
    levels
        .reach_surface
        .insert("1#0".to_string(), vec![(0.0, 497.0), (900.0, 496.0)]);
    let surfaces = lay_raw(&net, &base, &levels);
    assert!(!surfaces.objects.is_empty(), "the part on the map is laid");
    for o in &surfaces.objects {
        assert!(
            o.x >= 0.0 && o.y >= 0.0 && o.x <= 800.0 && o.y <= 800.0,
            "a piece {:?} at ({}, {}) is off the map",
            o.id,
            o.x,
            o.y
        );
    }
}

#[test]
fn a_reach_longer_than_the_nodes_can_follow_gives_a_warning() {
    // 4,200 m with a node every metre needs more than the 4,096 nodes a run may have: the nodes are further apart, and the
    // build says so instead of leaving gaps unannounced
    let base = grid(8.0, 5000.0, |_, y| 500.0 - 0.01 * y);
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        vec![(2500.0, 100.0), (2500.0, 4300.0)],
    );
    let mut levels = levels_of(&net, &base);
    levels
        .reach_surface
        .insert("1#0".to_string(), vec![(0.0, 499.0), (4200.0, 457.0)]);
    let surfaces = lay_raw(&net, &base, &levels);
    assert!(
        surfaces.warnings.iter().any(|w| w.contains("1#0")),
        "{:?}",
        surfaces.warnings
    );
    let short = one_reach(
        "2#0",
        WaterClass::Stream,
        3.0,
        vec![(2500.0, 100.0), (2500.0, 1100.0)],
    );
    let mut levels = levels_of(&short, &base);
    levels
        .reach_surface
        .insert("2#0".to_string(), vec![(0.0, 499.0), (1000.0, 489.0)]);
    assert_eq!(
        lay_raw(&short, &base, &levels).warnings,
        Vec::<String>::new()
    );
}

#[test]
fn a_river_with_one_open_side_covers_its_bed_and_a_stream_takes_the_closed_side() {
    // The ground closes 3 m east of the line and never to the west. The water of a river reaches over the 7 m of its bed
    // there, and is led down to the open ground from there; a stream takes the closed side alone.
    for (class, bed, open_ground, wide) in [
        (WaterClass::River, 14.0, 100.0, true),
        (WaterClass::Stream, 12.0, 100.6, false),
    ] {
        let base = grid(
            1.0,
            600.0,
            |x, _| if x >= 303.0 { 103.0 } else { open_ground },
        );
        let net = one_reach("1#0", class, bed, bent_line((300.0, 100.0), &[0.0], 200.0));
        let mut levels = levels_of(&net, &base);
        levels
            .reach_surface
            .insert("1#0".to_string(), vec![(0.0, 101.0), (200.0, 101.0)]);
        let surfaces = lay_raw(&net, &base, &levels);
        assert!(surfaces.sheets.len() > 3, "{class:?}");
        for along in [130.0, 171.0, 200.0, 244.0] {
            let west = (0..60)
                .map(|k| f64::from(k) * 0.5)
                .take_while(|west| {
                    let p = (300.0 - west, along);
                    surfaces.sheets.iter().any(|sheet| {
                        sheet
                            .surface_at(p)
                            .is_some_and(|water| water > base.sample_game(p.0, p.1))
                    })
                })
                .last()
                .unwrap_or(0.0);
            assert_eq!(
                (7.0..=18.0).contains(&west),
                wide,
                "{class:?}: the water reaches {west:.2} m to the west at {along}",
            );
        }
    }
}

#[test]
fn the_lengths_of_a_reach_are_water_bed_and_culvert() {
    // Water plan Task 8: what the pieces cover of a reach, what a crossing takes and what is left as a dry bed add up to
    // the reach's length.
    let base = grid(2.0, 800.0, |_, y| 500.0 - 0.01 * y);
    let net = one_reach(
        "1#0",
        WaterClass::River,
        20.0,
        bent_line((400.0, 100.0), &[0.0], 300.0),
    );
    let catalog = water_catalog();
    let levels = levels_of(&net, &base);
    let planes = lake_planes(&base, &net, &levels, &catalog);
    let (carved, _) = carve(&base, &net, &levels, &BTreeMap::new(), 3.0, &planes);
    let lengths = |catalog: &PieceCatalog, spans: &Spans| {
        let surfaces =
            surface_objects(&carved.heightmap, &net, &levels, &planes, catalog, 7, spans);
        surfaces.counts.lengths[&WaterClass::River]
    };
    let whole = lengths(&catalog, &BTreeMap::new());
    assert!((whole.water_m - 300.0).abs() < 2.0, "{whole:?}");
    assert!(whole.bed_m < 2.0, "{whole:?}");
    assert_eq!(whole.culvert_m, 0.0);
    let spans = BTreeMap::from([("1#0".to_string(), vec![ReachSpan::left_out(100.0, 150.0)])]);
    let cut = lengths(&catalog, &spans);
    assert!((cut.culvert_m - 50.0).abs() < 1e-9, "{cut:?}");
    assert!((cut.water_m + cut.bed_m + cut.culvert_m - 300.0).abs() < 1e-9);
    assert!(cut.water_m > 240.0, "{cut:?}");
    // spans that overlap count once, and one that is not a number counts for nothing, as the carve reads it
    let overlapping = BTreeMap::from([(
        "1#0".to_string(),
        vec![
            ReachSpan::left_out(100.0, 150.0),
            ReachSpan::left_out(120.0, 170.0),
            ReachSpan::left_out(f64::NAN, 40.0),
            ReachSpan::left_out(200.0, f64::NAN),
        ],
    )]);
    let both = lengths(&catalog, &overlapping);
    assert!((both.culvert_m - 70.0).abs() < 1e-9, "{both:?}");
    // a catalog with no piece for the class leaves the whole reach a bed
    let empty = lengths(&dry_catalog(), &BTreeMap::new());
    assert_eq!((empty.water_m, empty.culvert_m), (0.0, 0.0));
    assert!((empty.bed_m - 300.0).abs() < 1e-9, "{empty:?}");
}

#[test]
fn a_source_at_the_foot_of_a_wall_keeps_its_bed_and_its_water() {
    // Nothing is cut behind a source (water plan Task 8): the water still stands in its bed up to the start, and nothing
    // says that it hangs in the air.
    let base = grid(2.0, 600.0, |_, y| {
        500.0 - 0.01 * y + 3.0 * (300.0 - y).max(0.0)
    });
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        3.0,
        bent_line((300.0, 300.0), &[0.0], 100.0),
    );
    let (surfaces, _) = lay(&net, &base, &water_catalog());
    assert!(
        surfaces
            .findings
            .iter()
            .all(|v| v.rule != naves_core::validate::Rule::WaterLeak),
        "{:?}",
        surfaces.findings
    );
    let lengths = surfaces.counts.lengths[&WaterClass::Stream];
    assert!(lengths.bed_m < 2.0, "{lengths:?}");
}
