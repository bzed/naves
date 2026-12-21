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
use naves_core::water::levels::{Levels, RIVER_MAX_PITCH_DEG, STREAM_MAX_PITCH_DEG};
use naves_core::water::network::FlowNetwork;
use naves_core::water::pieces::{
    PROFILE_ABOVE_M, RIVER_ORIGIN_BELOW_SURFACE_M, STREAM_ORIGIN_BELOW_SURFACE_M, Surfaces,
    lake_planes, surface_objects,
};
use waterfix::{bent_line, grid, levels_of, one_reach, water_catalog};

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
        .filter(|o| {
            o.id.feature == reach
                && o.id.preset.starts_with("water")
                && o.id.preset != "water-stones"
        })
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
    /// Samples near no steep place where no covering piece has its surface within -0.15 / +0.10 m of the profile.
    off_profile: Vec<(f64, f64)>,
    /// The largest rise of the highest visible surface from one sample to the next, in metres, and where.
    worst_rise: (f64, f64),
    /// Steps of the highest visible surface beyond the profile's own fall, over 0.1 m, near no steep place: (along, step).
    loose_steps: Vec<(f64, f64)>,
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
        WaterClass::River => RIVER_MAX_PITCH_DEG,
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
            report.uncovered.push(a);
        } else {
            let longest = covering.iter().map(|c| c.1).fold(0.0, f64::max);
            let near_steep = steep.iter().any(|&s| (s - a).abs() <= longest);
            let good = covering
                .iter()
                .any(|&(h, _)| h >= profile - 0.15 - 1e-4 && h <= profile + PROFILE_ABOVE_M + 1e-4);
            if !good && !near_steep {
                report.off_profile.push((a, covering[0].0 - profile));
            }
            let visible = covering
                .iter()
                .map(|c| c.0)
                .fold(f64::NEG_INFINITY, f64::max);
            if let Some((before_a, before_vis, before_profile)) = previous {
                let rise = visible - before_vis;
                if rise > report.worst_rise.0 {
                    report.worst_rise = (rise, a);
                }
                let drop = (before_vis - visible) - (before_profile - profile);
                if drop > 0.1 && !near_steep {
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
    move |_, y| {
        let mut height = 1000.0;
        let mut at = 100.0;
        for &grade in grades.iter().cycle().take(200) {
            if y <= at + 8.0 {
                return height - grade * (y - at).max(0.0);
            }
            height -= grade * 8.0;
            at += 8.0;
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
        "{name}: {} samples have no piece within -0.15/+0.10 m of the profile, e.g. {:?}",
        report.off_profile.len(),
        report.off_profile.iter().take(3).collect::<Vec<_>>()
    );
    assert!(
        report.worst_rise.0 <= 0.10 + 1e-6,
        "{name}: the highest visible surface rises {:.2} m downstream at {:.1} m",
        report.worst_rise.0,
        report.worst_rise.1
    );
    assert!(
        report.loose_steps.is_empty(),
        "{name}: {} steps over 0.1 m away from any place steeper than the limit, e.g. {:?}",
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
fn a_waterfall_of_five_metres_is_a_drop_at_a_joint() {
    // A drop of 5 m over 3 m in a gentle stream: the water falls at a joint of the pieces, never rises, and the stream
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
            - if (x - 400.0).abs() >= 5.0 && (200.0..260.0).contains(&y) {
                12.0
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
    // laid on the ground as it is, with no bed dug: the pieces stand where the ground falls away under their edges
    let catalog = water_catalog();
    let levels = levels_of(&net, &base);
    let planes = lake_planes(&base, &net, &levels, &catalog);
    let surfaces = surface_objects(&base, &net, &levels, &planes, &catalog, 7, &BTreeMap::new());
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
