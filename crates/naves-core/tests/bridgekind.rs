// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an OpenStreetMap bridge is built from, and how far it grows into the road beside it, on synthetic
//! catalogs and graphs.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::assert_is_empty,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::bridgefit::Below;
use naves_core::bridgekind::{
    BridgeFit, BridgeKind, BridgeSite, BridgeWater, CHAIN_JOINT_MAX_DEG, Choice, FILL_MAX_M,
    Fallback, GROW_KEEP_M, GROW_SIDEWAYS_M, LEVEL_MAX_M, Lead, RoomEnd, WaterUnder, bridge_kind,
    choose, chord_stations, deep_gaps, fit_bridges, fit_bridges_with_water, panel_grid, panel_slab,
    straight_room,
};
use naves_core::catalog::testing::{slab_bridge, synthetic_catalog, synthetic_models};
use naves_core::catalog::{Family, PANELS_PREFIX, PieceCatalog, Slab};
use naves_core::features::{Feature, FeatureKind, Source, WaterKind};
use naves_core::roadnet::{RoadGraph, Stretch, build_graph};

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn flat(_: f64, _: f64) -> f64 {
    0.0
}

/// A 2 m stream through the middle of a bridge `length` long, in metres from its start: something is underneath it, so
/// the table's own rules (a model, a chain over the crossing, panels) are what decide.
fn stream(length: f64) -> Vec<(f64, f64)> {
    let middle = length / 2.0;
    vec![(middle - 1.0, middle + 1.0)]
}

/// A bridge `length` long of `family` with `room` of straight road at each end, on flat ground and over a stream
/// through its middle.
fn site(length: f64, family: Family, room: (f64, f64)) -> BridgeSite<'static> {
    site_on(length, family, room, &flat)
}

/// The same on the ground `ground(along, across)`.
fn site_on(
    length: f64,
    family: Family,
    room: (f64, f64),
    ground: &dyn Fn(f64, f64) -> f64,
) -> BridgeSite<'_> {
    site_line(length, family, room, &[], stream(length), ground)
}

/// A bridge with nothing at all underneath it: no water, no gap of [`LEVEL_MAX_M`] and no road. Such a bridge is plain
/// road held to its line (an embankment), and no model is tried.
fn site_alone(length: f64, family: Family, room: (f64, f64)) -> BridgeSite<'static> {
    site_alone_on(length, family, room, &flat)
}

/// [`site_alone`] on the ground `ground(along, across)`.
fn site_alone_on(
    length: f64,
    family: Family,
    room: (f64, f64),
    ground: &dyn Fn(f64, f64) -> f64,
) -> BridgeSite<'_> {
    site_line(length, family, room, &[], Vec::new(), ground)
}

/// The same with its own line `points` (metres from its start, in the stored direction) and the crossings under
/// it (`crossings`, in metres from its start).
///
/// The road beyond the ends is straight along the headings the line's ends have, `room` metres of it at each end: the
/// line a model's deck is measured against. A site whose line the test gives none is a straight line along x.
fn site_line<'a>(
    length: f64,
    family: Family,
    room: (f64, f64),
    points: &'a [(f64, f64)],
    crossings: Vec<(f64, f64)>,
    ground: &'a dyn Fn(f64, f64) -> f64,
) -> BridgeSite<'a> {
    let straight: &'static [(f64, f64)] = if length.is_finite() && length > 0.0 {
        Vec::leak(vec![(0.0, 0.0), (length, 0.0)])
    } else {
        &[]
    };
    let own: &'a [(f64, f64)] = if points.is_empty() { straight } else { points };
    let (line, line_offset) = line_of(own, room);
    // leaked: a site outlives the call, as the road beyond a bridge outlives the bridge
    let line: &'a [(f64, f64)] = Vec::leak(line);
    BridgeSite {
        length,
        family,
        room,
        added: false,
        at_bridge_node: false,
        ground,
        below: Vec::new(),
        others: Vec::new(),
        reach: room,
        waters: Vec::new(),
        in_water_area: false,
        points: own,
        line,
        line_offset,
        crossings,
    }
}

/// `points` with `room` metres of straight road at each end along the headings of its ends, and how far that road
/// before the bridge's start runs: the road beyond a bridge as [`naves_core::bridgekind::fit_bridges`] builds it.
fn line_of(points: &[(f64, f64)], room: (f64, f64)) -> (Vec<(f64, f64)>, f64) {
    let unit = |from: (f64, f64), to: (f64, f64)| {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let run = dx.hypot(dy);
        (run > 1e-9).then(|| (dx / run, dy / run))
    };
    let mut line: Vec<(f64, f64)> = Vec::new();
    let mut before = 0.0;
    if points.len() >= 2
        && let Some((ux, uy)) = unit(points[1], points[0])
        && room.0.is_finite()
        && room.0 > 0.0
    {
        let (x, y) = points[0];
        line.push((x + room.0 * ux, y + room.0 * uy));
        before = room.0;
    }
    line.extend_from_slice(points);
    let count = points.len();
    if count >= 2
        && let Some((ux, uy)) = unit(points[count - 2], points[count - 1])
        && room.1.is_finite()
        && room.1 > 0.0
    {
        let (x, y) = points[count - 1];
        line.push((x + room.1 * ux, y + room.1 * uy));
    }
    (line, before)
}

fn model(kind: &BridgeKind) -> Option<(&str, usize)> {
    match kind {
        BridgeKind::Model { model, count } => {
            let name = model.rsplit('\\').next().unwrap();
            Some((name.strip_suffix(".p3d").unwrap_or(name), *count))
        }
        _ => None,
    }
}

/// The count and scale of a panel row.
fn row(kind: &BridgeKind) -> (usize, usize, f64) {
    match kind {
        BridgeKind::Panels {
            count,
            abreast,
            scale,
        } => (*count, *abreast, *scale),
        other => panic!("no panel row: {other:?}"),
    }
}

fn is_row(kind: &BridgeKind, count: usize, abreast: usize, scale: f64) -> bool {
    let (n, k, s) = row(kind);
    n == count && k == abreast && near(s, scale, 1e-3)
}

/// A row covers its bridge exactly and never grows.
fn covers(choice: &Choice, length: f64) {
    assert!(near(choice.length, length, 1e-9), "{choice:?}");
    assert_eq!(choice.grown, (0.0, 0.0), "{choice:?}");
}

const ROOM: (f64, f64) = (100.0, 100.0);

/// A line with a point that is not a number, which no deck can be measured against.
static A_LINE_THAT_IS_NOT_A_NUMBER: [(f64, f64); 3] = [(0.0, 0.0), (f64::NAN, 0.0), (16.7, 0.0)];

// --- the table -------------------------------------------------------------------------------------------------

#[test]
fn three_metres_and_less_are_filled() {
    let c = synthetic_catalog();
    for length in [0.0, 1.0, FILL_MAX_M, f64::NAN, -2.0] {
        let choice = choose(&c, &site(length, Family::Asf1, ROOM));
        assert_eq!(choice.kind, BridgeKind::Fill, "{length}");
        assert_eq!(choice.fallback, Vec::new(), "{length}");
    }
}

#[test]
fn a_panel_grid_matches_the_road_width_and_covers_the_bridge() {
    let slab = Slab {
        model: "p".to_string(),
        along: 3.0,
        across: 6.0,
        along_x: true,
        top: 0.14,
        thickness: 0.25,
    };
    // (length, road width, along, abreast, scale)
    for (length, width, n, k, s) in [
        (8.85, 12.0, 3, 2, 1.0), // 12 m wide
        (7.82, 10.0, 3, 2, 1.0),
        (3.01, 10.0, 2, 2, 1.0),
        (8.42, 9.0, 3, 2, 1.0),
        (6.11, 6.0, 3, 1, 1.0), // one panel abreast is 6 m, as wide as the road
        (34.98, 12.0, 12, 2, 1.0),
        (12.0, 6.0, 4, 1, 1.0),
        (12.0, 12.0, 4, 2, 1.0),
    ] {
        let (count, abreast, scale) = panel_grid(length, width, &slab);
        assert_eq!((count, abreast), (n, k), "{length} on {width}");
        assert!(near(scale, s, 0.0), "{length} on {width}: {scale}");
        // the panels along cover the bridge, reaching past its ends by less than one panel
        let along = f64::from(u32::try_from(count).unwrap()) * 3.0;
        assert!(along >= length - 1e-9 && along - 3.0 < length, "{along}");
    }
    // a shorter bridge than one panel is one panel, and as wide as the road
    let (count, abreast, scale) = panel_grid(2.0, 12.0, &slab);
    assert_eq!((count, abreast), (1, 2));
    assert!(near(scale, 1.0, 0.0));
    // absurd input stays bounded
    let (count, abreast, scale) = panel_grid(1e9, 6.0, &slab);
    assert!((1..=1000).contains(&count) && (1..=1000).contains(&abreast) && scale.is_finite());
    let (count, abreast, _) = panel_grid(10.0, f64::NAN, &slab);
    assert!(count >= 1 && abreast == 1);
    let (count, abreast, _) = panel_grid(f64::NAN, 10.0, &slab);
    assert!(count >= 1 && abreast >= 1);
}

#[test]
fn panels_are_unscaled_and_never_narrower_than_the_road() {
    let c = synthetic_catalog();
    let slab = panel_slab(&c).unwrap();
    let times = |n: usize| f64::from(u32::try_from(n).unwrap());
    for length in [4.0, 10.6, 35.0] {
        for width in [5.0, 7.6, 12.5] {
            let (count, abreast, scale) = panel_grid(length, width, slab);
            let at = format!("{length} on {width}");
            assert!(near(scale, 1.0, 0.0), "{at}: {scale}");
            // the fewest panels along that reach the bridge's end
            assert!(
                times(count) * slab.along >= length - 1e-9,
                "{at}: {count} along"
            );
            assert!(
                times(count - 1) * slab.along < length,
                "{at}: {count} along"
            );
            // the fewest abreast that reach the road's edges
            assert!(
                times(abreast) * slab.across >= width - 1e-9,
                "{at}: {abreast} abreast"
            );
            assert!(
                times(abreast - 1) * slab.across < width,
                "{at}: {abreast} abreast"
            );
        }
    }
}

/// A bridge of `family` `length` long with a crossing under its whole length and no straight room beside it: no
/// model can be laid over it, so it is a panel row.
fn over_a_crossing(length: f64, family: Family) -> BridgeSite<'static> {
    site_line(length, family, (0.0, 0.0), &[], vec![(0.0, length)], &flat)
}

#[test]
fn a_panel_row_is_never_narrower_than_its_road() {
    let c = synthetic_catalog();
    // 12 m of gravel road: four panels along, one abreast
    let on_six = choose(&c, &over_a_crossing(12.0, Family::Grav));
    assert!(is_row(&on_six.kind, 4, 1, 1.0), "{on_six:?}");
    covers(&on_six, 12.0);
    // 12 m of road: two panels abreast, 12 m wide, on as many along as 12 m needs
    let on_twelve = choose(&c, &over_a_crossing(12.0, Family::Asf1));
    assert!(is_row(&on_twelve.kind, 4, 2, 1.0), "{on_twelve:?}");
    // a 7 m road (asphalt 3): two panels abreast, four along
    let asf3 = choose(&c, &over_a_crossing(10.0, Family::Asf3));
    assert!(is_row(&asf3.kind, 4, 2, 1.0), "{asf3:?}");
    covers(&asf3, 10.0);
}

#[test]
fn a_panel_row_needs_no_room() {
    let c = synthetic_catalog();
    let choice = choose(&c, &over_a_crossing(13.0, Family::Grav));
    assert!(is_row(&choice.kind, 5, 1, 1.0), "{choice:?}");
    covers(&choice, 13.0);
    assert_eq!(
        choice.fallback.last(),
        Some(&Fallback::PanelsOverCrossing),
        "{:?}",
        choice.fallback
    );
    assert!(choice.fallback.contains(&Fallback::NoModelFits));
}

#[test]
fn a_model_is_used_at_any_length_of_its_own() {
    let c = synthetic_catalog();
    let cases = [
        (13.2, Family::Grav, "bridge_wood2"),
        (14.1, Family::Asf3, "bridge_concrete3"),
        (16.7, Family::Asf1, "bridge_metal_25"),
        (16.7, Family::Asf2, "bridge_stone_25"),
        (16.7, Family::City, "bridge_metal_25"),
    ];
    for (length, family, name) in cases {
        let choice = choose(&c, &site(length, family, ROOM));
        assert_eq!(model(&choice.kind), Some((name, 1)), "{length} {family:?}");
        assert_eq!(choice.fallback, Vec::new());
    }
    // a bridge shorter than the model is no reason not to use it: the rest of the model comes out of the road
    for (length, family, name) in [
        (13.0, Family::Grav, "bridge_wood2"),
        (16.5, Family::Asf1, "bridge_metal_25"),
        (3.1, Family::Asf1, "bridge_metal_25"),
        (5.0, Family::Grav, "bridge_wood2"),
    ] {
        let choice = choose(&c, &site(length, family, ROOM));
        assert_eq!(model(&choice.kind), Some((name, 1)), "{length} {family:?}");
        assert!(choice.grown.0 > 0.0 && choice.grown.1 > 0.0, "{choice:?}");
    }
}

#[test]
fn a_model_on_posts_needs_ground_its_posts_reach() {
    let c = synthetic_catalog();
    // on flat ground the posts reach: the wooden 31.6 m bridge covers 22 m
    let flat_site = choose(&c, &site(22.0, Family::Grav, ROOM));
    assert_eq!(model(&flat_site.kind), Some(("bridge_wood_25", 1)));
    // the ground 4 m down under the middle: the 2.6 m posts do not reach it, so the model on posts is left out and the
    // plain 19.7 m deck, which has none, is laid over the stream the bridge crosses
    let valley = |at: f64, _: f64| if (2.0..20.0).contains(&at) { -4.0 } else { 0.0 };
    let deep = choose(&c, &site_on(22.0, Family::Grav, ROOM, &valley));
    assert_eq!(model(&deep.kind), Some(("bridge_wood2", 1)), "{deep:?}");
    assert!(deep.on_embankment, "{deep:?}");
    assert_eq!(deep.fallback, vec![Fallback::NoModelFits], "{deep:?}");
    // nor where the ground rises more than 0.5 m above the deck under a post
    let hump = |at: f64, _: f64| if (8.0..14.0).contains(&at) { 1.0 } else { 0.0 };
    let high = choose(&c, &site_on(22.0, Family::Grav, ROOM, &hump));
    assert_eq!(model(&high.kind), Some(("bridge_wood2", 1)), "{high:?}");
    assert_eq!(high.fallback, vec![Fallback::NoModelFits], "{high:?}");
    // ground that is not known reaches nothing: the model on posts is out, the one without posts is laid
    let unknown = |_: f64, _: f64| f64::NAN;
    let none = choose(&c, &site_on(22.0, Family::Grav, ROOM, &unknown));
    assert_eq!(model(&none.kind), Some(("bridge_wood2", 1)), "{none:?}");
    // a 40 m bridge is a chain of the model on posts, and its posts must reach along the whole chain
    let long = choose(&c, &site_on(40.0, Family::Grav, ROOM, &valley));
    assert_eq!(model(&long.kind), Some(("bridge_wood2", 1)), "{long:?}");
    let chain = choose(&c, &site(40.0, Family::Grav, ROOM));
    assert_eq!(model(&chain.kind), Some(("bridge_wood_25", 2)), "{chain:?}");
}

#[test]
fn posts_are_checked_where_they_stand_not_on_the_centre_line() {
    let c = synthetic_catalog();
    // a slope across the bridge, level along it: the centre line is at the deck's level, the posts 3.3 m to
    // either side stand 3.3 m above and below it
    let across = |_: f64, across: f64| across;
    let choice = choose(&c, &site_on(22.0, Family::Grav, ROOM, &across));
    // the model on posts is left out and the plain deck, which has none, is laid over the stream
    assert_eq!(model(&choice.kind), Some(("bridge_wood2", 1)), "{choice:?}");
    assert_eq!(choice.fallback, vec![Fallback::NoModelFits], "{choice:?}");
    // a gentle one (0.1 per metre: 0.33 m at the posts) they reach
    let gentle = |_: f64, across: f64| 0.1 * across;
    let choice = choose(&c, &site_on(22.0, Family::Grav, ROOM, &gentle));
    assert_eq!(
        model(&choice.kind),
        Some(("bridge_wood_25", 1)),
        "{choice:?}"
    );
}

#[test]
fn a_long_bridge_is_a_chain_of_the_family_model() {
    let c = synthetic_catalog();
    let choice = choose(&c, &site(60.0, Family::Asf1, ROOM));
    assert_eq!(model(&choice.kind), Some(("bridge_metal_25", 3)));
    assert!(near(choice.length, 75.0, 1e-9));
    assert!(near(choice.grown.0, 7.5, 1e-9) && near(choice.grown.1, 7.5, 1e-9));
    // asphalt 3: the stone bridge is longer than concrete3, so it is the chain
    let asf3 = choose(&c, &site(30.0, Family::Asf3, ROOM));
    assert_eq!(model(&asf3.kind), Some(("bridge_stone_25", 2)));
}

#[test]
fn a_model_needs_the_road_under_its_deck_in_place() {
    let c = synthetic_catalog();
    // 16.7 m of asphalt bridge drawn as 8 m east and 8.7 m at 40 degrees: no matter where the 25 m deck lies, the
    // corner 8 m along the line lies more than 2 m to the side of it (3.7 m where all the growth goes to the far
    // end), so no model covers it and the stream under it gets a panel row
    let (s40, c40) = 40.0_f64.to_radians().sin_cos();
    let bent = vec![(0.0, 0.0), (8.0, 0.0), (8.0 + 8.7 * c40, 8.7 * s40)];
    let choice = choose(
        &c,
        &site_line(16.7, Family::Asf1, ROOM, &bent, stream(16.7), &flat),
    );
    assert_eq!(model(&choice.kind), None, "{choice:?}");
    assert!(
        matches!(choice.kind, BridgeKind::Panels { .. }),
        "{choice:?}"
    );
    assert!(
        matches!(
            choice.fallback.first(),
            Some(Fallback::ModelStrays { m, .. }) if *m > GROW_SIDEWAYS_M
        ),
        "{:?}",
        choice.fallback
    );
    // the same bridge with its line straight gets the deck, laid with all of its growth at one end, where the road
    // is: the corner of the line is what the deck cannot span, not the length
    let straight = choose(&c, &site(16.7, Family::Asf1, ROOM));
    assert_eq!(
        model(&straight.kind),
        Some(("bridge_metal_25", 1)),
        "{straight:?}"
    );
}

// --- room ------------------------------------------------------------------------------------------------------

#[test]
fn room_on_one_side_only_leaves_the_rest_to_the_other() {
    let c = synthetic_catalog();
    let choice = choose(&c, &site(16.7, Family::Asf1, (0.0, 20.0)));
    assert_eq!(model(&choice.kind), Some(("bridge_metal_25", 1)));
    assert!(near(choice.grown.0, 0.0, 1e-9));
    assert!(near(choice.grown.1, 8.3, 1e-9), "{:?}", choice.grown);
    let other = choose(&c, &site(16.7, Family::Asf1, (2.0, 20.0)));
    assert!(near(other.grown.0, 2.0, 1e-9) && near(other.grown.1, 6.3, 1e-9));
}

#[test]
fn a_model_without_room_over_a_stream_gets_a_panel_row() {
    let c = synthetic_catalog();
    let choice = choose(&c, &site(16.7, Family::Asf1, (1.0, 1.0)));
    // the model has no room, and the row that needs none covers the stream under the bridge
    assert!(
        matches!(choice.kind, BridgeKind::Panels { .. }),
        "{choice:?}"
    );
    assert_eq!(
        choice.fallback.as_slice(),
        [
            Fallback::ModelNoRoom {
                model: choice_model(&c, Family::Asf1, 0),
            },
            Fallback::NoModelFits,
            Fallback::PanelsOverCrossing,
        ],
        "{:?}",
        choice.fallback
    );
    assert_ne!(choice.fallback[0].to_string(), "");
}

/// The synthetic catalog without its panels.
fn without_panels() -> PieceCatalog {
    let mut models = synthetic_models();
    models.retain(|path, _| !path.starts_with(PANELS_PREFIX));
    PieceCatalog::from_models(&models).unwrap()
}

#[test]
fn without_panels_a_model_where_it_fits_else_plain_road() {
    let c = without_panels();
    assert_eq!(c.panels().len(), 0);
    for length in [16.7, 10.0, 3.1] {
        let choice = choose(&c, &site(length, Family::Asf1, ROOM));
        assert_eq!(
            model(&choice.kind),
            Some(("bridge_metal_25", 1)),
            "{length} {choice:?}"
        );
    }
    // no model with room for it and no panels to lay instead: plain road, with the reason
    let no_room = choose(&c, &site(16.7, Family::Asf1, (1.0, 1.0)));
    assert_eq!(no_room.kind, BridgeKind::Fill, "{no_room:?}");
    assert_eq!(no_room.fallback.last(), Some(&Fallback::NoParts));
    // over a road it would be a panel row, and without panels plain road with the reason
    let over_a_road = choose(&c, &over_a_crossing(13.0, Family::Asf1));
    assert_eq!(over_a_road.kind, BridgeKind::Fill, "{over_a_road:?}");
    assert_eq!(over_a_road.fallback.last(), Some(&Fallback::NoParts));
    assert!(over_a_road.fallback.contains(&Fallback::NoModelFits));
}

#[test]
fn a_bridge_with_nothing_underneath_is_plain_road_and_no_model_is_tried() {
    // 20 m of asphalt bridge with 50 m of straight road at each end and nothing underneath it: no water, no gap of
    // LEVEL_MAX_M and no road. The 25 m metal deck would fit, but a bridge with nothing below it is plain road held
    // to its line, so no model is tried and nothing is reported as having failed
    let c = synthetic_catalog();
    let choice = choose(&c, &site_alone(20.0, Family::Asf1, (50.0, 50.0)));
    assert_eq!(choice.kind, BridgeKind::Embankment, "{choice:?}");
    assert!(choice.on_embankment, "{choice:?}");
    assert_eq!(choice.length, 0.0, "{choice:?}");
    assert_eq!(choice.grown, (0.0, 0.0), "{choice:?}");
    assert_eq!(choice.fallback, Vec::new(), "{choice:?}");
    // with water under the same bridge the model is tried and used, as before
    let with_water = choose(
        &c,
        &site_line(
            20.0,
            Family::Asf1,
            (50.0, 50.0),
            &[],
            vec![(9.0, 11.0)],
            &flat,
        ),
    );
    assert_eq!(model(&with_water.kind), Some(("bridge_metal_25", 1)));
}

#[test]
fn rooms_that_are_not_numbers_are_no_room() {
    let c = synthetic_catalog();
    let choice = choose(&c, &site(16.7, Family::Asf1, (f64::NAN, f64::INFINITY)));
    assert!(
        matches!(choice.kind, BridgeKind::Panels { .. }),
        "{choice:?}"
    );
    assert_eq!(
        choice.fallback.first(),
        Some(&Fallback::ModelNoRoom {
            model: choice_model(&c, Family::Asf1, 0),
        }),
        "{:?}",
        choice.fallback
    );
}

#[test]
fn a_short_bridge_at_a_node_of_bridges_is_never_plain_road() {
    let c = synthetic_catalog();
    let mut s = site(2.0, Family::Asf1, (0.0, 0.0));
    s.at_bridge_node = true;
    let choice = choose(&c, &s);
    // a row of panels needs no room, so the 2 m bridge keeps a part of its own
    assert!(
        matches!(choice.kind, BridgeKind::Panels { .. }),
        "{choice:?}"
    );
    assert!(!matches!(choice.kind, BridgeKind::Fill), "{choice:?}");
    // one of no length is still nothing
    s.length = 0.0;
    assert_eq!(choose(&c, &s).kind, BridgeKind::Fill);
}

// --- models grown into the banks, an embankment, models over the crossing ---------------------------------------

#[test]
fn a_short_straight_bridge_gets_a_model_grown_into_its_banks() {
    // 6 m of gravel road: the plain 19.7 m deck is laid at its own size, and the 13.7 m it is longer than the
    // bridge comes out of the road at both ends
    let c = synthetic_catalog();
    let choice = choose(&c, &site(6.0, Family::Grav, (20.0, 20.0)));
    assert_eq!(model(&choice.kind), Some(("bridge_wood2", 1)), "{choice:?}");
    assert!(near(choice.length, 19.7, 1e-6), "{choice:?}");
    assert!(
        near(choice.grown.0 + choice.grown.1, 19.7 - 6.0, 1e-6),
        "{:?}",
        choice.grown
    );
    assert!(!choice.on_embankment, "{choice:?}");
    assert_eq!(choice.fallback, Vec::new());
}

#[test]
fn the_next_model_is_tried_when_one_cannot_be_laid() {
    // the road bends by 40 degrees right at both ends of a 6 m gravel bridge: no deck lies near it, however its
    // growth is spread, so both models of the family are tried and left out, and the stream under the bridge gets a
    // panel row
    let c = synthetic_catalog();
    let (_, fits) = fit(&kinked_bridge(40.0));
    let choice = &fits[0];
    assert!(
        matches!(choice.kind, BridgeKind::Panels { .. }),
        "{choice:?}"
    );
    assert!(
        matches!(
            choice.fallback.as_slice(),
            [
                Fallback::ModelStrays { model: first, m: first_m },
                Fallback::ModelStrays { model: second, m: second_m },
                Fallback::NoModelFits,
                ..
            ] if *first == choice_model(&c, Family::Grav, 0)
                && *second == choice_model(&c, Family::Grav, 1)
                && *first_m > GROW_SIDEWAYS_M
                && *second_m > *first_m
        ),
        "{:?}",
        choice.fallback
    );
}

#[test]
fn no_room_and_nothing_underneath_is_an_embankment() {
    // 6 m of gravel bridge with no straight road beside it and nothing underneath: plain road held to its line, and
    // no model is tried at all, so nothing is reported as having failed
    let c = synthetic_catalog();
    let s = site_alone(6.0, Family::Grav, (0.0, 0.0));
    let choice = choose(&c, &s);
    assert_eq!(choice.kind, BridgeKind::Embankment, "{choice:?}");
    assert!(choice.on_embankment, "{choice:?}");
    assert_eq!(choice.length, 0.0);
    assert_eq!(choice.grown, (0.0, 0.0));
    assert_eq!(choice.fallback, Vec::new(), "{choice:?}");
    assert_eq!(
        Fallback::NoModelFits.to_string(),
        "no bridge model fits the whole bridge"
    );
    // and an embankment is no bridge: the report and the graph say so
    assert_eq!(BridgeKind::Embankment.to_string(), "embankment");
    // with straight road beside it and a stream under it the same bridge is a model
    let with_road = choose(&c, &site(6.0, Family::Grav, (20.0, 20.0)));
    assert_eq!(
        model(&with_road.kind),
        Some(("bridge_wood2", 1)),
        "{with_road:?}"
    );
}

#[test]
fn water_underneath_gets_a_model_over_the_crossing() {
    // a 30 m asphalt bridge whose own line turns 20 degrees over its first 6 m, a stream under 18..22 m, and no room
    // at its ends: two decks end to end would span the whole bridge but have nowhere to come out, so one deck is laid
    // over the crossing, inside the bridge, and the rest of the bridge is road on an embankment
    let c = synthetic_catalog();
    let points = turning_line();
    let s = site_line(
        30.0,
        Family::Asf1,
        (0.0, 0.0),
        &points,
        vec![(18.0, 22.0)],
        &flat,
    );
    let choice = choose(&c, &s);
    assert_eq!(
        model(&choice.kind),
        Some(("bridge_metal_25", 1)),
        "{choice:?}"
    );
    assert!(choice.on_embankment, "{choice:?}");
    let start = -choice.grown.0;
    let end = start + choice.length;
    assert!(start <= 18.0 && end >= 22.0, "{start}..{end}");
    // the deck lies inside the bridge, so it crosses the 10 degree turns of its first 6 m where they stray almost
    // nothing from its chord
    assert!(start >= -1e-9 && end <= 30.0 + 1e-9, "{start}..{end}");
    assert_eq!(
        choice.fallback.first(),
        Some(&Fallback::ModelNoRoom {
            model: choice_model(&c, Family::Asf1, 0),
        }),
        "{:?}",
        choice.fallback
    );
}

/// A line 30 m long that runs straight north for 3 m, turns 10 degrees, runs 3 m and turns another 10, then runs
/// straight to its end: a bridge whose own line turns by 20 degrees over its first 6 m.
fn turning_line() -> Vec<(f64, f64)> {
    let (s10, c10) = 10.0_f64.to_radians().sin_cos();
    let (s20, c20) = 20.0_f64.to_radians().sin_cos();
    let first = (0.0, 0.0);
    let second = (0.0, 3.0);
    let third = (3.0 * s10, second.1 + 3.0 * c10);
    let end = (third.0 + 24.0 * s20, third.1 + 24.0 * c20);
    vec![first, second, third, end]
}

/// The model path of the `n`th model the synthetic catalog offers a road of `family`.
fn choice_model(c: &PieceCatalog, family: Family, n: usize) -> String {
    naves_core::roadplace::bridge_for(c, family)
        .get(n)
        .map(|m| m.model.clone())
        .unwrap()
}

#[test]
fn a_deep_dry_gap_is_not_an_embankment() {
    // 20 m of bridge over a gap 12 m deep between 8 m and 12 m: more than BRIDGE_DIP_M (8 m), so it is something
    // underneath and the bridge is bridged over it, never filled up to it
    let c = synthetic_catalog();
    let gap = |at: f64, _: f64| {
        if (8.0..12.0).contains(&at) {
            -12.0
        } else {
            0.0
        }
    };
    let s = site_on(20.0, Family::Asf1, (0.0, 0.0), &gap);
    let gaps = deep_gaps(&s);
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(
        near(gaps[0].0, 7.5, 1e-6) && near(gaps[0].1, 11.5, 1e-6),
        "{gaps:?}"
    );
    let choice = choose(&c, &s);
    assert!(!matches!(choice.kind, BridgeKind::Embankment), "{choice:?}");
    assert!(
        matches!(
            choice.kind,
            BridgeKind::Model { .. } | BridgeKind::Panels { .. }
        ),
        "{choice:?}"
    );
    // a gap of exactly LEVEL_MAX_M is not deeper than it, so it is filled: the same line is plain road
    let shallow = |at: f64, _: f64| {
        if (8.0..12.0).contains(&at) {
            -LEVEL_MAX_M
        } else {
            0.0
        }
    };
    assert!(deep_gaps(&site_alone_on(20.0, Family::Asf1, (0.0, 0.0), &shallow)).is_empty());
    assert_eq!(
        choose(&c, &site_alone_on(20.0, Family::Asf1, (0.0, 0.0), &shallow)).kind,
        BridgeKind::Embankment
    );
}

#[test]
fn no_ground_at_the_ends_means_no_deep_gap() {
    // a bridge whose ends have no ground data makes no bridge line: no deep gap is measured, and the bridge is
    // treated as having nothing underneath but what roads and water say
    let c = synthetic_catalog();
    let unknown = |_: f64, _: f64| f64::NAN;
    let s = site_alone_on(20.0, Family::Asf1, (0.0, 0.0), &unknown);
    assert!(deep_gaps(&s).is_empty());
    let choice = choose(&c, &s);
    assert_eq!(choice.kind, BridgeKind::Embankment, "{choice:?}");
    // one end is enough
    let half = |at: f64, _: f64| if at < 1.0 { f64::NAN } else { 0.0 };
    assert!(deep_gaps(&site_alone_on(20.0, Family::Asf1, (0.0, 0.0), &half)).is_empty());
}

// --- how far a model's deck may leave the road sideways ---------------------------------------------------------

/// The most any point of a line lies to the side of the straight chord between its first and last point.
fn stray_from_chord(points: &[(f64, f64)]) -> f64 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.0;
    };
    let (dx, dy) = (last.0 - first.0, last.1 - first.1);
    let run = dx.hypot(dy);
    if !run.is_finite() || run <= 1e-9 {
        return 0.0;
    }
    points
        .iter()
        .map(|p| {
            let t = (((p.0 - first.0) * dx + (p.1 - first.1) * dy) / (run * run)).clamp(0.0, 1.0);
            (p.0 - first.0 - t * dx).hypot(p.1 - first.1 - t * dy)
        })
        .fold(0.0_f64, f64::max)
}

/// A 6 m gravel bridge from (0, 0) to (6, 0) with 40 m of road before it arriving `deg` degrees off its axis and 40 m
/// after it leaving at `deg` degrees off it: the road turns at both ends of the bridge and then runs straight.
fn kinked_bridge(deg: f64) -> RoadGraph {
    let (s, c) = deg.to_radians().sin_cos();
    build_graph(&[
        road(1, &[1, 2], &[(-40.0 * c, -40.0 * s), (0.0, 0.0)]),
        feature(2, Family::Grav, true, 1, &[2, 3], &[(0.0, 0.0), (6.0, 0.0)]),
        road(3, &[3, 4], &[(6.0, 0.0), (6.0 + 40.0 * c, -40.0 * s)]),
    ])
}

#[test]
fn a_model_may_leave_a_road_that_bends_twelve_degrees_at_the_bridge_end() {
    // the 6 m bridge bends by 12 degrees right at each end and then runs straight for 40 m: the 19.7 m deck is laid
    // straight on the chord between the ends of the road it spans, 6.85 m into the road at each end, and the road
    // under it strays 6.85 m * sin(12 degrees) = 1.42 m from that chord, under the 2 m limit, so the bridge gets the
    // model grown into both banks (before this rule the 12 degree turn at each joint refused every model and the
    // bridge was an embankment)
    let g = kinked_bridge(12.0);
    let (out, fits) = fit(&g);
    let f = &fits[0];
    assert_eq!(model(&f.kind), Some(("bridge_wood2", 1)), "{f:?}");
    assert!(
        near(f.grown.0, 6.85, 1e-2) && near(f.grown.1, 6.85, 1e-2),
        "{:?}",
        f.grown
    );
    assert_eq!(f.fallback, Vec::new(), "{:?}", f.fallback);
    // the deck is the chord of the grown stretch, and the road it was grown over stays within the limit of it
    let deck = stray_from_chord(&bridge_of(&out).points);
    assert!(deck <= GROW_SIDEWAYS_M + 1e-9, "{deck}");
    // the road leaves the deck at 12 degrees at each end: it is led into the deck's heading there
    assert!(
        matches!(f.lead.0, Lead::Laid { .. }) && matches!(f.lead.1, Lead::Laid { .. }),
        "{:?}",
        f.lead
    );
}

#[test]
fn a_model_may_not_leave_a_road_that_bends_forty_degrees_at_the_bridge_end() {
    // the same bridge with a 40 degree turn at each end: the 6.85 m the deck grows into each road strays
    // 6.85 m * sin(40 degrees) = 4.4 m sideways, past the 2 m limit, and so does the longer wooden model (12.8 m of
    // growth each end): no model fits and nothing grows, so the water under the bridge gets a panel row
    let g = kinked_bridge(40.0);
    let (_, fits) = fit(&g);
    let f = &fits[0];
    assert!(matches!(f.kind, BridgeKind::Panels { .. }), "{f:?}");
    assert_eq!(f.grown, (0.0, 0.0));
    assert!(
        matches!(
            f.fallback.first(),
            Some(Fallback::ModelStrays { m, .. }) if *m > GROW_SIDEWAYS_M
        ),
        "{:?}",
        f.fallback
    );
    assert_eq!(f.fallback.last(), Some(&Fallback::PanelsOverCrossing));
}

#[test]
fn a_model_may_sit_on_a_bridge_whose_own_line_bends() {
    // a 10 m asphalt bridge drawn as 5 m east and 5 m at 12 degrees: its middle point lies 0.52 m off the chord of
    // the whole (5 m * sin(6 degrees) either side), well under 2 m, so the 25 m metal deck grown 7.5 m into the
    // straight road at each end holds (before this rule the bridge's own 12 degree turn refused every model)
    let (s12, c12) = 12.0_f64.to_radians().sin_cos();
    let middle = (5.0, 0.0);
    let end = (5.0 + 5.0 * c12, 5.0 * s12);
    let g = build_graph(&[
        road(1, &[1, 2], &[(-100.0, 0.0), (0.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[2, 3, 5],
            &[(0.0, 0.0), middle, end],
        ),
        road(
            3,
            &[5, 4],
            &[end, (end.0 + 200.0 * c12, end.1 + 200.0 * s12)],
        ),
    ]);
    let (out, fits) = fit(&g);
    let f = &fits[0];
    assert!(near(f.own_turn_deg, 12.0, 1e-6), "{f:?}");
    assert_eq!(model(&f.kind), Some(("bridge_metal_25", 1)), "{f:?}");
    assert!(
        near(f.grown.0, 7.5, 1e-2) && near(f.grown.1, 7.5, 1e-2),
        "{:?}",
        f.grown
    );
    let deck = stray_from_chord(&bridge_of(&out).points);
    assert!(deck <= GROW_SIDEWAYS_M + 1e-9, "{deck}");
}

// --- curve chains -----------------------------------------------------------------------------------------------

/// A line of `arc` metres on a circle of `radius`, in steps of 1 m, from the origin, heading east and turning left
/// (north): the line of a bridge that bends.
fn arc_line(radius: f64, arc: f64) -> Vec<(f64, f64)> {
    let point = |s: f64| {
        let a = s / radius;
        (radius * a.sin(), radius * (1.0 - a.cos()))
    };
    let mut line = vec![point(0.0)];
    let mut s = 0.0;
    while s + 1.0 < arc {
        s += 1.0;
        line.push(point(s));
    }
    line.push(point(arc));
    line
}

/// The point `d` metres along a line.
fn along(line: &[(f64, f64)], d: f64) -> (f64, f64) {
    let mut at = 0.0;
    for w in line.windows(2) {
        let &[a, b] = w else { continue };
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        if d <= at + seg {
            let t = if seg > 0.0 { (d - at) / seg } else { 0.0 };
            return (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
        }
        at += seg;
    }
    line.last().copied().unwrap()
}

/// The turn at the middle station of a line's chords, in degrees.
fn joint_turn(line: &[(f64, f64)], stations: (f64, f64, f64)) -> f64 {
    let (before, joint, after) = stations;
    let heading = |from: f64, to: f64| {
        let (start, end) = (along(line, from), along(line, to));
        (end.0 - start.0).atan2(end.1 - start.1)
    };
    let turn = (heading(joint, after) - heading(before, joint)).rem_euclid(std::f64::consts::TAU);
    (if turn > std::f64::consts::PI {
        std::f64::consts::TAU - turn
    } else {
        turn
    })
    .to_degrees()
}

#[test]
fn chord_stations_follow_a_gentle_curve() {
    // three chords of 21.1 m (the concrete bridge) on a 200 m radius: each one is a straight deck of its own, and
    // the joints between them turn by 6.05 degrees
    let line = arc_line(200.0, 70.0);
    let stations = chord_stations(&line, 0.0, 21.1, 3).unwrap();
    assert_eq!(stations.len(), 4, "{stations:?}");
    assert!(near(stations[0], 0.0, 1e-9), "{stations:?}");
    for w in stations.windows(2) {
        let &[a, b] = w else { continue };
        let (from, to) = (along(&line, a), along(&line, b));
        assert!(
            near((to.0 - from.0).hypot(to.1 - from.1), 21.1, 1e-6),
            "{a}..{b}"
        );
    }
    for w in stations.windows(3) {
        let &[a, b, c] = w else { continue };
        let turn = joint_turn(&line, (a, b, c));
        assert!(turn <= CHAIN_JOINT_MAX_DEG + 1e-9, "{a}..{b}..{c}: {turn}");
        assert!(near(turn, 6.05, 0.05), "{a}..{b}..{c}: {turn}");
    }
}

#[test]
fn chord_stations_refuse_a_tight_curve() {
    // 21.1 m chords on a 40 m radius stay within 2 m of the line (1.42 m), but each joint would turn by 30 degrees:
    // one chord is a deck on the line, two are not
    let tight = arc_line(40.0, 45.0);
    assert_eq!(chord_stations(&tight, 0.0, 21.1, 2), None);
    assert!(chord_stations(&tight, 0.0, 21.1, 1).is_some());
    // a line that is no line, and a chord that is no length
    let straight = vec![(0.0, 0.0), (30.0, 0.0)];
    assert_eq!(chord_stations(&[], 0.0, 21.1, 1), None);
    assert_eq!(chord_stations(&straight, 0.0, f64::NAN, 1), None);
    assert_eq!(
        chord_stations(&[(0.0, 0.0), (f64::NAN, 0.0)], 0.0, 1.0, 1),
        None
    );
}

#[test]
fn a_chain_past_the_end_of_the_line_is_none() {
    let line = vec![(0.0, 0.0), (30.0, 0.0)];
    // one chord fits, two run past the end
    assert!(chord_stations(&line, 0.0, 21.1, 1).is_some());
    assert_eq!(chord_stations(&line, 0.0, 21.1, 2), None);
    // nor does the last one fit from where it starts
    assert_eq!(chord_stations(&line, 15.0, 21.1, 1), None);
}

#[test]
fn a_gentle_curve_over_a_stream_gets_one_model_over_the_crossing() {
    // a 60 m asphalt 3 bridge on a 150 m radius with a stream under 25..35 m and no straight road beside it: the
    // 21.1 m concrete deck over the crossing lies on the chord of its own span, which stays 0.37 m to the side of
    // the curve, so one model covers the crossing and the road around it is an embankment (the 8 degrees its
    // chord turns by are no reason against it any more)
    let c = synthetic_catalog();
    let points = arc_line(150.0, 60.0);
    let s = site_line(
        60.0,
        Family::Asf3,
        (0.0, 0.0),
        &points,
        vec![(25.0, 35.0)],
        &flat,
    );
    let choice = choose(&c, &s);
    assert_eq!(
        choice.kind,
        BridgeKind::Model {
            model: choice_model(&c, Family::Asf3, 0),
            count: 1,
        },
        "{choice:?}"
    );
    assert!(choice.on_embankment, "{choice:?}");
    // no model spans the whole bridge: the longest, three end to end, needs more room than there is
    assert_eq!(
        choice.fallback.first(),
        Some(&Fallback::ModelNoRoom {
            model: choice_model(&c, Family::Asf3, 1),
        }),
        "{:?}",
        choice.fallback
    );
    assert!(
        choice.fallback.contains(&Fallback::NoModelFits),
        "{:?}",
        choice.fallback
    );
    // the deck stays inside the bridge, over the crossing
    assert!(near(choice.length, 21.1, 0.01), "{choice:?}");
    assert!(
        choice.grown.0 <= 1e-9 && choice.grown.1 <= 1e-9,
        "{choice:?}"
    );
    let (start, end) = (-choice.grown.0, -choice.grown.0 + choice.length);
    assert!(start <= 25.0 && end >= 35.0, "{start}..{end}");
}

#[test]
fn a_wide_crossing_on_a_curve_gets_a_chain() {
    // an 80 m asphalt 3 bridge on a 200 m radius with a river 55 m wide under 10..65 m and no room at its ends:
    // one model over the crossing would be three concrete decks in a row on one chord, which lies 3.5 m to the
    // side of the curve, so the decks are chained along it instead, each on a chord of its own (0.28 m off the
    // line, and 6 degrees against the one before it), and the road around them is an embankment
    let c = synthetic_catalog();
    let points = arc_line(200.0, 80.0);
    let s = site_line(
        80.0,
        Family::Asf3,
        (0.0, 0.0),
        &points,
        vec![(10.0, 65.0)],
        &flat,
    );
    let choice = choose(&c, &s);
    assert!(
        matches!(choice.kind, BridgeKind::Curve { count: 3, .. }),
        "{choice:?}"
    );
    assert!(choice.on_embankment, "{choice:?}");
    assert_eq!(choice.fallback.last(), Some(&Fallback::CurveChain));
    assert!(
        choice.fallback.iter().any(|f| matches!(
            f,
            Fallback::ModelStrays { model, .. } if *model == choice_model(&c, Family::Asf3, 1)
        )),
        "{:?}",
        choice.fallback
    );
    assert!(
        choice.kind.to_string().ends_with("x 3 on a curve"),
        "{choice:?}"
    );
    // the chain lies inside the bridge and covers the crossing
    assert!(
        choice.grown.0 <= 1e-9 && choice.grown.1 <= 1e-9,
        "{choice:?}"
    );
    let (start, end) = (-choice.grown.0, -choice.grown.0 + choice.length);
    assert!(start <= 10.0 && end >= 65.0, "{start}..{end}");
    assert!(!Fallback::CurveChain.to_string().is_empty());
}

#[test]
fn a_curve_over_a_road_gets_panels() {
    // the same bridge with a road below it: the concrete deck the gentle curve allows would lie right over the
    // road, but its cross walls stand on the road wherever it lies, so the bridge is a panel grid
    let c = synthetic_catalog();
    let points = arc_line(150.0, 60.0);
    let mut s = site_line(
        60.0,
        Family::Asf3,
        (0.0, 0.0),
        &points,
        vec![(25.0, 35.0)],
        &flat,
    );
    s.below = vec![Below {
        station: 30.0,
        angle: std::f64::consts::FRAC_PI_2,
        family: Family::Grav,
        at: (0.0, 30.0),
        lower: "2:5-6".to_string(),
    }];
    let choice = choose(&c, &s);
    assert!(
        matches!(choice.kind, BridgeKind::Panels { .. }),
        "{choice:?}"
    );
    assert!(
        choice
            .fallback
            .iter()
            .any(|f| matches!(f, Fallback::ModelBlocksRoad { .. })),
        "{:?}",
        choice.fallback
    );
    assert!(
        !choice.fallback.contains(&Fallback::CurveChain),
        "{:?}",
        choice.fallback
    );
}

#[test]
fn a_bridge_of_three_metres_is_still_plain_road() {
    let c = synthetic_catalog();
    for family in [Family::Asf1, Family::Grav] {
        let choice = choose(&c, &site(FILL_MAX_M, family, (20.0, 20.0)));
        assert_eq!(choice.kind, BridgeKind::Fill, "{family:?}");
        assert!(!choice.on_embankment, "{family:?}");
    }
}

// --- the graph -------------------------------------------------------------------------------------------------

fn feature(
    way: i64,
    family: Family,
    bridge: bool,
    layer: i8,
    nodes: &[i64],
    points: &[(f64, f64)],
) -> Feature {
    Feature {
        id: format!("osm/way/{way}/0"),
        way_id: way,
        source: Source::Osm,
        kind: FeatureKind::Road {
            service: false,
            family,
            drivable: true,
            bridge,
            tunnel: false,
            roundabout: false,
            layer,
            use_sidepath: false,
            oneway: naves_core::features::Oneway::No,
            paving: None,
            held: false,
            plan: false,
            earthwork: true,
            link: false,
            unclassified: false,
            small_street: false,
            look: naves_core::catalog::RoadLook::Own,
        },
        points: points.to_vec(),
        nodes: nodes.to_vec(),
    }
}

fn road(way: i64, nodes: &[i64], points: &[(f64, f64)]) -> Feature {
    feature(way, Family::Asf3, false, 0, nodes, points)
}

fn len(s: &Stretch) -> f64 {
    s.points
        .windows(2)
        .map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1))
        .sum()
}

fn total(g: &RoadGraph) -> f64 {
    g.stretches.iter().map(len).sum()
}

/// 100 m road, a bridge of `family` `bridge_m` long, 100 m road, in one line.
fn road_bridge_road(family: Family, bridge_m: f64) -> RoadGraph {
    build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            2,
            family,
            true,
            1,
            &[2, 3],
            &[(100.0, 0.0), (100.0 + bridge_m, 0.0)],
        ),
        road(
            3,
            &[3, 4],
            &[(100.0 + bridge_m, 0.0), (200.0 + bridge_m, 0.0)],
        ),
    ])
}

/// The bridges of `graph` fitted with the synthetic catalog, every bridge over water (a lake on the whole map): a
/// bridge with nothing underneath it is plain road (see [`choose`]), so a fixture that wants a part has water under it.
fn fit(graph: &RoadGraph) -> (RoadGraph, Vec<BridgeFit>) {
    let c = synthetic_catalog();
    fit_bridges_with_water(
        graph,
        &|s: &BridgeSite| choose(&c, s),
        &|_| 0.0,
        &BridgeWater {
            lines: &[],
            in_water: &|_| true,
            upper: &[],
        },
        &[],
    )
}

fn bridge_of(g: &RoadGraph) -> &Stretch {
    g.stretches
        .iter()
        .find(|s| s.bridge_kind.is_some())
        .unwrap()
}

#[test]
fn the_straight_room_ends_a_metre_before_the_next_junction() {
    let g = road_bridge_road(Family::Asf1, 16.7);
    let i = g.stretches.iter().position(|s| s.bridge).unwrap();
    let (before, after) = straight_room(&g, i);
    assert!(near(before, 100.0 - GROW_KEEP_M, 1e-9), "{before}");
    assert!(near(after, 100.0 - GROW_KEEP_M, 1e-9), "{after}");
    // a stretch that is not there has none
    assert_eq!(straight_room(&g, 99), (0.0, 0.0));
}

#[test]
fn a_bridge_grows_evenly_along_a_straight_road() {
    let g = road_bridge_road(Family::Asf1, 16.7);
    let (out, fits) = fit(&g);
    let b = bridge_of(&out);
    assert!(b.bridge);
    assert_eq!(
        b.bridge_kind.as_ref().and_then(model),
        Some(("bridge_metal_25", 1))
    );
    assert!(near(len(b), 25.0, 1e-6), "{}", len(b));
    assert!(near(b.points[0].0, 95.85, 1e-6), "{:?}", b.points);
    assert!(near(total(&out), total(&g), 1e-6));
    // the ids stay
    let ids = |g: &RoadGraph| g.stretches.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&out), ids(&g));
    assert_eq!(fits.len(), 1);
    let f = &fits[0];
    assert!(near(f.length, 16.7, 1e-9));
    assert!(near(f.grown.0, 4.15, 1e-6) && near(f.grown.1, 4.15, 1e-6));
    assert!(near(f.turn_deg.0, 0.0, 1e-9) && near(f.turn_deg.1, 0.0, 1e-9));
    assert_eq!(f.stretches, vec![f.stretch.clone()]);
    assert_eq!(f.fallback, Vec::new());
}

#[test]
fn a_bridge_between_two_thirty_degree_bends_grows_only_as_far_as_the_road_stays_near() {
    // the road turns by 30 degrees right at both ends of a 13.2 m gravel bridge: the deck grows 3.25 m into each
    // side, strays 3.25 m * sin(30 degrees) = 1.63 m from its chord, and is led into the deck's heading at both
    // ends, since the road there leaves at 30 degrees
    let (s30, c30) = 30.0_f64.to_radians().sin_cos();
    let g = build_graph(&[
        road(1, &[1, 2], &[(-50.0 * c30, 50.0 * s30), (0.0, 0.0)]),
        feature(
            2,
            Family::Grav,
            true,
            1,
            &[2, 3],
            &[(0.0, 0.0), (13.2, 0.0)],
        ),
        road(3, &[3, 4], &[(13.2, 0.0), (13.2 + 50.0 * c30, 50.0 * s30)]),
    ]);
    let (out, fits) = fit(&g);
    let f = &fits[0];
    assert_eq!(model(&f.kind), Some(("bridge_wood2", 1)), "{f:?}");
    assert!(
        near(f.grown.0, 3.25, 1e-2) && near(f.grown.1, 3.25, 1e-2),
        "{:?}",
        f.grown
    );
    assert_eq!(f.fallback, Vec::new(), "{:?}", f.fallback);
    assert!(
        near(f.room.0, 49.0, 1e-6) && near(f.room.1, 49.0, 1e-6),
        "{f:?}"
    );
    assert_eq!(
        f.room_end,
        (RoomEnd::ShortNeighbour, RoomEnd::ShortNeighbour)
    );
    let deck = stray_from_chord(&bridge_of(&out).points);
    assert!(deck <= GROW_SIDEWAYS_M + 1e-9, "{deck}");
    assert!(
        matches!(f.lead.0, Lead::Laid { .. }) && matches!(f.lead.1, Lead::Laid { .. }),
        "{:?}",
        f.lead
    );
}

#[test]
fn a_model_grows_into_a_road_that_bends_gently() {
    // after the bridge the road bends by 2 degrees every 2 m: the deck grows 4.15 m into it, where it has turned by
    // 4 degrees, and the deck's chord stays 0.04 m from the road there, well within the 2 m limit; the turn the
    // model grew into is reported
    let mut after = vec![(16.7, 0.0)];
    let mut heading = 0.0_f64;
    for _ in 0..40 {
        let &(x, y) = after.last().unwrap();
        after.push((x + 2.0 * heading.cos(), y + 2.0 * heading.sin()));
        heading += 2.0_f64.to_radians();
    }
    let nodes: Vec<i64> = (3..3 + 41).collect();
    let g = build_graph(&[
        road(1, &[1, 2], &[(-100.0, 0.0), (0.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[2, 3],
            &[(0.0, 0.0), (16.7, 0.0)],
        ),
        road(3, &nodes, &after),
    ]);
    let (out, fits) = fit(&g);
    let f = &fits[0];
    // the room of the model is the whole neighbour less the metre it keeps, whatever its turns (the room of a
    // bridge span, which `straight_room` gives, is still cut where the road turns)
    assert!(near(f.room.1, 79.0, 1e-6), "{:?}", f.room);
    assert_eq!(model(&f.kind), Some(("bridge_metal_25", 1)));
    assert!(
        near(f.grown.0, 4.15, 1e-6) && near(f.grown.1, 4.15, 1e-6),
        "{:?}",
        f.grown
    );
    assert!(near(f.turn_deg.1, 4.0, 1e-6), "{:?}", f.turn_deg);
    assert_eq!(f.room_end.1, RoomEnd::ShortNeighbour);
    let deck = stray_from_chord(&bridge_of(&out).points);
    assert!(deck <= GROW_SIDEWAYS_M + 1e-9, "{deck}");
}

#[test]
fn bridge_ways_that_follow_each_other_are_one_bridge() {
    // two bridge ways of 10 m (their layers differ, so they are two stretches): 20 m is a metal bridge
    let g = build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[2, 3],
            &[(100.0, 0.0), (110.0, 0.0)],
        ),
        feature(
            3,
            Family::Asf1,
            true,
            2,
            &[3, 4],
            &[(110.0, 0.0), (120.0, 0.0)],
        ),
        road(4, &[4, 5], &[(120.0, 0.0), (220.0, 0.0)]),
    ]);
    assert_eq!(g.stretches.iter().filter(|s| s.bridge).count(), 2);
    let (out, fits) = fit(&g);
    assert_eq!(fits.len(), 1);
    let f = &fits[0];
    assert_eq!(f.stretches.len(), 2);
    assert!(near(f.length, 20.0, 1e-9));
    assert_eq!(model(&f.kind), Some(("bridge_metal_25", 1)));
    let bridges: Vec<_> = out.stretches.iter().filter(|s| s.bridge).collect();
    assert_eq!(bridges.len(), 1);
    assert_eq!(bridges[0].id, f.stretch);
    assert!(f.stretches.contains(&f.stretch));
    assert!(near(len(bridges[0]), 25.0, 1e-6));
    assert_eq!(bridges[0].layer, 2);
    assert!(near(total(&out), 220.0, 1e-6));
    // every node meets two stretches
    assert!(out.crossings.iter().all(|c| c.stretches.len() == 2));
}

#[test]
fn a_bridge_between_two_junction_stubs_never_grows_through_a_junction() {
    // 1 m of road at each end, then 3-way crossings
    let g = build_graph(&[
        road(1, &[1, 2], &[(-1.0, 0.0), (0.0, 0.0)]),
        road(5, &[1, 6], &[(-1.0, 0.0), (-1.0, 50.0)]),
        road(6, &[1, 7], &[(-1.0, 0.0), (-1.0, -50.0)]),
        feature(2, Family::Asf1, true, 1, &[2, 3], &[(0.0, 0.0), (4.0, 0.0)]),
        road(3, &[3, 4], &[(4.0, 0.0), (5.0, 0.0)]),
        road(7, &[4, 8], &[(5.0, 0.0), (5.0, 50.0)]),
        road(8, &[4, 9], &[(5.0, 0.0), (5.0, -50.0)]),
    ]);
    let (out, fits) = fit(&g);
    // no model has room for a 4 m bridge here, and the stream under it gets a panel row that needs none: no growth
    assert!(
        matches!(fits[0].kind, BridgeKind::Panels { .. }),
        "{:?}",
        fits[0]
    );
    assert_eq!(fits[0].grown, (0.0, 0.0));
    assert_eq!(
        fits[0].room_end,
        (RoomEnd::ShortNeighbour, RoomEnd::ShortNeighbour)
    );
    for s in &g.stretches {
        let o = out.stretches.iter().find(|o| o.id == s.id).unwrap();
        assert_eq!(o.points, s.points);
    }
    // a panel row is a bridge: the stretch keeps its bridge flag
    assert!(out.stretches.iter().any(|s| s.bridge));
    assert!(near(total(&out), total(&g), 1e-6));
}

#[test]
fn the_room_says_why_it_ends() {
    // a bridge from a 3-way crossing to a dead end
    let g = build_graph(&[
        road(1, &[1, 2], &[(-50.0, 0.0), (0.0, 0.0)]),
        road(5, &[2, 6], &[(0.0, 0.0), (0.0, 50.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[2, 3],
            &[(0.0, 0.0), (16.7, 0.0)],
        ),
    ]);
    let (_, fits) = fit(&g);
    assert_eq!(fits[0].room_end, (RoomEnd::Junction, RoomEnd::DeadEnd));
    assert_eq!(fits[0].room, (0.0, 0.0));
    for reason in [
        RoomEnd::Junction,
        RoomEnd::BridgeNode,
        RoomEnd::Bridge,
        RoomEnd::DeadEnd,
        RoomEnd::ShortNeighbour,
        RoomEnd::Tunnel,
    ] {
        assert_ne!(reason.to_string(), "");
    }
}

#[test]
fn bridges_that_meet_at_a_node_of_bridges_reach_it_and_grow_the_other_way() {
    // a fork of three bridges at node 2: a 2 m one and two of 10 m, each with road at its other end
    let g = build_graph(&[
        road(1, &[1, 3], &[(-50.0, 0.0), (-2.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[3, 2],
            &[(-2.0, 0.0), (0.0, 0.0)],
        ),
        feature(
            3,
            Family::Asf1,
            true,
            1,
            &[2, 4],
            &[(0.0, 0.0), (10.0, 0.0)],
        ),
        feature(
            4,
            Family::Asf1,
            true,
            1,
            &[2, 5],
            &[(0.0, 0.0), (0.0, 10.0)],
        ),
        road(5, &[4, 6], &[(10.0, 0.0), (60.0, 0.0)]),
        road(6, &[5, 7], &[(0.0, 10.0), (0.0, 60.0)]),
    ]);
    let (out, fits) = fit(&g);
    assert_eq!(fits.len(), 3);
    // at the shared node no model has room, so each of the three reaches it exactly and grows into the road at
    // its far end only; none of them is filled
    for f in &fits {
        assert_eq!(model(&f.kind), Some(("bridge_metal_25", 1)), "{f:?}");
        assert!(
            near(f.grown.0, 0.0, 1e-9) || near(f.grown.1, 0.0, 1e-9),
            "{f:?}"
        );
        assert!(near(f.grown.0 + f.grown.1, 25.0 - f.length, 1e-6), "{f:?}");
        assert_eq!(f.fallback, Vec::new(), "{f:?}");
        assert!(
            f.room_end.0 == RoomEnd::BridgeNode || f.room_end.1 == RoomEnd::BridgeNode,
            "{f:?}"
        );
    }
    assert!(near(total(&out), total(&g), 1e-9));
}

#[test]
fn a_filled_bridge_is_plain_road_for_the_room_beside_it() {
    let g = road_bridge_road(Family::Asf1, 2.0);
    let (out, fits) = fit(&g);
    assert_eq!(fits[0].kind, BridgeKind::Fill);
    // the road before it reaches into the filled stretch, keeping a metre of it
    let first = out
        .stretches
        .iter()
        .position(|s| s.id.starts_with("1:"))
        .unwrap();
    let (_, after) = straight_room(&out, first);
    assert!(near(after, 2.0 - GROW_KEEP_M, 1e-9), "{after}");
}

#[test]
fn a_model_is_never_laid_on_a_bridge_that_strays_too_far() {
    // a 17 m Asf1 bridge drawn as a 40 degree arc between straight roads
    let radius = 17.0 / 40.0_f64.to_radians();
    let arc: Vec<(f64, f64)> = (0..=10)
        .map(|k| {
            let a = 40.0_f64.to_radians() * f64::from(k) / 10.0;
            (radius * a.sin(), radius * (1.0 - a.cos()))
        })
        .collect();
    let end = *arc.last().unwrap();
    let out_dir = (40.0_f64.to_radians().cos(), 40.0_f64.to_radians().sin());
    let nodes: Vec<i64> = (2..=12).collect();
    let g = build_graph(&[
        road(1, &[1, 2], &[(-100.0, 0.0), (0.0, 0.0)]),
        feature(2, Family::Asf1, true, 1, &nodes, &arc),
        road(
            3,
            &[12, 13],
            &[end, (end.0 + 100.0 * out_dir.0, end.1 + 100.0 * out_dir.1)],
        ),
    ]);
    let (_, fits) = fit(&g);
    let f = &fits[0];
    // 36 degrees over its own nine vertices (and 4 at each joint): the deck grown 4.15 m into the straight road at
    // each end lies 2.9 m to the side of the chord, past the 2 m limit, so no model covers it and the water under it
    // gets a panel row
    assert!(f.own_turn_deg > 35.0, "{f:?}");
    assert!(matches!(f.kind, BridgeKind::Panels { .. }), "{f:?}");
    assert!(
        matches!(
            f.fallback.first(),
            Some(Fallback::ModelStrays { m, .. }) if *m > GROW_SIDEWAYS_M
        ),
        "{:?}",
        f.fallback
    );
}

#[test]
fn the_joined_bridge_has_the_id_of_its_lower_outer_way_and_its_edits_still_apply() {
    use naves_core::objects::{
        ObjectId, Override, Overrides, PinnedEdit, apply_overrides, road_objects,
    };
    use naves_core::roadplace::place_network;
    // three bridge ways (their layers differ), the one in the middle with the lowest way id
    let g = build_graph(&[
        road(10, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            5,
            Family::Asf1,
            true,
            1,
            &[2, 3],
            &[(100.0, 0.0), (106.0, 0.0)],
        ),
        feature(
            1,
            Family::Asf1,
            true,
            2,
            &[3, 4],
            &[(106.0, 0.0), (112.0, 0.0)],
        ),
        feature(
            7,
            Family::Asf1,
            true,
            3,
            &[4, 5],
            &[(112.0, 0.0), (120.0, 0.0)],
        ),
        road(11, &[5, 6], &[(120.0, 0.0), (220.0, 0.0)]),
    ]);
    let (out, fits) = fit(&g);
    assert_eq!(fits.len(), 1);
    let f = &fits[0];
    assert_eq!(f.stretch, "5:2-3");
    assert_eq!(f.stretches.len(), 3);
    assert_eq!(model(&f.kind), Some(("bridge_metal_25", 1)));
    let catalog = synthetic_catalog();
    let net = place_network(&out, &catalog).unwrap();
    let objects = road_objects(&net);
    let deck = objects
        .iter()
        .find(|o| o.model.contains("bridge_metal_25"))
        .unwrap();
    assert_eq!(deck.id.feature, "5:2-3");
    let edit = |feature: &str| PinnedEdit {
        id: ObjectId {
            feature: feature.to_string(),
            preset: "road".to_string(),
            slot: deck.id.slot,
        },
        generated_model: deck.model.clone(),
        generated_at: (deck.x, deck.y),
        generated_yaw: deck.yaw,
        edit: Override::Replaced {
            model: "other".to_string(),
        },
    };
    // an edit on the first outer way finds the deck by name ...
    let (placed, orphans, _) = apply_overrides(
        &objects,
        &Overrides {
            edits: vec![edit("5:2-3")],
        },
    );
    assert_eq!(orphans.len(), 0);
    assert!(placed.iter().any(|o| o.model == "other" && o.id.is_some()));
    // ... and one that names no stretch of the bridge still finds it by place
    let (placed, orphans, _) = apply_overrides(
        &objects,
        &Overrides {
            edits: vec![edit("1:3-4")],
        },
    );
    assert_eq!(orphans.len(), 0);
    assert!(placed.iter().any(|o| o.model == "other" && o.id.is_some()));
    // only an edit whose object was somewhere else is kept as an object of its own
    let mut far = edit("1:3-4");
    far.generated_at = (deck.x + 100.0, deck.y);
    let (_, orphans, _) = apply_overrides(&objects, &Overrides { edits: vec![far] });
    assert_eq!(orphans.len(), 1);
}

#[test]
fn every_bridge_of_the_input_is_in_the_output_list() {
    let (s, c) = 0.5_f64.sin_cos();
    let g = build_graph(&[
        // a fill, a panel row and a model on one road, and a bridge that is a loop
        road(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[2, 3],
            &[(100.0, 0.0), (102.0, 0.0)],
        ),
        road(3, &[3, 4], &[(102.0, 0.0), (200.0, 0.0)]),
        feature(
            4,
            Family::Asf1,
            true,
            1,
            &[4, 5],
            &[(200.0, 0.0), (210.0, 0.0)],
        ),
        road(5, &[5, 6], &[(210.0, 0.0), (300.0, 0.0)]),
        feature(
            6,
            Family::Asf1,
            true,
            1,
            &[6, 7],
            &[(300.0, 0.0), (320.0, 0.0)],
        ),
        road(7, &[7, 8], &[(320.0, 0.0), (400.0, 0.0)]),
        feature(
            8,
            Family::Grav,
            true,
            1,
            &[20, 21, 22, 20],
            &[
                (0.0, 500.0),
                (10.0 * c, 500.0 + 10.0 * s),
                (10.0, 500.0),
                (0.0, 500.0),
            ],
        ),
        // a bridge of zero length, and one with a coordinate that is not a number
        feature(
            9,
            Family::Asf1,
            true,
            1,
            &[30, 31],
            &[(0.0, 600.0), (0.0, 600.0)],
        ),
        feature(
            10,
            Family::Asf1,
            true,
            1,
            &[40, 41],
            &[(0.0, 700.0), (f64::NAN, 710.0)],
        ),
    ]);
    let ids: Vec<String> = g
        .stretches
        .iter()
        .filter(|s| s.bridge)
        .map(|s| s.id.clone())
        .collect();
    let (out, fits) = fit(&g);
    let listed: Vec<String> = fits.iter().flat_map(|f| f.stretches.clone()).collect();
    for id in &ids {
        assert!(listed.contains(id), "{id} missing from {listed:?}");
    }
    assert_eq!(listed.len(), ids.len());
    let kinds: Vec<&BridgeKind> = fits.iter().map(|f| &f.kind).collect();
    assert!(kinds.contains(&&BridgeKind::Fill), "{kinds:?}");
    assert!(
        kinds.iter().any(|k| matches!(k, BridgeKind::Model { .. })),
        "{kinds:?}"
    );
    // every bridge here is over water, so none of them is plain road held to its line (see `choose`)
    assert!(
        kinds.iter().all(|k| !matches!(k, BridgeKind::Embankment)),
        "{kinds:?}"
    );
    // every stretch that was a bridge says what it is to be
    for id in &ids {
        let s = out.stretches.iter().find(|s| &s.id == id).unwrap();
        assert!(s.bridge_kind.is_some(), "{id}");
    }
    // the same input gives the same output (compared as text: a length that is not a number is not equal to
    // itself)
    assert_eq!(format!("{:?}", fit(&g)), format!("{:?}", (out, fits)));
}

#[test]
fn a_choice_closure_decides_and_the_graph_follows() {
    // whatever the closure says is laid: here a chain of two of a 20 m model on a 16.7 m bridge
    let g = road_bridge_road(Family::Asf1, 16.7);
    let choice = |s: &BridgeSite| Choice {
        kind: BridgeKind::Model {
            model: "x".to_string(),
            count: 2,
        },
        length: 40.0,
        grown: (s.room.0.min(11.65), 11.65),
        fallback: Vec::new(),
        lead_radius: 15.0,
        slid: 0.0,
        below: Vec::new(),
        on_embankment: false,
    };
    let (out, fits) = fit_bridges(&g, &choice, &|_| 0.0);
    assert!(near(len(bridge_of(&out)), 40.0, 1e-6));
    assert!(near(fits[0].part_length, 40.0, 1e-9));
}

#[test]
fn the_straight_room_stops_a_metre_before_a_junction_and_a_dead_end() {
    // the road before the bridge is 12 m long and ends at a 3-way crossing, the one after is a 7 m dead end
    let g = build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (12.0, 0.0)]),
        road(9, &[1, 8], &[(0.0, 0.0), (0.0, 50.0)]),
        road(7, &[1, 6], &[(0.0, 0.0), (0.0, -50.0)]),
        feature(
            2,
            Family::Asf3,
            true,
            1,
            &[2, 3],
            &[(12.0, 0.0), (20.0, 0.0)],
        ),
        road(3, &[3, 4], &[(20.0, 0.0), (27.0, 0.0)]),
    ]);
    let i = g.stretches.iter().position(|s| s.bridge).unwrap();
    let (before, after) = straight_room(&g, i);
    assert!(
        near(before, 11.0, 1e-9) && near(after, 6.0, 1e-9),
        "{before} {after}"
    );
}

#[test]
fn a_neighbour_is_never_used_up() {
    // whatever the choice asks for, the road beside the bridge keeps a metre
    let g = road_bridge_road(Family::Asf1, 8.0);
    let greedy = |_: &BridgeSite| Choice {
        kind: BridgeKind::Model {
            model: "x".to_string(),
            count: 16,
        },
        length: 400.0,
        grown: (196.0, 196.0),
        fallback: Vec::new(),
        lead_radius: 15.0,
        slid: 0.0,
        below: Vec::new(),
        on_embankment: false,
    };
    let (out, fits) = fit_bridges(&g, &greedy, &|_| 0.0);
    assert!(
        out.stretches
            .iter()
            .filter(|s| s.bridge_kind.is_none())
            .all(|s| len(s) >= GROW_KEEP_M - 1e-9),
        "{:?}",
        out.stretches.iter().map(len).collect::<Vec<_>>()
    );
    assert!(near(fits[0].grown.0, 99.0, 1e-9) && near(fits[0].grown.1, 99.0, 1e-9));
    assert!(near(total(&out), total(&g), 1e-6));
}

#[test]
fn odd_sites_are_a_fill_or_a_row_and_say_so() {
    let c = synthetic_catalog();
    assert_eq!(
        bridge_kind(&c, &site(f64::INFINITY, Family::Asf1, ROOM)),
        BridgeKind::Fill
    );
    // a line that is not a number cannot be measured: no deck is laid on it
    let mut s = site(16.7, Family::Asf1, ROOM);
    s.line = &A_LINE_THAT_IS_NOT_A_NUMBER;
    let choice = choose(&c, &s);
    assert!(
        matches!(choice.fallback.first(), Some(Fallback::ModelStrays { m, .. }) if m.is_infinite()),
        "{:?}",
        choice.fallback
    );
    assert!(format!("{s:?}").contains("BridgeSite"));
    for f in [
        Fallback::ModelNoRoom {
            model: "a\\b.p3d".to_string(),
        },
        Fallback::ModelStrays {
            model: "a\\b.p3d".to_string(),
            m: 7.0,
        },
        Fallback::NoModelFits,
        Fallback::PanelsOverCrossing,
        Fallback::NoParts,
    ] {
        assert_ne!(f.to_string(), "");
    }
}

#[test]
fn a_tunnel_or_the_same_road_at_both_ends_gives_no_room() {
    let mut tunnel = road(3, &[3, 4], &[(116.7, 0.0), (216.7, 0.0)]);
    if let FeatureKind::Road { tunnel: t, .. } = &mut tunnel.kind {
        *t = true;
    }
    let g = build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[2, 3],
            &[(100.0, 0.0), (116.7, 0.0)],
        ),
        tunnel,
    ]);
    let (_, fits) = fit(&g);
    assert_eq!(fits[0].room_end.1, RoomEnd::Tunnel);
    // a road that leaves the bridge's end and comes back to its start: it grows into it once
    let g = build_graph(&[
        road(
            1,
            &[1, 5, 6, 2],
            &[(0.0, 0.0), (0.0, 50.0), (16.7, 50.0), (16.7, 0.0)],
        ),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[2, 1],
            &[(16.7, 0.0), (0.0, 0.0)],
        ),
    ]);
    let (_, fits) = fit(&g);
    assert_eq!(fits.len(), 1);
    assert!(
        fits[0].room_end.0 == RoomEnd::Junction || fits[0].room_end.1 == RoomEnd::Junction,
        "{:?}",
        fits[0]
    );
}

#[test]
fn bridges_are_joined_whichever_way_their_ways_run_and_a_ring_of_bridges_stays() {
    // the bridge with the lower id runs away from the shared node, the other towards it
    let g = build_graph(&[
        road(1, &[30, 40], &[(20.0, 0.0), (120.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[20, 30],
            &[(10.0, 0.0), (20.0, 0.0)],
        ),
        feature(
            3,
            Family::Asf1,
            true,
            2,
            &[10, 20],
            &[(0.0, 0.0), (10.0, 0.0)],
        ),
        road(4, &[5, 10], &[(-100.0, 0.0), (0.0, 0.0)]),
    ]);
    let (out, fits) = fit(&g);
    assert_eq!(fits.len(), 1, "{fits:?}");
    assert_eq!(fits[0].stretch, "2:20-30");
    assert!(near(fits[0].length, 20.0, 1e-9));
    let joined = out.stretches.iter().find(|s| s.id == "2:20-30").unwrap();
    assert!(joined.start < joined.end);
    assert!(near(total(&out), total(&g), 1e-6));
    // three bridges in a ring: each is a bridge of its own
    let ring = build_graph(&[
        feature(
            5,
            Family::Asf1,
            true,
            1,
            &[1, 2],
            &[(0.0, 0.0), (10.0, 0.0)],
        ),
        feature(
            6,
            Family::Asf1,
            true,
            2,
            &[2, 3],
            &[(10.0, 0.0), (5.0, 8.0)],
        ),
        feature(7, Family::Asf1, true, 3, &[3, 1], &[(5.0, 8.0), (0.0, 0.0)]),
    ]);
    let (_, fits) = fit(&ring);
    assert_eq!(fits.len(), 3, "{fits:?}");
    assert!(fits.iter().all(|f| f.stretches.len() == 1));
}

#[test]
fn a_bridge_whose_models_cannot_stand_on_the_ground_gets_one_without_posts() {
    let c = synthetic_catalog();
    // the posts of bridge_wood_25 do not reach the ground in the middle of a 4 m valley, so that model is out;
    // bridge_wood2 (19.7 m) has no posts and is laid over the stream the bridge crosses
    let valley = |at: f64, _: f64| if (2.0..20.0).contains(&at) { -4.0 } else { 0.0 };
    let choice = choose(&c, &site_on(25.0, Family::Grav, ROOM, &valley));
    assert_eq!(model(&choice.kind), Some(("bridge_wood2", 1)), "{choice:?}");
    assert!(choice.on_embankment, "{choice:?}");
    assert_eq!(choice.fallback, vec![Fallback::NoModelFits], "{choice:?}");
    // on flat ground the same bridge is the wooden bridge on posts
    let flat_bridge = choose(&c, &site(25.0, Family::Grav, ROOM));
    assert_eq!(
        model(&flat_bridge.kind),
        Some(("bridge_wood_25", 1)),
        "{flat_bridge:?}"
    );
}

#[test]
fn the_deck_thickness_is_the_panels_at_their_scale_or_the_model_measured() {
    use naves_core::bridgekind::deck_thickness;
    let c = synthetic_catalog();
    // a 9 m gravel bridge with junctions right at its ends and a road crossing under it: no model fits over the
    // road, so three panels at scale 1, and the synthetic panel is 0.24 m thick
    let g = build_graph(&[
        road(1, &[1, 2], &[(-1.0, 0.0), (0.0, 0.0)]),
        road(5, &[1, 6], &[(-1.0, 0.0), (-1.0, 50.0)]),
        road(6, &[1, 7], &[(-1.0, 0.0), (-1.0, -50.0)]),
        feature(2, Family::Grav, true, 1, &[2, 3], &[(0.0, 0.0), (9.0, 0.0)]),
        road(3, &[3, 4], &[(9.0, 0.0), (10.0, 0.0)]),
        road(7, &[4, 8], &[(10.0, 0.0), (10.0, 50.0)]),
        road(8, &[4, 9], &[(10.0, 0.0), (10.0, -50.0)]),
        road(20, &[20, 21], &[(4.5, -30.0), (4.5, 30.0)]),
    ]);
    let (out, _) = fit(&g);
    let panels = deck_thickness(&c, bridge_of(&out)).unwrap();
    assert!(near(panels, 0.24, 1e-5), "{panels}");
    // a long one: a chain of models, whose thickness is the one measured on the model
    let g = build_graph(&[
        road(1, &[1, 2], &[(-100.0, 0.0), (0.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[2, 3],
            &[(0.0, 0.0), (60.0, 0.0)],
        ),
        road(3, &[3, 4], &[(60.0, 0.0), (160.0, 0.0)]),
    ]);
    let (out, _) = fit(&g);
    let model = deck_thickness(&c, bridge_of(&out)).unwrap();
    assert!(model > 0.0, "{model}");
}

#[test]
fn joined_and_grown_bridges_carry_the_metres_of_their_parts() {
    // the fixture of the joined bridge, every metre paved
    let mut g = build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            2,
            Family::Asf1,
            true,
            1,
            &[2, 3],
            &[(100.0, 0.0), (110.0, 0.0)],
        ),
        feature(
            3,
            Family::Asf1,
            true,
            2,
            &[3, 4],
            &[(110.0, 0.0), (120.0, 0.0)],
        ),
        road(4, &[4, 5], &[(120.0, 0.0), (220.0, 0.0)]),
    ]);
    for s in &mut g.stretches {
        s.paved_m = len(s);
    }
    let (out, fits) = fit(&g);
    assert_eq!(fits.len(), 1);
    // the bridge grew to 25 m and took its extra metres from the roads beside it
    for s in &out.stretches {
        assert!(
            near(s.paved_m, len(s), 1e-6),
            "{}: {} of {}",
            s.id,
            s.paved_m,
            len(s)
        );
        assert!(s.unpaved_m.abs() < 1e-9);
    }
}

#[test]
fn a_lead_laid_beyond_a_bend_keeps_the_metres_of_the_road_beside_the_bridge() {
    // the fixture of the two 30 degree bends, every metre paved, on a bridge the plain deck covers exactly: the
    // roads beside the bridge are re-laid on its axis and change length
    let (s30, c30) = 30.0_f64.to_radians().sin_cos();
    let mut g = build_graph(&[
        road(1, &[1, 2], &[(-50.0 * c30, 50.0 * s30), (0.0, 0.0)]),
        feature(
            2,
            Family::Grav,
            true,
            1,
            &[2, 3],
            &[(0.0, 0.0), (19.7, 0.0)],
        ),
        road(3, &[3, 4], &[(19.7, 0.0), (19.7 + 50.0 * c30, 50.0 * s30)]),
    ]);
    for s in &mut g.stretches {
        s.paved_m = len(s);
    }
    let (out, fits) = fit(&g);
    assert!(matches!(fits[0].lead.0, Lead::Laid { .. }));
    for s in &out.stretches {
        let before = g.stretches.iter().find(|o| o.id == s.id).unwrap();
        if before.id.starts_with("2:") {
            continue;
        }
        assert!(
            (len(s) - len(before)).abs() > 1e-3,
            "{}: the lead did not change the length",
            s.id
        );
        assert!(
            near(s.paved_m, len(s), 1e-6),
            "{}: {} of {}",
            s.id,
            s.paved_m,
            len(s)
        );
    }
}

// --- culverts: a low bridge over a small stream ------------------------------------------------------------------

/// A 30 m bridge on ground that falls `rise` metres in a 6 m wide channel at its middle (the bridge's line is level
/// with the ground at its ends), with `water` under it.
fn over_channel(rise: f64, water: Vec<WaterUnder>) -> BridgeSite<'static> {
    let ground: &'static dyn Fn(f64, f64) -> f64 =
        Box::leak(Box::new(move |along: f64, _: f64| {
            if (along - 15.0).abs() <= 3.0 {
                -rise
            } else {
                0.0
            }
        }));
    let mut s = site_line(30.0, Family::Asf1, ROOM, &[], vec![(12.0, 18.0)], ground);
    s.waters = water;
    s
}

/// A water line of `kind` and `width` crossing the middle of a bridge that runs along x.
fn water_at_middle(kind: WaterKind, width: f64) -> WaterUnder {
    WaterUnder {
        kind,
        width,
        station: 15.0,
        at: (15.0, 0.0),
        heading: (0.0, 1.0),
        upper_course: false,
    }
}

/// What the same bridge becomes without the water data: the choice a culvert must differ from.
fn without_water(rise: f64) -> Choice {
    choose(&synthetic_catalog(), &over_channel(rise, Vec::new()))
}

/// `choice` without its reason for not being a culvert, and that reason: a bridge over water that is no culvert is
/// the bridge it would be without the water, and says why it is no culvert.
fn no_culvert(mut choice: Choice) -> (Choice, String) {
    let at = choice
        .fallback
        .iter()
        .position(|f| matches!(f, Fallback::NoCulvert { .. }))
        .unwrap_or_else(|| panic!("no reason for not being a culvert: {:?}", choice.fallback));
    let why = choice.fallback.remove(at).to_string();
    (choice, why)
}

fn culvert_of(
    kind: &BridgeKind,
) -> (
    &Vec<naves_core::bridgekind::CulvertCrossing>,
    &naves_core::catalog::Pipe,
) {
    match kind {
        BridgeKind::Culvert { crossings, pipe } => (crossings, pipe),
        other => panic!("no culvert: {other:?}"),
    }
}

#[test]
fn a_bridge_over_the_upper_course_of_a_river_stays_a_bridge() {
    let main = WaterUnder {
        upper_course: true,
        ..water_at_middle(WaterKind::Stream, 2.0)
    };
    for rise in [0.0, 1.0, 4.0] {
        let site = over_channel(rise, vec![main.clone()]);
        let (choice, why) = no_culvert(choose(&synthetic_catalog(), &site));
        assert!(why.contains("upper course of a river"), "{rise}: {why}");
        assert!(
            !matches!(
                choice.kind,
                BridgeKind::Culvert { .. } | BridgeKind::Fill | BridgeKind::Embankment
            ),
            "{rise}: {:?}",
            choice.kind
        );
    }
    // nor is a short one plain road, as one over a side stream is
    let dip = |along: f64, _: f64| {
        if (along - 1.25).abs() <= 0.75 {
            -0.5
        } else {
            0.0
        }
    };
    let short = |water: WaterUnder| {
        let mut site = site_line(2.5, Family::Asf1, ROOM, &[], vec![(0.5, 2.0)], &dip);
        site.waters = vec![WaterUnder {
            station: 1.25,
            at: (1.25, 0.0),
            ..water
        }];
        choose(&synthetic_catalog(), &site).kind
    };
    assert_eq!(
        short(water_at_middle(WaterKind::Stream, 2.0)),
        BridgeKind::Fill
    );
    let kept = short(main);
    assert!(
        !matches!(
            kept,
            BridgeKind::Culvert { .. } | BridgeKind::Fill | BridgeKind::Embankment
        ),
        "{kept:?}"
    );
}

#[test]
fn a_bridge_over_the_upper_course_takes_no_part_the_water_had_to_come_down_far_for() {
    // every bridge of the catalog hangs 4 m under its deck
    let mut models = synthetic_models();
    for (path, model) in &mut models {
        if path.contains("bridge_") {
            *model = slab_bridge(25.0, 12.0, 8.0, 4.0);
        }
    }
    let catalog = PieceCatalog::from_models(&models).unwrap();
    let kind = |rise: f64, upper_course: bool| {
        // wide enough to be no culvert either way
        let water = WaterUnder {
            upper_course,
            ..water_at_middle(WaterKind::Stream, 3.0)
        };
        choose(&catalog, &over_channel(rise, vec![water])).kind
    };
    let other = kind(1.0, false);
    assert!(matches!(other, BridgeKind::Model { .. }), "{other:?}");
    assert!(matches!(kind(3.0, true), BridgeKind::Model { .. }));
    let low = kind(1.0, true);
    assert!(matches!(low, BridgeKind::Panels { .. }), "{low:?}");
}

#[test]
fn a_low_bridge_over_a_small_stream_is_a_fill_with_a_culvert() {
    let c = synthetic_catalog();
    let choice = choose(
        &c,
        &over_channel(4.0, vec![water_at_middle(WaterKind::Stream, 2.0)]),
    );
    let (crossings, pipe) = culvert_of(&choice.kind);
    assert!(pipe.model.ends_with("misc_concretepipe.p3d"), "{pipe:?}");
    assert_eq!(crossings.len(), 1, "{crossings:?}");
    let x = &crossings[0];
    assert_eq!(x.at, (15.0, 0.0));
    assert_eq!(x.heading, (0.0, 1.0));
    assert!(near(x.ground, -4.0, 1e-9), "{x:?}");
    assert!(near(x.height, 4.0, 1e-9), "{x:?}");
    // the footprint: the road and the fill's slopes on both sides, in whole pipes
    let road = c.pieces(Family::Asf1)[0].width;
    let footprint = road + 2.0 * 4.0 / naves_core::conform::FILL_SLOPE;
    let expected = (footprint / pipe.length).ceil();
    assert!(
        near(f64::from(u32::try_from(x.count).unwrap()), expected, 1e-9),
        "{x:?} {expected}"
    );
    // plain road held to the bridge line, like an embankment
    assert!(choice.on_embankment);
    assert_eq!(choice.length, 0.0);
    assert_eq!(choice.grown, (0.0, 0.0));
    assert_eq!(choice.kind.to_string(), format!("culvert x {}", x.count));
}

#[test]
fn a_ditch_and_a_drain_are_small_streams_too() {
    let c = synthetic_catalog();
    for kind in [WaterKind::Ditch, WaterKind::Drain] {
        let choice = choose(&c, &over_channel(4.0, vec![water_at_middle(kind, 1.0)]));
        assert!(
            matches!(choice.kind, BridgeKind::Culvert { .. }),
            "{kind:?}"
        );
    }
    // a stream of exactly the limit is small
    let choice = choose(
        &c,
        &over_channel(4.0, vec![water_at_middle(WaterKind::Stream, 2.5)]),
    );
    assert!(matches!(choice.kind, BridgeKind::Culvert { .. }));
}

#[test]
fn a_bridge_of_six_metres_and_more_over_a_stream_stays_a_bridge() {
    let c = synthetic_catalog();
    for rise in [6.0, 7.0] {
        let choice = choose(
            &c,
            &over_channel(rise, vec![water_at_middle(WaterKind::Stream, 2.0)]),
        );
        let (choice, why) = no_culvert(choice);
        assert_eq!(choice, without_water(rise), "{rise}");
        assert!(why.starts_with("no culvert: it stands"), "{why}");
        assert!(why.ends_with("a culvert needs less than 6 m"), "{why}");
        assert!(!matches!(choice.kind, BridgeKind::Culvert { .. }));
    }
}

#[test]
fn a_river_or_a_wide_stream_keeps_the_bridge() {
    let c = synthetic_catalog();
    for (kind, width) in [
        (WaterKind::River, 2.0),
        (WaterKind::Canal, 2.0),
        (WaterKind::Stream, 4.0),
        (WaterKind::Ditch, 2.6),
    ] {
        let choice = choose(&c, &over_channel(4.0, vec![water_at_middle(kind, width)]));
        let (choice, why) = no_culvert(choice);
        assert_eq!(choice, without_water(4.0), "{kind:?} {width}");
        assert!(why.contains("is no small stream"), "{why}");
    }
    // one big water among small ones is enough
    let choice = choose(
        &c,
        &over_channel(
            4.0,
            vec![
                water_at_middle(WaterKind::Stream, 2.0),
                water_at_middle(WaterKind::River, 8.0),
            ],
        ),
    );
    assert!(!matches!(choice.kind, BridgeKind::Culvert { .. }));
}

#[test]
fn a_stream_inside_a_water_area_keeps_the_bridge() {
    let mut s = over_channel(4.0, vec![water_at_middle(WaterKind::Stream, 2.0)]);
    s.in_water_area = true;
    let (choice, why) = no_culvert(choose(&synthetic_catalog(), &s));
    assert_eq!(choice, without_water(4.0));
    assert_eq!(why, "no culvert: it stands over a water area");
}

/// The scale and the bottom a crossing of `width` at `height` must get: the pipe as wide as the stream at least and
/// as high as the fill leaves room for (the cover under the line), never larger than the model; its top the cover
/// under the line, but never above where it rests on the ground.
fn expected_pipe(pipe: &naves_core::catalog::Pipe, width: f64, height: f64) -> (f64, f64) {
    use naves_core::bridgekind::COVER_M;
    let d = (height - COVER_M).max(width).min(pipe.diameter);
    let ground = -height;
    (d / pipe.diameter, ground.min(-COVER_M - d))
}

#[test]
fn a_bridge_level_with_the_ground_or_low_over_a_stream_is_a_culvert_with_a_scaled_pipe() {
    let c = synthetic_catalog();
    for rise in [1.0, 2.9] {
        let choice = choose(
            &c,
            &over_channel(rise, vec![water_at_middle(WaterKind::Stream, 2.0)]),
        );
        let (crossings, pipe) = culvert_of(&choice.kind);
        let x = &crossings[0];
        let (scale, bottom) = expected_pipe(pipe, 2.0, rise);
        assert!(near(x.scale, scale, 1e-9), "{rise}: {x:?} {scale}");
        assert!(near(x.bottom, bottom, 1e-9), "{rise}: {x:?} {bottom}");
        assert!(x.scale < 1.0, "{rise}: {x:?}");
        // the pipe is never narrower than the stream
        assert!(near(x.scale * pipe.diameter, 2.0f64.max(rise - 0.5), 1e-9));
    }
    // 1 m: the pipe is as wide as the stream and sunk into the ground, its top 0.5 m above it
    let choice = choose(
        &c,
        &over_channel(1.0, vec![water_at_middle(WaterKind::Stream, 2.0)]),
    );
    let (crossings, pipe) = culvert_of(&choice.kind);
    assert!(near(crossings[0].scale * pipe.diameter, 2.0, 1e-9));
    assert!(near(crossings[0].bottom, -2.5, 1e-9), "{:?}", crossings[0]);
}

#[test]
fn a_pipe_that_would_lie_buried_is_not_placed_but_the_fill_stays() {
    let c = synthetic_catalog();
    // level with the ground, or the line under the terrain: the pipe's top would lie under the ground
    for rise in [0.0, 0.5, -1.0] {
        let choice = choose(
            &c,
            &over_channel(rise, vec![water_at_middle(WaterKind::Stream, 2.0)]),
        );
        let (crossings, _) = culvert_of(&choice.kind);
        assert!(crossings.is_empty(), "{rise}: {crossings:?}");
        assert!(choice.on_embankment, "{rise}");
    }
    // 3 m above the stream the pipe shows
    let choice = choose(
        &c,
        &over_channel(3.0, vec![water_at_middle(WaterKind::Stream, 2.0)]),
    );
    assert_eq!(culvert_of(&choice.kind).0.len(), 1);
}

#[test]
fn a_high_fill_keeps_the_full_pipe_on_the_stream_bed() {
    let c = synthetic_catalog();
    let choice = choose(
        &c,
        &over_channel(4.0, vec![water_at_middle(WaterKind::Stream, 2.0)]),
    );
    let (crossings, _) = culvert_of(&choice.kind);
    let x = &crossings[0];
    assert!(near(x.scale, 1.0, 1e-9), "{x:?}");
    assert!(near(x.bottom, x.ground, 1e-9), "{x:?}");
}

#[test]
fn a_narrow_ditch_level_with_the_ground_gets_a_pipe_as_wide_as_the_ditch() {
    let c = synthetic_catalog();
    let choice = choose(
        &c,
        &over_channel(1.0, vec![water_at_middle(WaterKind::Ditch, 1.5)]),
    );
    let (crossings, pipe) = culvert_of(&choice.kind);
    assert!(near(crossings[0].scale * pipe.diameter, 1.5, 1e-9));
    assert!(near(crossings[0].bottom, -2.0, 1e-9), "{:?}", crossings[0]);
}

#[test]
fn the_count_follows_the_scaled_pipe_length() {
    let c = synthetic_catalog();
    let choice = choose(
        &c,
        &over_channel(1.0, vec![water_at_middle(WaterKind::Stream, 2.0)]),
    );
    let (crossings, pipe) = culvert_of(&choice.kind);
    let x = &crossings[0];
    let road = c.pieces(Family::Asf1)[0].width;
    let footprint = road + 2.0 / naves_core::conform::FILL_SLOPE;
    let expected = (footprint / (pipe.length * x.scale)).ceil();
    assert!(
        near(f64::from(u32::try_from(x.count).unwrap()), expected, 1e-9),
        "{x:?} {expected}"
    );
}

#[test]
fn without_a_pipe_in_the_catalog_the_bridge_stays() {
    let mut models = synthetic_models();
    models.retain(|path, _| !path.contains("concretepipe"));
    let c = PieceCatalog::from_models(&models).unwrap();
    assert!(c.pipe().is_none());
    let s = over_channel(4.0, vec![water_at_middle(WaterKind::Stream, 2.0)]);
    let choice = choose(&c, &s);
    assert!(
        !matches!(choice.kind, BridgeKind::Culvert { .. }),
        "{choice:?}"
    );
}

#[test]
fn a_road_below_or_a_deep_gap_beside_the_stream_keeps_the_bridge() {
    let c = synthetic_catalog();
    // a road below
    let mut s = over_channel(4.0, vec![water_at_middle(WaterKind::Stream, 2.0)]);
    s.below = vec![Below {
        station: 5.0,
        angle: 1.5,
        family: Family::Asf1,
        at: (5.0, 0.0),
        lower: "road".to_string(),
    }];
    assert!(!matches!(choose(&c, &s).kind, BridgeKind::Culvert { .. }));
    // a deep gap away from the stream's own crossing
    let ground: &'static dyn Fn(f64, f64) -> f64 = Box::leak(Box::new(|along: f64, _: f64| {
        if (along - 15.0).abs() <= 3.0 {
            -4.0
        } else if (along - 5.0).abs() <= 2.0 {
            -(LEVEL_MAX_M + 2.0)
        } else {
            0.0
        }
    }));
    let mut s = site_line(30.0, Family::Asf1, ROOM, &[], vec![(12.0, 18.0)], ground);
    s.waters = vec![water_at_middle(WaterKind::Stream, 2.0)];
    assert!(!deep_gaps(&s).is_empty());
    assert!(!matches!(choose(&c, &s).kind, BridgeKind::Culvert { .. }));
}

#[test]
fn two_small_streams_under_one_bridge_get_a_culvert_each() {
    let c = synthetic_catalog();
    let mut second = water_at_middle(WaterKind::Ditch, 1.0);
    second.station = 15.0;
    second.at = (15.0, 0.0);
    let choice = choose(
        &c,
        &over_channel(4.0, vec![water_at_middle(WaterKind::Stream, 2.0), second]),
    );
    let (crossings, _) = culvert_of(&choice.kind);
    assert_eq!(crossings.len(), 2);
}

#[test]
fn a_joined_bridge_is_made_of_the_ways_of_all_its_parts() {
    // two bridge ways of different surfaces are two stretches until the fit joins them
    let g = build_graph(&[
        road(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)]),
        feature(
            2,
            Family::Asf3,
            true,
            1,
            &[2, 3],
            &[(100.0, 0.0), (110.0, 0.0)],
        ),
        feature(
            5,
            Family::Asf2,
            true,
            1,
            &[3, 4],
            &[(110.0, 0.0), (120.0, 0.0)],
        ),
        road(3, &[4, 5], &[(120.0, 0.0), (220.0, 0.0)]),
    ]);
    assert_eq!(g.stretches.iter().filter(|s| s.bridge).count(), 2);
    let choice = |s: &BridgeSite| Choice {
        kind: BridgeKind::Model {
            model: "x".to_string(),
            count: 1,
        },
        length: 20.0,
        grown: (s.room.0.min(0.0), 0.0),
        fallback: Vec::new(),
        lead_radius: 15.0,
        slid: 0.0,
        below: Vec::new(),
        on_embankment: false,
    };
    let (out, _) = fit_bridges(&g, &choice, &|_| 0.0);
    assert_eq!(bridge_of(&out).ways, vec![2, 5]);
}
