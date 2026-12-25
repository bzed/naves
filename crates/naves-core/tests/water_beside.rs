// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Roads, tracks and lots beside and in the water keep the ground they stand on (`naves_core::water::beds::carve_beside`).

mod waterfix;

use std::collections::BTreeMap;

use naves_core::conform::{AreaPatch, conform_held, footprint};
use naves_core::corridor::{Pt, WaterClass};
use naves_core::heightmap::Heightmap;
use naves_core::lot::{Form, LotSurface, Surface};
use naves_core::profile::RoadStrip;
use naves_core::water::beds::{Carved, carve_beside};
use naves_core::water::network::FlowNetwork;
use naves_core::water::pieces::lake_planes;
use waterfix::{grid, lake_of, lakes_net, levels_of, one_reach, rectangle, water_catalog};

const CELL_M: f64 = 4.0;

/// A road of 6 m at 100 m along `points`, its segment `bridge` a bridge.
fn road(points: &[Pt], bridge: Option<usize>) -> RoadStrip {
    let segments = points.len().saturating_sub(1);
    RoadStrip {
        slots: vec![0; segments],
        joints: points.iter().map(|&(x, y)| (x, y, 100.0)).collect(),
        bridge: (0..segments).map(|i| Some(i) == bridge).collect(),
        junction: Vec::new(),
        side_slope: Vec::new(),
        half_width: 3.0,
        rank: 5,
    }
}

/// The beds of `net` dug into `base`, beside the ground `kept`.
fn dug(base: &Heightmap, net: &FlowNetwork, kept: &[bool]) -> Carved {
    let levels = levels_of(net, base);
    let planes = lake_planes(base, net, &levels, &water_catalog());
    carve_beside(base, net, &levels, &BTreeMap::new(), 3.0, &planes, kept).0
}

/// The finished ground: `strip` shaped into what the water dug, with the ground the water holds.
#[expect(clippy::unwrap_used, reason = "a test helper")]
fn shaped(carved: &Carved, strip: &RoadStrip) -> Heightmap {
    conform_held(
        &carved.heightmap,
        std::slice::from_ref(strip),
        &[],
        &[],
        &[],
        &[],
        &carved.held,
    )
    .unwrap()
    .heightmap
}

fn at(map: &Heightmap, x: f64, y: f64) -> f64 {
    map.sample_game(x, y)
}

#[test]
fn a_road_close_beside_a_stream_stays_flat_across() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let net = one_reach(
        "w",
        WaterClass::Stream,
        4.0,
        vec![(20.0, 198.0), (380.0, 198.0)],
    );
    let strip = road(&[(20.0, 204.0), (380.0, 204.0)], None);
    let cross_fall = |map: &Heightmap| (at(map, 201.0, 207.0) - at(map, 201.0, 201.0)).abs();

    let without = shaped(&dug(&base, &net, &[]), &strip);
    assert!(
        cross_fall(&without) > 0.3,
        "the case shows nothing: {}",
        cross_fall(&without)
    );

    let kept = footprint(&base, std::slice::from_ref(&strip), &[], CELL_M);
    let carved = dug(&base, &net, &kept);
    assert!(
        carved
            .held
            .iter()
            .zip(&kept)
            .all(|(held, kept)| !(*held && *kept)),
        "the water holds ground of the road"
    );
    let with = shaped(&carved, &strip);
    assert!(cross_fall(&with) < 0.01, "{}", cross_fall(&with));
    // the side away from the road is dug as before
    let far = at(&with, 200.0, 196.0);
    assert!(
        (far - at(&without, 200.0, 196.0)).abs() < 1e-3 && far < 99.6,
        "{far}"
    );
}

#[test]
fn a_bed_goes_through_under_a_bridge() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let net = one_reach(
        "w",
        WaterClass::River,
        12.0,
        vec![(200.0, 20.0), (200.0, 380.0)],
    );
    let over = [
        (100.0, 200.0),
        (170.0, 200.0),
        (230.0, 200.0),
        (300.0, 200.0),
    ];
    let kept_by = |strip: RoadStrip| footprint(&base, &[strip], &[], CELL_M);
    let open = dug(&base, &net, &[]);
    let bridged = dug(&base, &net, &kept_by(road(&over, Some(1))));
    let filled = dug(&base, &net, &kept_by(road(&over, None)));
    let depth = |carved: &Carved| 100.0 - at(&carved.heightmap, 200.0, 200.0);
    assert!(depth(&open) > 1.5, "{}", depth(&open));
    assert!((depth(&bridged) - depth(&open)).abs() < 1e-3);
    assert!(depth(&filled).abs() < 1e-3, "{}", depth(&filled));
}

#[test]
fn a_road_and_a_lot_in_a_lake_keep_their_ground() {
    let base = grid(CELL_M, 400.0, |_, _| 100.0);
    let net = lakes_net(vec![lake_of(
        "pond",
        rectangle((200.0, 200.0), 200.0, 100.0, 0.0),
    )]);
    let strip = road(&[(200.0, 20.0), (200.0, 380.0)], None);
    let lot = AreaPatch {
        surface: LotSurface {
            group: 0,
            members: vec!["lot".to_string()],
            polygons: vec![(
                waterfix::closed(rectangle((260.0, 200.0), 24.0, 24.0, 0.0)),
                Vec::new(),
            )],
            surface: Surface {
                at: (0.0, 0.0),
                coeffs: [100.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                form: Form::Plane,
                lambda: 1.0,
            },
        },
        rank: 0,
    };
    let kept = footprint(&base, &[strip], &[lot], CELL_M);
    let carved = dug(&base, &net, &kept);
    for (x, y) in [
        (200.0, 200.0),
        (204.0, 180.0),
        (260.0, 200.0),
        (272.0, 188.0),
    ] {
        let ground = at(&carved.heightmap, x, y);
        assert!((ground - 100.0).abs() < 1e-3, "({x}, {y}): {ground}");
    }
    let between = at(&carved.heightmap, 230.0, 200.0);
    assert!(between < 98.0, "the lake is dug beside them: {between}");
}

#[test]
fn the_footprint_of_a_lot_holds_the_cell_beside_it() {
    // a lot of 24 by 24 m whose edge lies 2 m off the vertices: the cells it reaches into are flat only with the vertices
    // beside it
    let base = grid(CELL_M, 200.0, |_, _| 100.0);
    let lot = AreaPatch {
        surface: LotSurface {
            group: 0,
            members: vec!["lot".to_string()],
            polygons: vec![(
                waterfix::closed(rectangle((100.0, 100.0), 20.0, 20.0, 0.0)),
                Vec::new(),
            )],
            surface: Surface {
                at: (0.0, 0.0),
                coeffs: [100.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                form: Form::Plane,
                lambda: 1.0,
            },
        },
        rank: 0,
    };
    let kept = footprint(&base, &[], &[lot], CELL_M);
    let holds = |x: usize, y: usize| kept[y / 4 * 51 + x / 4];
    assert!(holds(100, 100) && holds(92, 108));
    assert!(holds(88, 100) && holds(112, 100) && holds(100, 88) && holds(100, 112));
    assert!(!holds(84, 100) && !holds(116, 100));
}
