// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What of the water can be seen on what was built (`naves_core::water::wet`): water on roads and lots, and rivers and
//! streams the ground covers.

mod waterfix;

use std::collections::BTreeMap;

use naves_core::corridor::{Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::lot::{Form, LotSurface, Surface};
use naves_core::profile::RoadStrip;
use naves_core::water::beds::carve;
use naves_core::water::network::FlowNetwork;
use naves_core::water::pieces::{lake_planes, surface_objects};
use naves_core::water::wet::{Sheets, WET_LOT_MIN_M2, WaterSheet, hidden_runs, wet_lots, wet_runs};
use waterfix::{grid, lake_of, lakes_net, levels_of, one_reach, rectangle, water_catalog};

/// A road of 6 m at the height `z` along `points`.
fn road(points: &[Pt], z: f64) -> RoadStrip {
    RoadStrip {
        slots: vec![0; points.len().saturating_sub(1)],
        joints: points.iter().map(|&(x, y)| (x, y, z)).collect(),
        bridge: Vec::new(),
        junction: Vec::new(),
        side_slope: Vec::new(),
        half_width: 3.0,
        rank: 5,
    }
}

/// A level sheet of water around `centre`, along the x axis.
fn sheet(water: &str, centre: Pt, half: Pt, surface_m: f64) -> WaterSheet {
    WaterSheet {
        water: water.to_string(),
        centre,
        along: (1.0, 0.0),
        half_length_m: half.0,
        half_width_m: half.1,
        surface_m,
        slope: 0.0,
        bank: 0.0,
    }
}

/// The water of `net` over `base` as a build lays it, with the ground its beds are dug into.
fn built(base: &Heightmap, net: &FlowNetwork) -> (Heightmap, Vec<WaterSheet>) {
    let levels = levels_of(net, base);
    let planes = lake_planes(base, net, &levels, &water_catalog());
    let (carved, _) = carve(base, net, &levels, &BTreeMap::new(), 3.0, &planes);
    let surfaces = surface_objects(
        &carved.heightmap,
        net,
        &levels,
        &planes,
        &water_catalog(),
        7,
        &BTreeMap::new(),
    );
    (carved.heightmap, surfaces.sheets)
}

/// The stretches of `strips` under `sheets` on `ground`, with no ford.
fn wet(
    strips: &[RoadStrip],
    sheets: &[WaterSheet],
    ground: &Heightmap,
) -> Vec<naves_core::water::wet::WetRun> {
    wet_runs(
        strips,
        &Sheets::of(sheets),
        &|p| ground.sample_game(p.0, p.1),
        &|_| 0.0,
    )
}

#[test]
fn a_dry_road_beside_a_stream_is_no_road_in_water() {
    let base = grid(4.0, 400.0, |_, _| 100.0);
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        2.0,
        vec![(20.0, 200.0), (380.0, 200.0)],
    );
    let (ground, sheets) = built(&base, &net);
    assert!(!sheets.is_empty(), "no water sheet laid");
    let beside = road(&[(20.0, 214.0), (380.0, 214.0)], 100.0);
    assert_eq!(wet(&[beside], &sheets, &ground), []);
    // one that runs in the bed is
    let within = road(&[(100.0, 200.0), (300.0, 200.0)], 100.0);
    let found = wet(&[within], &sheets, &ground);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].water, "1#0");
    assert!((found[0].length_m - 200.0).abs() < 1.0, "{found:?}");
}

#[test]
fn the_plane_of_a_pond_over_a_road_is_a_road_in_water() {
    // the road goes through the pond a metre down, under its water; where the bed is dug from under it, it is carried over
    // the ground and wet because the water stands over the road itself
    let base = grid(4.0, 400.0, |_, _| 100.0);
    let lake = lake_of("osm/way/9", rectangle((200.0, 200.0), 40.0, 40.0, 0.0));
    let (ground, sheets) = built(&base, &lakes_net(vec![lake]));
    let across = road(&[(100.0, 204.0), (300.0, 204.0)], 99.0);
    let found = wet(&[across], &sheets, &ground);
    assert_eq!(found.len(), 1, "one stretch, one finding: {found:?}");
    assert_eq!(found[0].water, "osm/way/9");
    assert!((30.0..44.0).contains(&found[0].length_m), "{found:?}");
    assert!(found[0].depth_m > 0.5, "{found:?}");
}

#[test]
fn only_water_of_some_depth_on_the_carriageway_counts() {
    let ground = grid(4.0, 100.0, |_, _| 10.0);
    let line = road(&[(0.0, 50.0), (100.0, 50.0)], 10.0);
    let on = |half: Pt, y: f64, surface: f64| {
        wet(
            std::slice::from_ref(&line),
            &[sheet("w", (50.0, y), half, surface)],
            &ground,
        )
    };
    // 4 cm is the noise of the sheet, 10 cm is water
    assert_eq!(on((10.0, 5.0), 50.0, 10.04), []);
    let found = on((10.0, 5.0), 50.0, 10.1);
    assert_eq!(found.len(), 1);
    assert!((found[0].length_m - 20.0).abs() < 1e-6, "{found:?}");
    assert!((found[0].depth_m - 0.1).abs() < 1e-6, "{found:?}");
    // a strip of 30 cm along the edge of the carriageway is the shoulder's, until it is deep
    assert_eq!(on((10.0, 1.0), 53.7, 10.25), []);
    assert_eq!(on((10.0, 1.0), 53.7, 10.35).len(), 1);
    assert_eq!(on((10.0, 1.0), 54.1, 12.0), []);
    assert_eq!(on((10.0, 1.0), 53.0, 12.0).len(), 1);
    // a road carried over the ground, as its last piece before a bridge is, is wet only where the water reaches it
    let carried = road(&[(0.0, 50.0), (100.0, 50.0)], 13.0);
    let under = |surface: f64| {
        wet(
            std::slice::from_ref(&carried),
            &[sheet("w", (50.0, 50.0), (10.0, 5.0), surface)],
            &ground,
        )
        .len()
    };
    assert_eq!((under(12.0), under(13.5)), (0, 1));
    // a bridge lies on no ground
    let mut bridge = line.clone();
    bridge.bridge = vec![true];
    assert_eq!(
        wet(
            &[bridge],
            &[sheet("w", (50.0, 50.0), (10.0, 5.0), 12.0)],
            &ground
        ),
        []
    );
    // the depth a ford is given is on purpose
    let sheets = [sheet("w", (50.0, 50.0), (10.0, 5.0), 10.5)];
    let ford = |deep: f64| {
        wet_runs(
            std::slice::from_ref(&line),
            &Sheets::of(&sheets),
            &|_| 10.0,
            &|_| deep,
        )
        .len()
    };
    assert_eq!((ford(0.75), ford(0.4)), (0, 1));
}

#[test]
fn a_lot_is_told_once_with_the_ground_that_lies_under_water() {
    let square = |x: f64| {
        let ring = vec![
            (x, 0.0),
            (x + 20.0, 0.0),
            (x + 20.0, 20.0),
            (x, 20.0),
            (x, 0.0),
        ];
        LotSurface {
            group: 0,
            members: vec![format!("lot{x}")],
            polygons: vec![(ring, Vec::new())],
            surface: Surface {
                at: (0.0, 0.0),
                coeffs: [10.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                form: Form::Plane,
                lambda: 1.0,
            },
        }
    };
    let lots = [square(0.0), square(50.0)];
    // 5 by 10 m of the first lot, and a corner of a metre of the second
    let sheets = [
        sheet("a", (0.0, 10.0), (5.0, 5.0), 10.5),
        sheet("b", (50.0, 0.0), (1.0, 1.0), 11.0),
    ];
    let found = wet_lots(&lots, &Sheets::of(&sheets), &|_| 10.0);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].surface, found[0].water.as_str()), (0, "a"));
    assert!((found[0].area_m2 - 50.0).abs() < 1e-6, "{found:?}");
    const { assert!(WET_LOT_MIN_M2 > 1.0) };
}

#[test]
fn a_stream_the_ground_covers_shows_no_water() {
    let base = grid(4.0, 400.0, |_, _| 100.0);
    let net = one_reach(
        "1#0",
        WaterClass::Stream,
        2.0,
        vec![(20.0, 200.0), (380.0, 200.0)],
    );
    let (ground, sheets) = built(&base, &net);
    // but for the first and last metres, where a stream runs out
    let hidden = |ground: &Heightmap| {
        let mut runs = hidden_runs(&net, &BTreeMap::new(), &Sheets::of(&sheets), 400.0, &|p| {
            ground.sample_game(p.0, p.1)
        });
        runs.retain(|run| (30.0..370.0).contains(&run.x) || run.length_m > 8.0);
        runs
    };
    assert_eq!(hidden(&ground), []);
    // the bed filled again over 60 m of it
    let mut filled = ground.clone();
    for (index, height) in filled.h.iter_mut().enumerate() {
        let x = f64::from(u32::try_from(index).unwrap() % filled.size) * 4.0;
        if (150.0..=210.0).contains(&x) {
            *height = 100.0;
        }
    }
    let found = hidden(&filled);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(!found[0].river);
    assert!((50.0..70.0).contains(&found[0].length_m), "{found:?}");
    assert!((found[0].x - 180.0).abs() < 6.0, "{found:?}");
}
