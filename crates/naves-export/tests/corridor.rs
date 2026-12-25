// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The corridor step in the build: the road beside a railway gives way, the track is held, and the junction, the level
//! crossing and the overlaid end come out of the placement as they were (spec 5.1 to 5.5).

#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    reason = "test code; failing loudly is the point, and the mean of a handful of places loses no precision"
)]

mod common;

use common::{
    KEPT_ROAD_GAP_M, SECOND_TRACK_X_M, Ways, bed_track_project, build_digests, capture_events,
    copy_dir, corridor_kept_project, corridor_project, doc_of, far_road_project, golden_text,
    kept_road_project, leaning_road_project, level_crossing_project, project, project_full, quiet,
    rail_chain_project, read_report, setup, signal_project, sloped_corridor_project, stages, tree,
    two_kept_roads_project, two_reverted_groups_project, two_tracks_project, unrailed_project,
    without_report,
};
use naves_core::catalog::Family;
use naves_core::corridor::{Channel, Kind, WaterClass};
use naves_core::features::FeatureKind;
use naves_core::heightmap::MapGeo;
use naves_core::objects::{Override, Overrides, PinnedEdit, PlacedObject};
use naves_core::project::Project;
use naves_core::roadfit::FitRules;
use naves_core::validate::Rule;
use naves_export::build::build_with;
use naves_export::corridor_stage::{Pass2Skip, RevertedIn};
use naves_export::generate::{Generated, Stages, generate_with};

/// The clearance a track keeps from the edge of a road, in metres (spec 4.2): what the corridor step makes room for.
const CLEAR_M: f64 = naves_core::railclear::RAIL_ROAD_CLEARANCE_M;

/// The place a build put at `map` (x, y), in the fixture's own OpenStreetMap metres: the inverse of [`at`].
fn drawn(frame: &MapGeo, map: (f64, f64)) -> (f64, f64) {
    let (lat, lon) = frame.to_geo(map.0, map.1).unwrap();
    doc_of(lat, lon)
}

/// The projection of the build of `p`.
fn frame_of(p: &Project) -> MapGeo {
    MapGeo::new(p).unwrap()
}

/// The corridor step on, the rest of the build as it is.
fn on() -> Stages {
    Stages {
        corridor: true,
        ..stages(true)
    }
}

/// The corridor step off: the build as it was before it existed.
fn off() -> Stages {
    Stages {
        corridor: false,
        ..stages(true)
    }
}

/// Every rail line of `out`, in map metres.
fn rail_lines(out: &Generated) -> Vec<Vec<(f64, f64)>> {
    out.features
        .iter()
        .filter_map(|f| match f.kind {
            FeatureKind::Rail { .. } => Some(f.points.clone()),
            _ => None,
        })
        .collect()
}

/// The distance of `at` from the nearest of `lines`, in metres.
fn distance_to_lines(at: (f64, f64), lines: &[Vec<(f64, f64)>]) -> f64 {
    lines
        .iter()
        .filter_map(|line| naves_core::railclear::distance_to(at, line))
        .fold(f64::INFINITY, f64::min)
}

/// The middle of a piece.
fn middle(start: (f64, f64), end: (f64, f64)) -> (f64, f64) {
    (f64::midpoint(start.0, end.0), f64::midpoint(start.1, end.1))
}

/// The `y` the fixture draws the road beside the track at, in the build's map metres converted back to the fixture's
/// OpenStreetMap metres: the line of its pieces where the T junction is.
fn with_road_y(out: &Generated, frame: &MapGeo) -> f64 {
    let mut ys: Vec<f64> = out
        .pieces
        .iter()
        .filter(|piece| piece.family == Family::Asf1)
        .map(|piece| drawn(frame, middle(piece.start, piece.end)))
        .filter(|at| (280.0..=320.0).contains(&at.0))
        .map(|at| at.1)
        .collect();
    ys.sort_by(f64::total_cmp);
    ys.first().copied().unwrap_or(f64::NAN)
}

/// How many violations of `rule` the build has.
fn count(out: &Generated, rule: Rule) -> usize {
    out.violations.iter().filter(|v| v.rule == rule).count()
}

/// The end cap of the road whose stretch id starts with `way`, in the fixture's OpenStreetMap metres: the object the build
/// puts where the road stops (the last slot of the stretch, the model of a road's end).
fn end_cap_of(out: &Generated, frame: &MapGeo, way: &str) -> (f64, f64) {
    let caps: Vec<&PlacedObject> = out
        .objects
        .iter()
        .filter(|object| {
            object.model.contains("konec")
                && object
                    .id
                    .as_ref()
                    .is_some_and(|id| id.feature.starts_with(way) && id.slot == u32::MAX)
        })
        .collect();
    assert!(!caps.is_empty(), "no end cap for {way}");
    let cap = caps.first().copied().unwrap();
    drawn(frame, (cap.x, cap.y))
}

/// The objects that join two stretches: a junction piece, whose id names both (`road/<a>|<b>/0`).
fn junction_objects(out: &Generated) -> Vec<&PlacedObject> {
    out.objects
        .iter()
        .filter(|object| {
            object
                .id
                .as_ref()
                .is_some_and(|id| id.feature.contains('|'))
        })
        .collect()
}

#[test]
fn a_road_beside_the_track_is_built_clear_of_it() {
    let (_dir, env, proj) = setup();
    let p = corridor_project(&proj);
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let frame = frame_of(&p);
    let rails = rail_lines(&out);
    assert!(!rails.is_empty(), "the fixture has a railway");
    // the fit keeps a piece within its rules, so the room its centre keeps is the room less the road's tolerance
    let tolerance = FitRules::road().lateral_tolerance_m;
    let mut checked = 0;
    for piece in &out.pieces {
        let at_drawn = drawn(&frame, middle(piece.start, piece.end));
        // the road beside the track (way 50): not the track that crosses it at x = 230, not the level crossing at
        // x = 400
        if !(250.0..=392.0).contains(&at_drawn.0) || !(180.0..=202.0).contains(&at_drawn.1) {
            continue;
        }
        if piece.family != Family::Asf1 {
            continue;
        }
        checked += 1;
        let distance = distance_to_lines(middle(piece.start, piece.end), &rails);
        assert!(
            distance >= CLEAR_M + piece.width / 2.0 - tolerance,
            "the road piece at ({:.1}, {:.1}) is {distance:.2} m from the track's line",
            at_drawn.0,
            at_drawn.1
        );
    }
    assert!(checked > 0, "the fixture has a road beside the track");
    // and the build finds no run where the track lacks its room to a road, and no track piece on a road
    assert_eq!(
        count(&out, Rule::RoadRailConflict),
        0,
        "{:?}",
        out.violations
    );
    assert_eq!(count(&out, Rule::RailPieceOnRoad), 0);
    // the step moved the road and says so
    let report = out.corridor.as_ref().expect("a corridor report");
    assert!(report.before.iter().any(|run| run.short_m > 0.0));
    assert!(
        report
            .moved
            .iter()
            .any(|moved| moved.kind == Kind::Road && moved.id.starts_with("50:")),
        "{:?}",
        report.moved
    );
}

#[test]
fn a_moved_junction_still_gets_its_piece() {
    let (_dir, env, proj) = setup();
    let p = corridor_project(&proj);
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let frame = frame_of(&p);
    assert_eq!(count(&out, Rule::RoadGap), 0, "{:?}", out.violations);
    // the road beside the track where the T junction is, and the junction itself: it moved with its through road, so it
    // is no longer at y = 198
    let y_of_road = with_road_y(&out, &frame);
    let junction = (300.0, y_of_road);
    // the junction is the piece that joins the two stretches of the through road (way 50): its id names both of them
    let pieces = junction_objects(&out);
    assert_eq!(pieces.len(), 1, "{:?}", pieces.len());
    let piece = pieces.first().unwrap();
    let id = piece.id.as_ref().unwrap();
    let joined: Vec<&str> = id.feature.split('|').collect();
    assert_eq!(joined.len(), 2, "{}", id.feature);
    assert!(
        joined.iter().all(|part| part.starts_with("50:")),
        "{joined:?}"
    );
    // the model is the T piece of those surfaces: the two roads of the junction, not a stray object of another road
    assert!(piece.model.contains("kr_t_"), "{}", piece.model);
    assert!(piece.model.contains("asf1"), "{}", piece.model);
    assert!(piece.model.contains("city"), "{}", piece.model);
    // and it stands at the junction, which moved
    let at = drawn(&frame, (piece.x, piece.y));
    assert!(
        (at.0 - junction.0).abs() <= 1.5 && (at.1 - junction.1).abs() <= 1.5,
        "the junction piece is at ({:.1}, {:.1}), not at ({:.1}, {:.1})",
        at.0,
        at.1,
        junction.0,
        junction.1
    );
    // its three arms end at it: the two of the road and the one of the street
    let arms = out
        .pieces
        .iter()
        .flat_map(|piece| [piece.start, piece.end])
        .map(|end| drawn(&frame, end))
        .filter(|end| (end.0 - junction.0).abs() <= 10.0 && (end.1 - junction.1).abs() <= 10.0)
        .count();
    assert!(
        arms >= 3,
        "the junction at ({:.1}, {:.1}) has {arms} arm ends",
        junction.0,
        junction.1
    );
    assert!(
        (junction.1 - 198.0).abs() > 5.0,
        "the junction did not move: y = {:.1}",
        junction.1
    );
}

#[test]
fn the_level_crossing_keeps_its_block_and_barriers() {
    let (_dir, env, proj) = setup();
    let p = corridor_project(&proj);
    let with = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let (_dir2, env2, proj2) = setup();
    let p2 = corridor_project(&proj2);
    let without = generate_with(&proj2, &p2, &env2.tools(), off(), &quiet).unwrap();
    // the objects of the crossing, by model: the block and the barriers stand where they stand without the step. The pieces of
    // track beside them are not compared, nor are ids: the track moves as a whole line (spec 5.3) and may bend away right
    // outside the 10 m the crossing holds, which changes the pieces next to the block and the slot of each
    let near = |p: &Project, out: &Generated| -> Vec<String> {
        let frame = frame_of(p);
        out.objects
            .iter()
            .filter(|object| {
                let at = drawn(&frame, (object.x, object.y));
                (at.0 - 400.0).abs() <= 20.0 && (at.1 - 200.0).abs() <= 20.0
            })
            .map(|object| object.model.clone())
            .filter(|model| model.contains("rail_crossing"))
            .collect()
    };
    let (mine, theirs) = (near(&p, &with), near(&p2, &without));
    assert!(!theirs.is_empty(), "the fixture has a level crossing");
    assert_eq!(mine, theirs);
}

#[test]
fn a_build_without_neighbours_is_unchanged() {
    // the two fixtures of `tests/generate.rs`: the rail one, whose roads are hundreds of metres from its lines, and the
    // road one, which has a single road and so no pair of members. In neither are two members neighbours, so the step
    // has no group and the build is the one it was before the step existed
    for (label, rail) in [("the rail fixture", true), ("the road fixture", false)] {
        let (_dir, env, proj) = setup();
        let p = project(&proj, rail);
        let with = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
        assert!(with.corridor.is_none(), "{label}: {:?}", with.corridor);
        let (_dir2, env2, proj2) = setup();
        let p2 = project(&proj2, rail);
        let without = generate_with(&proj2, &p2, &env2.tools(), off(), &quiet).unwrap();
        assert_eq!(golden_text(&with), golden_text(&without), "{label}");
        // and every file of the build is the same, byte for byte, `report.json` whole: both projects are the same fixture,
        // so no key of it may differ
        build_with(&proj, &env.tools(), on(), &quiet).unwrap();
        // each project makes its own signing key on its first build: the second signs with the key of the first
        copy_dir(&proj.join("secrets"), &proj2.join("secrets"));
        build_with(&proj2, &env2.tools(), off(), &quiet).unwrap();
        // `logs/` are the tools' own, and nothing else is left as it is by another reach
        let files = |dir: &std::path::Path| -> Vec<(String, Vec<u8>)> {
            tree(&dir.join("build"))
                .into_iter()
                .filter(|(name, _)| !name.starts_with("logs/"))
                .collect()
        };
        let (a, b) = (files(&proj), files(&proj2));
        assert!(a.iter().any(|(name, _)| name == "report.json"), "{label}");
        assert_eq!(
            a.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            b.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            "{label}"
        );
        for ((name, left), (_, right)) in a.iter().zip(&b) {
            assert!(left == right, "{label}: {name} differs");
        }
    }
}

// the step makes room for a track or for water: a map with neither is built as if the step did not exist, however close
// its roads run, also beside an abandoned trackbed
#[test]
fn a_map_without_a_track_is_built_as_without_the_step() {
    for (label, trackbed) in [("roads only", false), ("an abandoned trackbed", true)] {
        let (_dir, env, proj) = setup();
        let p = unrailed_project(&proj, trackbed);
        let with = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
        assert!(with.corridor.is_none(), "{label}: {:?}", with.corridor);
        let (_dir2, env2, proj2) = setup();
        let p2 = unrailed_project(&proj2, trackbed);
        let without = generate_with(&proj2, &p2, &env2.tools(), off(), &quiet).unwrap();
        assert_eq!(golden_text(&with), golden_text(&without), "{label}");
    }
}

#[test]
fn a_road_ending_under_a_moved_road_stays_hidden() {
    // way 53 is a track that ends under the road beside the track: it shares no node with it and no junction piece joins
    // the two, so its last piece and its end cap lie under the road's surface. The road moves away from the track, and
    // both have to be under the moved road afterwards: the placement works the end out anew from the moved line
    let (_dir, env, proj) = setup();
    let p = corridor_project(&proj);
    let with = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let (_dir2, env2, proj2) = setup();
    let p2 = corridor_project(&proj2);
    let without = generate_with(&proj2, &p2, &env2.tools(), off(), &quiet).unwrap();
    let (frame, frame2) = (frame_of(&p), frame_of(&p2));
    let half = Family::Asf1.width_m() / 2.0;
    for (label, out, frame) in [
        ("without the step", &without, &frame2),
        ("with the step", &with, &frame),
    ] {
        // the cap is under the road: within its half width of the road's centre line
        let y_of_road = with_road_y(out, frame);
        let (x, y) = end_cap_of(out, frame, "53:");
        assert!(
            (y - y_of_road).abs() <= half,
            "{label}: the end cap at ({x:.1}, {y:.1}) is not under the road at y = {y_of_road:.1}"
        );
        // and its end is cut under the road: no corner of it shows, and it is no gap
        assert_eq!(
            count(out, Rule::OverlayEndShows),
            0,
            "{label}: {:?}",
            out.violations
        );
        assert_eq!(
            count(out, Rule::RoadGap),
            0,
            "{label}: {:?}",
            out.violations
        );
        // no junction piece joins the track road to the road beside the track: the pair is overlaid, not joined
        assert!(
            junction_objects(out).iter().all(|piece| {
                let feature = piece
                    .id
                    .as_ref()
                    .map(|id| id.feature.clone())
                    .unwrap_or_default();
                !(feature.contains("53:") && feature.contains("50:"))
            }),
            "{label}: a junction piece joins way 53 to way 50"
        );
    }
    // no fold: the side road is drawn with a point every 3.8 m, so a piece that took the whole shift would turn back on
    // itself — it would run south. Way 53 is a member of the step itself (its own end is short of the track, and its end
    // follows the road), so its pieces leave the line it is drawn on by the couple of metres the step moves it; they may not
    // run back, and they stay on its own line, one piece after the next
    let side: Vec<((f64, f64), (f64, f64))> = with
        .pieces
        .iter()
        .filter(|piece| piece.family == Family::Mud)
        .map(|piece| (drawn(&frame, piece.start), drawn(&frame, piece.end)))
        .filter(|(a, b)| (a.0 - 230.0).abs() <= 2.0 && (b.0 - 230.0).abs() <= 2.0)
        .collect();
    assert!(!side.is_empty(), "way 53 has no piece near x = 230");
    for (a, b) in &side {
        assert!(b.1 >= a.1, "a piece of way 53 runs back: {a:?} to {b:?}");
    }
    for pair in side.windows(2) {
        assert!(
            (pair[0].1.0 - pair[1].0.0).abs() <= 0.01 && (pair[0].1.1 - pair[1].0.1).abs() <= 0.01,
            "the pieces of way 53 do not follow each other: {:?} then {:?}",
            pair[0].1,
            pair[1].0
        );
    }
    let (cap_x, _) = end_cap_of(&with, &frame, "53:");
    assert!(
        (cap_x - 230.0).abs() <= 1.0,
        "the end cap stands at x = {cap_x:.1}, far off the line of way 53"
    );
    // the followed road is a moved member and is listed as one, and nothing new lacks room to the track
    let report = with.corridor.as_ref().expect("a corridor report");
    let followed = report
        .moved
        .iter()
        .find(|moved| moved.id.starts_with("53:"))
        .unwrap_or_else(|| panic!("way 53 is not listed: {:?}", report.moved));
    assert!(
        followed.furthest_m > 5.0,
        "way 53 is listed as moved by {} m",
        followed.furthest_m
    );
    assert_eq!(
        with.violations
            .iter()
            .filter(|v| v.rule == Rule::RoadRailConflict && v.message.contains("53:"))
            .count(),
        0,
        "{:?}",
        with.violations
    );
    // the road moved, and the cap went with it: it is the road's move that keeps it hidden
    let (moved_y, was_y) = (with_road_y(&with, &frame), with_road_y(&without, &frame2));
    assert!(
        (moved_y - was_y).abs() > 5.0,
        "the road beside the track did not move: y = {moved_y:.1} against {was_y:.1}"
    );
    let (_, cap_now) = end_cap_of(&with, &frame, "53:");
    let (_, cap_was) = end_cap_of(&without, &frame2, "53:");
    assert!(
        (cap_now - cap_was).abs() > 5.0,
        "the end cap stayed at y = {cap_was:.1} while the road moved: {cap_now:.1}"
    );
}

#[test]
fn a_held_road_does_not_move_at_all() {
    // the road beside the track is made by hand (`naves:keep=yes` through `edits/ways.toml`): every member that is short
    // of the track is held, so nothing may move — its ends included, which is what a hold that ends at the line's end has
    // to catch
    let (_dir, env, proj) = setup();
    let p = corridor_kept_project(&proj);
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = out.corridor.as_ref().expect("a corridor report");
    assert!(!report.before.is_empty(), "no run is listed");
    // the held road is no member that moves: what lacks room to the track is held with it, its ends included, which is what a
    // hold that ends at the line's end has to catch. The railway is not held: it moves as a whole where the roads cannot make
    // the room (spec 5.3), which is what makes the room here
    assert!(
        report
            .moved
            .iter()
            .all(|moved| !moved.id.starts_with("50:")),
        "{:?}",
        report.moved
    );
    assert!(
        report.moved.iter().any(|moved| moved.kind == Kind::Rail),
        "{:?}",
        report.moved
    );
    // the move of the track is one line's, capped at the most a line is moved: here that is not enough for the room, so
    // what is left short is still short after the step, and it is reported with the road it lacks room to — as an
    // exception, because the step knows why (the road is kept, spec 5.5)
    assert!(
        !report.after.is_empty(),
        "the track made the room the held road does not: {:?}",
        report.moved
    );
    let explained: Vec<&str> = out
        .violations
        .iter()
        .filter(|v| v.rule == Rule::CorridorException)
        .map(|v| v.message.as_str())
        .collect();
    assert!(
        explained.iter().any(|message| message.contains("50:")),
        "no exception names the held road: {explained:?}"
    );
    assert!(
        explained
            .iter()
            .any(|message| message.contains("`naves:keep=yes`")),
        "the exception does not say what to do about a kept way: {explained:?}"
    );
    // and the run of that road is no conflict any more: the step knows why it is short
    assert!(
        !out.violations
            .iter()
            .any(|v| v.rule == Rule::RoadRailConflict && v.message.contains("50:")),
        "{:?}",
        out.violations
    );
    // and the road is still on the line OpenStreetMap draws it on
    let frame = frame_of(&p);
    let y_of_road = with_road_y(&out, &frame);
    assert!(
        (y_of_road - 198.0).abs() <= 1.5,
        "the held road left its line: y = {y_of_road:.1}"
    );
}

#[test]
fn the_report_lists_the_moved_road() {
    let (_dir, env, proj) = setup();
    let _p = corridor_project(&proj);
    build_with(&proj, &env.tools(), on(), &quiet).unwrap();
    let text = std::fs::read_to_string(proj.join("build/report.json")).unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    let corridor = report
        .get("corridor")
        .unwrap_or_else(|| panic!("no corridor section in {text}"));
    let moved = corridor.get("moved").unwrap().as_array().unwrap();
    let road = moved
        .iter()
        .find(|entry| {
            entry
                .get("id")
                .and_then(|id| id.as_str())
                .is_some_and(|id| id.starts_with("50:"))
        })
        .unwrap_or_else(|| panic!("the road beside the track is not listed: {moved:?}"));
    assert_eq!(road.get("kind").unwrap().as_str(), Some("road"));
    let furthest = road.get("furthest_m").unwrap().as_f64().unwrap();
    assert!(furthest > 5.0, "{furthest}");
    // how far it went sideways, which is what the 20 m a road may move bounds: the furthest any point of the drawn line lies
    // from the moved one, never more than the displacement of a sample (that one slides along the line as well)
    let sideways = road
        .get("sideways_m")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or_else(|| panic!("no sideways move in {road}"));
    assert!(
        sideways > 5.0 && sideways <= furthest + 1e-9 && sideways <= 20.0 + 1e-6,
        "{sideways} {furthest}"
    );
    // where the members were short of each other before the step, and nothing dropped yet
    let before = corridor.get("before").unwrap().as_array().unwrap();
    assert_ne!(before.len(), 0, "no run is listed");
    let dropped = corridor.get("dropped").unwrap().as_array().unwrap();
    assert_eq!(dropped.len(), 0, "{dropped:?}");
    // no neighbours, no section: the rail fixture's report is what it was
    let (_dir2, env2, proj2) = setup();
    let _p2 = project(&proj2, true);
    build_with(&proj2, &env2.tools(), on(), &quiet).unwrap();
    let text = std::fs::read_to_string(proj2.join("build/report.json")).unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(report.get("corridor").is_none(), "{text}");
}

#[test]
fn overrides_on_a_moved_stretch_warn_once() {
    let (_dir, env, proj) = setup();
    let p = corridor_project(&proj);
    // the stretch of the road beside the track, as the build names it
    let first = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let road = first
        .corridor
        .as_ref()
        .expect("a corridor report")
        .moved
        .iter()
        .find(|moved| moved.kind == Kind::Road && moved.id.starts_with("50:"))
        .expect("the road beside the track moved")
        .clone();
    let id = format!("road/{}/0", road.id).parse().unwrap();
    let edits = Overrides {
        edits: vec![PinnedEdit {
            id,
            // the model the object had when the edit was made
            generated_model: first
                .objects
                .iter()
                .find(|object| object.id.as_ref().is_some_and(|id| id.feature == road.id))
                .map_or_else(String::new, |object| object.model.clone()),
            generated_at: (200.0, 198.0),
            generated_yaw: 0.0,
            edit: Override::Moved {
                x: 200.0,
                y: 198.0,
                yaw: 0.0,
            },
        }],
    };
    edits.save(&proj).unwrap();
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let said: Vec<&String> = out
        .warnings
        .iter()
        .filter(|warning| warning.contains(road.id.as_str()))
        .collect();
    assert_eq!(said.len(), 1, "{:?}", out.warnings);
    assert!(said[0].contains("moved"), "{}", said[0]);
    assert!(
        said[0].contains("slots may now name other pieces"),
        "{}",
        said[0]
    );
}

#[test]
fn the_placement_as_built_runs_the_corridor_step_the_build_runs() {
    let (_dir, env, proj) = setup();
    let p = corridor_project(&proj);
    let tools = env.tools();
    let out = generate_with(&proj, &p, &tools, on(), &quiet).unwrap();
    let built = out
        .corridor
        .as_ref()
        .expect("the build has a corridor report");
    assert!(!built.moved.is_empty(), "the fixture's road moves aside");
    let frame = frame_of(&p);
    let data = naves_core::osmcopy::project_data(&proj, &p).unwrap();
    let read = naves_export::generate::read_as_built(
        &proj,
        &p,
        &frame,
        true,
        false,
        data.as_deref(),
        &quiet,
    )
    .unwrap();
    let catalog = naves_export::catalog_read::road_catalog(&tools, &tools.cache_dir).unwrap();
    let plan = naves_export::generate::plan_roads_as_built(
        &read,
        &p,
        &catalog,
        &out.base,
        &[],
        &frame,
        on(),
        &[],
        &quiet,
    )
    .unwrap();
    let planned = plan
        .corridor
        .as_ref()
        .expect("the placement has a corridor report");
    assert_eq!(
        planned.json(),
        built.json(),
        "the placement's corridor step is the build's"
    );
    // the plain placement has no rail member: nothing to move
    let roads_only = naves_export::generate::plan_roads_with(
        &naves_core::features::road_features(
            &naves_core::osm::ways_from(data.as_deref().unwrap(), frame.window(100.0).unwrap()),
            &frame,
            p.map_size_m(),
        ),
        &catalog,
        &out.base,
        &[],
        &[],
        &frame,
        on(),
        &[],
        &quiet,
    )
    .unwrap();
    assert!(roads_only.corridor.is_none());
}

/// The track pieces of `out`: the objects the rail stage made (`rail/<stretch>/<slot>`).
fn rail_objects(out: &Generated) -> Vec<&PlacedObject> {
    out.objects
        .iter()
        .filter(|object| object.id.as_ref().is_some_and(|id| id.preset == "rail"))
        .collect()
}

/// [`rail_objects`] whose place lies in `within` of the fixture's own OpenStreetMap metres, as (drawn place, model).
fn rail_pieces(
    out: &Generated,
    frame: &MapGeo,
    within: &dyn Fn((f64, f64)) -> bool,
) -> Vec<((f64, f64), String)> {
    rail_objects(out)
        .into_iter()
        .map(|object| (drawn(frame, (object.x, object.y)), object.model.clone()))
        .filter(|(at, _)| within(*at))
        .collect()
}

/// The room a single track keeps from the edge of a road of `family`, in metres (spec 4.2): the road's half width, its verge,
/// the track's shoulder and half its bed. For the 6 m track of the fixture's roads it is the 9.0 m of the plan.
fn room_of(family: Family) -> f64 {
    family.width_m() / 2.0
        + naves_core::corridor::ROAD_MARGIN_M
        + naves_core::corridor::RAIL_MARGIN_M
        + naves_core::rail::RAIL_BED_SINGLE_M / 2.0
}

#[test]
fn a_kept_road_on_the_track_moves_the_rail_or_is_reported() {
    // the road is held (`naves:keep=yes`), so the track is the one that gives way: it moves the 6 m the room needs, and the
    // track the fit makes of the moved line is the line the step measured
    let (_dir, env, proj) = setup();
    let p = kept_road_project(&proj, false);
    let tools = env.tools();
    let out = generate_with(&proj, &p, &tools, on(), &quiet).unwrap();
    let frame = frame_of(&p);
    let catalog = naves_export::catalog_read::road_catalog(&tools, &tools.cache_dir).unwrap();
    let tolerance = FitRules::for_family(&catalog, Family::Rail).lateral_tolerance_m;
    let road_m = 200.0 + KEPT_ROAD_GAP_M;
    let room = room_of(Family::Grav);
    // the pieces over the middle 300 m of the track: the room from the road's line, less the fit's tolerance
    let middle = rail_pieces(&out, &frame, &|at| (300.0..=600.0).contains(&at.1));
    assert!(!middle.is_empty(), "the fixture has a track");
    for (at, _) in &middle {
        let distance = (at.0 - road_m).abs();
        assert!(
            distance >= room - tolerance,
            "the track piece at ({:.1}, {:.1}) is {distance:.2} m from the road, not {:.2} m",
            at.0,
            at.1,
            room - tolerance
        );
    }
    // the fit follows the moved line: no kink, and no piece left out of it. The moved line is the straight track with an S
    // taper at each end, a few centimetres longer than the pieces of its set add up to (the last piece here ends 0.08 m short
    // of its line), which the placement reports as `rail_gap` with the miss: no other `rail_gap` may stand
    assert_eq!(count(&out, Rule::RailKink), 0, "{:?}", out.violations);
    for violation in out.violations.iter().filter(|v| v.rule == Rule::RailGap) {
        assert!(
            violation.message.contains("do not add up to its length"),
            "{}",
            violation.message
        );
    }
    assert_eq!(
        count(&out, Rule::RoadRailConflict),
        0,
        "{:?}",
        out.violations
    );
    // the step says the track moved
    let report = out.corridor.as_ref().expect("a corridor report");
    assert!(
        report
            .moved
            .iter()
            .any(|moved| moved.kind == Kind::Rail && moved.id.starts_with("100:")),
        "{:?}",
        report.moved
    );
    // with a held road on each side of the track instead there is no room to move into: what the track lacks is reported with
    // both ids, and the cause the step can name is the hold — a `corridor_exception`, not a `road_rail_conflict` (spec 5.5)
    let (_dir2, env2, proj2) = setup();
    let p2 = kept_road_project(&proj2, true);
    let both = generate_with(&proj2, &p2, &env2.tools(), on(), &quiet).unwrap();
    let explained: Vec<&str> = both
        .violations
        .iter()
        .filter(|v| v.rule == Rule::CorridorException)
        .map(|v| v.message.as_str())
        .collect();
    assert!(!explained.is_empty(), "{:?}", both.violations);
    for id in ["101:", "102:"] {
        assert!(
            explained
                .iter()
                .any(|message| message.starts_with("railway stretch 100:") && message.contains(id)),
            "no exception names {id}: {explained:?}"
        );
    }
    assert!(
        explained
            .iter()
            .all(|message| message.contains("kept as it is drawn")),
        "{explained:?}"
    );
    // and no run of the step is a conflict any more: the step knows why each of them is short
    assert_eq!(
        count(&both, Rule::RoadRailConflict),
        0,
        "{:?}",
        both.violations
    );
    // nor is one of them a `rail_piece_on_road`: the run the step explains is that exception, told once
    let on_road: Vec<&str> = both
        .violations
        .iter()
        .filter(|v| v.rule == Rule::RailPieceOnRoad)
        .map(|v| v.message.as_str())
        .collect();
    assert!(
        on_road
            .iter()
            .all(|message| !message.contains("101:") && !message.contains("102:")),
        "the explained run is still a rail_piece_on_road: {on_road:?}"
    );
}

#[test]
fn the_second_pass_solves_only_the_neighbourhood_of_the_track() {
    // a held road beside the track and a chain of roads that goes on from its end: all of them are one group, but the second
    // pass frees the track, the roads beside it and the road that shares a node with those, and holds the one beyond
    let (_dir, env, proj) = setup();
    let p = far_road_project(&proj);
    let tools = env.tools();
    let out = generate_with(&proj, &p, &tools, on(), &quiet).unwrap();
    let report = out.corridor.as_ref().expect("a corridor report");
    let group = report
        .pass2
        .iter()
        .find(|group| group.skipped.is_none() && !group.rails.is_empty())
        .unwrap_or_else(|| panic!("no group of the second pass: {:?}", report.pass2));
    assert_eq!(group.members, 5, "the fixture has five members in a group");
    let sub = group.subs.first().expect("a sub-group was solved");
    assert_eq!(
        sub.members, 4,
        "the road beyond the neighbourhood is in the sub-group: {sub:?}"
    );
    assert!(
        !report
            .moved
            .iter()
            .any(|moved| moved.id.starts_with("106:")),
        "the far road moved: {:?}",
        report.moved
    );
}

#[test]
fn two_groups_that_both_move_their_rail_keep_both_moves() {
    // two tracks far apart, each with a held road 3 m beside it: both groups make their railway move in the second pass. The
    // refit of the second group starts from the plain fit with the first group's move kept, so both tracks are built moved
    let (_dir, env, proj) = setup();
    let p = two_kept_roads_project(&proj);
    let tools = env.tools();
    let out = generate_with(&proj, &p, &tools, on(), &quiet).unwrap();
    let frame = frame_of(&p);
    let catalog = naves_export::catalog_read::road_catalog(&tools, &tools.cache_dir).unwrap();
    let tolerance = FitRules::for_family(&catalog, Family::Rail).lateral_tolerance_m;
    let room = room_of(Family::Grav);
    let report = out.corridor.as_ref().expect("a corridor report");
    for (way, x) in [("100:", 200.0), ("200:", SECOND_TRACK_X_M)] {
        assert!(
            report
                .moved
                .iter()
                .any(|moved| moved.kind == Kind::Rail && moved.id.starts_with(way)),
            "the report does not say that the track {way} moved: {:?}",
            report.moved
        );
        let road_m = x + KEPT_ROAD_GAP_M;
        let middle = rail_pieces(&out, &frame, &|at| {
            (300.0..=600.0).contains(&at.1) && (at.0 - x).abs() < 20.0
        });
        assert!(!middle.is_empty(), "the fixture has a track at x = {x}");
        for (at, _) in &middle {
            let distance = (at.0 - road_m).abs();
            assert!(
                distance >= room - tolerance,
                "the track {way} is built {distance:.2} m from its road at ({:.1}, {:.1}): it is on its plain line",
                at.0,
                at.1
            );
        }
    }
}

/// The two-track station of the railway work built with `stages`: no platform finding and the two ends of its one platform.
fn check_platform_room(stages: Stages) {
    // the two-track station of the railway work: a platform between its track and a loop 7.5 m from it. The loop lacks 0.2 m of
    // the platform's room and is moved away from it; the corridor step measures the platform as a widening of its track's side
    // (an `Extra`), so the same two platforms of two ends are made
    let (_dir, env, proj) = setup();
    let p = project_full(
        &proj,
        Ways {
            rail: false,
            road: false,
            crossing: true,
            station: Some((7.5, true)),
            short: false,
            beside: false,
            bridges: false,
            grade: false,
            lake: false,
            tunnel: false,
            edge: None,
            deep: false,
            kinked: false,
            trackbed_crossed: false,
            hillside: None,
            tilt: None,
            corridor: false,
            water: false,
        },
    );
    let out = generate_with(&proj, &p, &env.tools(), stages, &quiet).unwrap();
    let findings: Vec<&str> = out
        .violations
        .iter()
        .filter(|v| v.message.starts_with("platform at"))
        .map(|v| v.message.as_str())
        .collect();
    assert!(findings.is_empty(), "{findings:?}");
    let starts = out
        .objects
        .iter()
        .filter(|o| o.model == naves_core::rail::PLATFORM_START_MODEL)
        .count();
    assert_eq!(starts, 4, "one platform of two ends");
}

#[test]
fn the_railway_moves_as_a_whole_through_a_plain_join() {
    // two stretches of track that join at a plain node (a degree-2 node where the number of tracks changes), a held road beside
    // both: the second pass frees them together, so the join moves with them and stays closed, and the move is kept
    let (_dir, env, proj) = setup();
    let p = rail_chain_project(&proj);
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = out.corridor.as_ref().expect("a corridor report");
    for way in ["100:", "101:"] {
        assert!(
            report
                .moved
                .iter()
                .any(|moved| moved.kind == Kind::Rail && moved.id.starts_with(way)),
            "the stretch {way} did not move: {:?}",
            report.moved
        );
    }
    assert_eq!(count(&out, Rule::RailKink), 0, "{:?}", out.violations);
    for violation in out.violations.iter().filter(|v| v.rule == Rule::RailGap) {
        assert!(
            violation.message.contains("do not add up to its length"),
            "the join opened: {}",
            violation.message
        );
    }
}

#[test]
fn a_platform_gets_its_room_from_the_loop_track() {
    check_platform_room(on());
}

#[test]
fn a_platform_gets_its_room_with_the_corridor_step_off() {
    // the platform's room is the rail stage's, not the corridor step's: it is made whether the step runs or not
    check_platform_room(off());
}

#[test]
fn the_clearance_before_is_measured_on_the_lines_of_openstreetmap() {
    // the track lies 3 m from a held road and the corridor step moves it away: the runs before the move are the track as
    // OpenStreetMap draws it, and none is left after it
    let (_dir, env, proj) = setup();
    let p = kept_road_project(&proj, false);
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = out.rail.as_ref().expect("a rail report");
    let moved = out
        .corridor
        .as_ref()
        .is_some_and(|c| c.moved.iter().any(|m| m.kind == Kind::Rail));
    assert!(moved, "the fixture's track did not move");
    assert!(
        report
            .clearance_before
            .iter()
            .any(|run| run.stretch.starts_with("100:") && run.length_m > 100.0),
        "{:?}",
        report.clearance_before
    );
    assert!(
        report.clearance_after.is_empty(),
        "{:?}",
        report.clearance_after
    );
}

#[test]
fn the_track_is_fitted_once_when_no_rail_moves() {
    // the rail fixture: a road hundreds of metres from the track, so no two members are neighbours and no group is solved. The
    // track is fitted once in the corridor step, and the placement of the track takes that fit instead of fitting again
    let (_dir, env, proj) = setup();
    let p = project(&proj, true);
    let (out, times) = naves_export::timing::with_timings(|| {
        generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap()
    });
    assert!(!rail_objects(&out).is_empty(), "the fixture has a track");
    let calls = times
        .stats()
        .get("fn.railwiden.place_widened_rails_with")
        .map_or(0, |stat| stat.calls);
    assert_eq!(
        calls,
        1,
        "the track is fitted {calls} times, not once: {}",
        times.table()
    );
}

#[test]
fn a_tagged_level_crossing_is_still_one_after_its_road_moved() {
    // the road beside the track is moved away from it, and the run it is moved over ends 30 m from the level crossing, where
    // the crossing's road and the track share the node 1001 that is tagged `railway=level_crossing`. The crossing is still one
    // crossing at one height, with its block on the track (spec 5.2, 5.4)
    let (_dir, env, proj) = setup();
    let p = level_crossing_project(&proj);
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = out.corridor.as_ref().expect("the corridor step ran");
    assert!(
        report
            .moved
            .iter()
            .any(|moved| moved.id.starts_with("121:") && moved.kind == Kind::Road),
        "the road beside the track did not move: {:?}",
        report.moved
    );
    let rail = out.rail.as_ref().expect("the rail stage ran");
    assert_eq!(rail.crossings.level, 1, "{:?}", rail.crossings);
    assert_eq!(rail.crossings.level_blocks, 1, "{:?}", rail.crossings);
    assert_eq!(rail.crossings.separated, 0, "{:?}", rail.crossings);
}

#[test]
fn a_signal_on_a_moved_track_is_made() {
    // the track is moved away from the held road beside it (the second pass), so the signal drawn on it is no longer on its
    // line: it is found on the line of OpenStreetMap and put beside the moved track (spec 5.4)
    let (_dir, env, proj) = setup();
    let p = signal_project(&proj);
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = out.corridor.as_ref().expect("the corridor step ran");
    assert!(
        report.moved.iter().any(|moved| moved.kind == Kind::Rail),
        "the track did not move: {:?}",
        report.moved
    );
    let signals: Vec<(f64, f64)> = out
        .objects
        .iter()
        .filter(|object| object.model == naves_core::rail::SIGNAL_MODEL)
        .map(|object| (object.x, object.y))
        .collect();
    assert_eq!(signals.len(), 1, "{signals:?}");
    // the model stands beside the moved track, as the placement puts it: half the bed and the model's clearance from the
    // middle of the track. A signal left beside the line it is drawn on would stand the track's move further out
    let frame = frame_of(&p);
    let at = drawn(&frame, signals[0]);
    let beside = naves_core::rail::RAIL_BED_SINGLE_M / 2.0 + naves_core::rail::SIGNAL_CLEAR_M;
    // the pieces of the track there, not the points on it (the signal itself is one, and it would pull the middle over)
    let near: Vec<f64> = rail_pieces(&out, &frame, &|piece| (piece.1 - at.1).abs() <= 40.0)
        .into_iter()
        .filter(|(_, model)| model != naves_core::rail::SIGNAL_MODEL)
        .map(|(piece, _)| piece.0)
        .collect();
    assert!(
        !near.is_empty(),
        "the fixture has a track where the signal stands"
    );
    let count = near.len() as f64;
    let middle: f64 = near.iter().sum::<f64>() / count;
    assert!(
        ((at.0 - middle).abs() - beside).abs() < 0.6,
        "the signal at ({:.2}, {:.2}) stands {:.2} m from the track at x = {middle:.2}, not {beside:.2} m",
        at.0,
        at.1,
        (at.0 - middle).abs()
    );
}

/// What the build said about a crossing it would have changed.
fn crossing_said(said: &[String]) -> Vec<&String> {
    said.iter()
        .filter(|said| said.contains("would have changed a crossing"))
        .collect()
}

#[test]
fn a_move_that_would_change_a_crossing_holds_its_two_members_in_the_second_pass() {
    // the railway is moved away from the held road it lies beside, and the move would take it across the bridge's track on
    // the other side of it: a crossing is held and the step may neither make nor remove one (spec 5.2). The two members of that
    // crossing are held at their input lines and the sub-group is solved again; the group is not given back, and the build
    // says nothing about a move given back
    let (_dir, env, proj) = setup();
    let p = two_tracks_project(&proj);
    let (out, said) = capture_events(|| generate_with(&proj, &p, &env.tools(), on(), &quiet));
    let out = out.unwrap();
    assert!(crossing_said(&said).is_empty(), "{said:?}");
    let report = out.corridor.as_ref().expect("the corridor step ran");
    assert!(report.reverted.is_empty(), "{:?}", report.reverted);
    assert!(report.moved.is_empty(), "{:?}", report.moved);
    let held = report.crossing_sites.first().expect("a crossing was held");
    assert_eq!(held.pass, RevertedIn::Second, "{held:?}");
    assert!(held.held && held.round == 0, "{held:?}");
    assert_eq!(
        held.members,
        ("140:1200-1202".to_owned(), "142:1220-1221".to_owned()),
        "{held:?}"
    );
    assert_eq!(
        report.crossing_sites.len(),
        2,
        "{:?}",
        report.crossing_sites
    );
}

#[test]
fn a_road_whose_move_would_change_a_crossing_is_held_in_the_first_pass() {
    // a road is free where a railway is not: the first pass moves it away from the held road it lies beside, and the move would
    // take it across the bridge's track on the other side of it (spec 5.2). The road and the track are held at their input
    // lines; the group is solved again and kept
    let (_dir, env, proj) = setup();
    let p = leaning_road_project(&proj);
    let (out, said) = capture_events(|| generate_with(&proj, &p, &env.tools(), on(), &quiet));
    let out = out.unwrap();
    assert!(crossing_said(&said).is_empty(), "{said:?}");
    let report = out.corridor.as_ref().expect("the corridor step ran");
    assert!(report.reverted.is_empty(), "{:?}", report.reverted);
    let held = report.crossing_sites.first().expect("a crossing was held");
    assert_eq!(held.pass, RevertedIn::First, "{held:?}");
    assert!(held.held, "{held:?}");
    assert_eq!(
        held.members,
        ("161:1600-1602".to_owned(), "162:1610-1611".to_owned()),
        "{held:?}"
    );
    assert!(
        !report
            .moved
            .iter()
            .any(|moved| moved.id.starts_with("161:")),
        "the held road moved: {:?}",
        report.moved
    );
}

#[test]
fn two_groups_that_each_hold_a_crossing_are_told_nothing_and_both_are_recorded() {
    // two groups whose move would each make a crossing: each holds its two members, nothing is given back and the build says
    // nothing; the report lists both
    let (_dir, env, proj) = setup();
    let p = two_reverted_groups_project(&proj);
    let (out, said) = capture_events(|| generate_with(&proj, &p, &env.tools(), on(), &quiet));
    let out = out.unwrap();
    assert!(crossing_said(&said).is_empty(), "{said:?}");
    let report = out.corridor.as_ref().expect("the corridor step ran");
    assert!(report.reverted.is_empty(), "{:?}", report.reverted);
    assert_eq!(
        report.crossing_sites.len(),
        4,
        "{:?}",
        report.crossing_sites
    );
    assert!(report.crossing_sites.iter().all(|site| site.held));
}

#[test]
fn a_group_whose_crossing_is_not_mended_by_the_rounds_is_given_back_in_the_first_pass() {
    // with no round to hold the crossing in, the leaning road's move is given back whole: the group keeps the lines it is drawn
    // on, the build says so once naming the two members, and the second pass is not tried
    let (_dir, env, proj) = setup();
    let p = leaning_road_project(&proj);
    let stages = Stages {
        crossing_rounds: Some(0),
        ..on()
    };
    let (out, said) = capture_events(|| generate_with(&proj, &p, &env.tools(), stages, &quiet));
    let out = out.unwrap();
    let warned = crossing_said(&said);
    assert_eq!(warned.len(), 1, "{said:?}");
    assert!(
        warned[0].contains("the group keeps the lines it is drawn on"),
        "{said:?}"
    );
    let report = out.corridor.as_ref().expect("the corridor step ran");
    assert!(report.moved.is_empty(), "{:?}", report.moved);
    assert_eq!(
        report.reverted.first().map(|reverted| reverted.pass),
        Some(RevertedIn::First),
        "{:?}",
        report.reverted
    );
    assert_eq!(
        report.pass2.first().map(|group| group.skipped),
        Some(Some(Pass2Skip::Reverted)),
        "{:?}",
        report.pass2
    );
    assert!(report.crossing_sites.iter().all(|site| !site.held));
}

#[test]
fn the_dropped_road_is_a_finding_and_in_the_report() {
    // a track that lies in the bed of a river 46 m wide: it can never be got out of it (a road is moved 20 m at most and
    // the channel needs 29.8 m of room to a 6 m track), so the corridor step cuts it out (spec 5.5)
    let (_dir, env, proj) = setup();
    let p = bed_track_project(&proj);
    // a channel cuts a road only where the water stage digs it
    let with_water = || Stages {
        water: true,
        ..on()
    };
    let out = generate_with(&proj, &p, &env.tools(), with_water(), &quiet).unwrap();
    let report = out.corridor.as_ref().expect("a corridor report");
    let cut = report
        .dropped
        .first()
        .unwrap_or_else(|| panic!("nothing was dropped: {:?}", report.after));
    assert!(cut.id.starts_with("180:"), "{cut:?}");
    assert_eq!(cut.beside, "181#0", "{cut:?}");
    // the whole of the moved line that is still in the 46 m channel: the 200 m along it and the legs that lead into it
    assert!(
        (150.0..=400.0).contains(&cut.length_m),
        "the run that was cut out is {} m long",
        cut.length_m
    );
    assert!(cut.from > 0.0 && cut.to > cut.from, "{cut:?}");
    // the two parts of the stretch each end in an end cap, and the caps keep the room from the channel: the cut ends are
    // dead ends of the graph
    let caps: Vec<&PlacedObject> = out
        .objects
        .iter()
        .filter(|object| {
            object
                .id
                .as_ref()
                // the caps at the stored end and at the stored start of a stretch
                .is_some_and(|id| id.feature.starts_with("180:") && id.slot >= u32::MAX - 1)
        })
        .collect();
    assert_eq!(caps.len(), 2, "the two cut ends get a cap each");
    // the room of a cap is measured from the channel's edge and not from its centre line: a river tagged 46 m wide has a
    // top of some 52 m, so a cap 6 m from the centre line would stand in the water
    let channel = Channel::of(WaterClass::River, Some(46.0));
    let top_half = channel.top_m() / 2.0;
    assert!(
        top_half > CLEAR_M,
        "the fixture's channel is {} m wide",
        channel.top_m()
    );
    let river = naves_core::railclear::distance_to;
    // the cap is a piece of the track's family, so its own edge is half its width inside its origin
    let track_half = Family::Grav.width_m() / 2.0;
    let margin = naves_core::corridor::WATER_MARGIN_M;
    assert!(
        caps.iter().all(
            |cap| river((cap.x, cap.y), &[(50.0, 300.0), (950.0, 300.0)])
                .is_some_and(|d| d - track_half >= top_half + margin - 0.01)
        ),
        "a cap stands in the channel: {caps:?}"
    );
    // the finding names the stretch, the bed and what is left of it
    let found: Vec<&str> = out
        .violations
        .iter()
        .filter(|v| v.rule == Rule::CorridorRoadDropped)
        .map(|v| v.message.as_str())
        .collect();
    assert_eq!(found.len(), 1, "{:?}", out.violations);
    assert!(found[0].contains("channel of the waterway"), "{}", found[0]);
    for part in ["180:", "181#0"] {
        assert!(found[0].contains(part), "no {part:?} in {}", found[0]);
    }
    // the run of that road is no exception and no conflict: it is gone
    assert!(
        !out.violations.iter().any(|v| {
            matches!(v.rule, Rule::CorridorException | Rule::RoadRailConflict)
                && v.message.contains("180:")
        }),
        "{:?}",
        out.violations
    );
    // and it is in the report's corridor section
    build_with(&proj, &env.tools(), with_water(), &quiet).unwrap();
    let text = std::fs::read_to_string(proj.join("build/report.json")).unwrap();
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    let dropped = report
        .get("corridor")
        .and_then(|corridor| corridor.get("dropped"))
        .and_then(|dropped| dropped.as_array())
        .unwrap_or_else(|| panic!("no dropped list in the corridor section of {text}"));
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert!(
        dropped[0]
            .get("id")
            .and_then(|id| id.as_str())
            .is_some_and(|id| id.starts_with("180:")),
        "{dropped:?}"
    );
    assert_eq!(
        dropped[0].get("from_m").and_then(serde_json::Value::as_f64),
        Some(cut.from)
    );
    assert_eq!(
        dropped[0]
            .get("length_m")
            .and_then(serde_json::Value::as_f64),
        Some(cut.length_m)
    );
}

#[test]
fn a_moved_road_with_a_deep_cut_is_reported() {
    // a road 5 m from the track on ground that rises by a metre for each metre to the east: it gives the track its room
    // and is moved up the slope, where the ground stands metres above the profile it can take (spec 5.5)
    let (_dir, env, proj) = setup();
    let p = sloped_corridor_project(&proj);
    let out = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    let report = out.corridor.as_ref().expect("a corridor report");
    assert!(
        report
            .moved
            .iter()
            .any(|moved| moved.kind == Kind::Road && moved.id.starts_with("191:")),
        "the road did not move: {:?}",
        report.moved
    );
    let found: Vec<&str> = out
        .violations
        .iter()
        .filter(|v| v.rule == Rule::CorridorEarthworkLarge)
        .map(|v| v.message.as_str())
        .collect();
    assert!(!found.is_empty(), "{:?}", out.violations);
    assert!(
        found.iter().any(|message| message.contains("191:")),
        "{found:?}"
    );
}

// `[rail] build = false` in the project: the build is the one with the rail stage off, byte for byte, whatever the other
// rail settings say, and the report says that the railways were left out
#[test]
fn a_project_with_railways_turned_off_is_built_as_with_the_rail_stage_off() {
    let (_dir, env, proj) = setup();
    let mut p = level_crossing_project(&proj);
    p.rail.build = false;
    p.rail.max_grade = 0.01;
    p.save(&proj).unwrap();
    let off = generate_with(&proj, &p, &env.tools(), on(), &quiet).unwrap();
    assert!(off.rail.is_none() && off.corridor.is_none());
    let told: Vec<&String> = off
        .warnings
        .iter()
        .filter(|w| w.contains("[rail] build"))
        .collect();
    assert_eq!(told.len(), 1, "{:?}", off.warnings);
    let off_digests = build_digests(&off, &proj, &env, on());
    let off_report = read_report(&proj);

    let (_dir2, env2, proj2) = setup();
    let p2 = level_crossing_project(&proj2);
    let stage = Stages {
        rail: false,
        ..on()
    };
    let without = generate_with(&proj2, &p2, &env2.tools(), stage, &quiet).unwrap();
    assert!(!without.warnings.iter().any(|w| w.contains("[rail] build")));
    let but_the_note = |text: String| {
        text.lines()
            .filter(|line| !line.is_empty() && !line.contains("[rail] build"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(
        but_the_note(golden_text(&off)),
        but_the_note(golden_text(&without))
    );
    let without_digests = build_digests(&without, &proj2, &env2, stage);
    assert_eq!(
        without_report(&off_digests),
        without_report(&without_digests)
    );
    assert_eq!(off_report, read_report(&proj2));
}
