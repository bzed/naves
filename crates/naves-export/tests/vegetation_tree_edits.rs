// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The heights and leans of the plants after the user's edits of trees.

#![expect(
    clippy::unwrap_used,
    reason = "test helper code; failing loudly is the point"
)]

use naves_core::heightmap::Heightmap;
use naves_core::objects::{ObjectId, Override, PinnedEdit, PlacedObject};
use naves_core::vegetation::VegetationReport;
use naves_core::vegetation::tags::{Kind, SHIPPED_TAGS, read_tags};
use naves_export::plant_library::LIBRARY;
use naves_export::vegetation_stage::{
    Feet, SINK_PER_SLOPE_M, Tilt, VegetationBuilt, apply_tree_edits_to, follow_slope,
};

fn ramp() -> Heightmap {
    let size = 250_u32;
    let h = (0..size * size)
        .map(|i| f32::from(u16::try_from(i % size).unwrap()) * 0.5)
        .collect();
    Heightmap {
        size,
        cell_m: 4.0,
        h,
    }
}

fn id(slot: u32) -> ObjectId {
    ObjectId {
        preset: "veg".to_owned(),
        feature: "f:0:0".to_owned(),
        slot,
    }
}

fn plant(slot: u32, model: &str, x: f64) -> PlacedObject {
    PlacedObject {
        id: Some(id(slot)),
        model: model.to_owned(),
        x,
        y: 100.0,
        yaw: 0.0,
        scale: 1.0,
    }
}

fn edit(slot: u32, model: &str, x: f64, what: Override) -> PinnedEdit {
    PinnedEdit {
        id: id(slot),
        generated_model: model.to_owned(),
        generated_at: (x, 100.0),
        generated_yaw: 0.0,
        edit: what,
    }
}

fn terrain(hm: &Heightmap, x: f64) -> f32 {
    let g = hm.sample(x, 100.0);
    let slope = f64::from(g.dz_dx.hypot(g.dz_dy));
    #[expect(clippy::cast_possible_truncation, reason = "a height")]
    let h = (hm.sample_game(x, 100.0) - slope * SINK_PER_SLOPE_M) as f32;
    h
}

#[test]
fn each_origin_gets_its_height_and_lean() {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    let name = |kind| {
        tags.iter()
            .find(|(_, t)| t.kind == kind)
            .map(|(m, _)| m.clone())
            .unwrap()
    };
    let (bush, tree) = (name(Kind::Bush), name(Kind::Tree));
    let hm = ramp();
    let lean = Tilt {
        angle: 0.2,
        azimuth: 1.0,
    };
    let stale = |x: f64| terrain(&hm, x) + 7.0;
    let mut built = VegetationBuilt {
        feet: Feet::default(),
        objects: vec![
            plant(1, &tree, 100.0),
            plant(2, &bush, 200.0),
            plant(3, &bush, 300.0),
            plant(4, &bush, 400.0),
        ],
        heights: vec![stale(100.0), stale(200.0), stale(300.0), stale(400.0)],
        tilts: vec![lean; 4],
        orphans: Vec::new(),
        applied: Vec::new(),
        report: VegetationReport::default(),
        violations: Vec::new(),
        warnings: Vec::new(),
    };
    let edits = [
        edit(
            1,
            &tree,
            100.0,
            Override::Moved {
                x: 150.0,
                y: 100.0,
                yaw: 0.0,
            },
        ),
        edit(
            2,
            &bush,
            200.0,
            Override::Replaced {
                model: tree.clone(),
            },
        ),
        edit(
            3,
            &bush,
            300.0,
            Override::Replaced {
                model: bush.clone(),
            },
        ),
        // no tree of this id or near: an orphan
        edit(
            9,
            &tree,
            600.0,
            Override::Moved {
                x: 500.0,
                y: 100.0,
                yaw: 0.0,
            },
        ),
    ];
    apply_tree_edits_to(&mut built, &edits, &tags, &hm, &|_| 0.0);
    assert_eq!(built.objects.len(), 5);
    assert_eq!(built.heights.len(), 5);
    assert_eq!(built.tilts.len(), 5);
    assert_eq!(built.orphans.len(), 1);
    assert_eq!(built.applied, vec![id(1), id(2), id(3)]);
    // moved: the terrain of the new place, the lean kept
    assert!((built.heights[0] - terrain(&hm, 150.0)).abs() < 1e-4);
    assert_eq!(built.tilts[0], lean);
    // replaced by a tree: the terrain of its place (not the old plant's height), upright
    assert!((built.heights[1] - terrain(&hm, 200.0)).abs() < 1e-4);
    assert_eq!(built.tilts[1], Tilt::default());
    // replaced by a bush: keeps its lean
    assert_eq!(built.tilts[2], lean);
    // untouched
    assert_eq!(built.tilts[3], lean);
    // the orphan: the terrain, upright
    assert!((built.heights[4] - terrain(&hm, 500.0)).abs() < 1e-4);
    assert_eq!(built.tilts[4], Tilt::default());
}

const BELT_PINE: &str = "dz\\plants\\tree\\t_pinussylvestris_1f.p3d";
const BELT_SINK_M: f64 = 2.0;

/// The sink of the belt's small pines in these tests: what the stage's `belt_pine_sink_for` says for a belt.
fn belt_sink(o: &PlacedObject) -> f64 {
    if o.model.to_lowercase().contains("t_pinussylvestris_1") {
        BELT_SINK_M
    } else {
        0.0
    }
}

/// One sunk belt pine at x = 100 (standing `BELT_SINK_M` below the terrain) with the edit on it.
fn sunk_pine_with(
    edit_of: Override,
    tags: &std::collections::BTreeMap<String, naves_core::vegetation::tags::TreeTags>,
    hm: &Heightmap,
) -> VegetationBuilt {
    #[expect(clippy::cast_possible_truncation, reason = "a height")]
    let sunk = terrain(hm, 100.0) - BELT_SINK_M as f32;
    let mut built = VegetationBuilt {
        feet: Feet::default(),
        objects: vec![plant(1, BELT_PINE, 100.0)],
        heights: vec![sunk],
        tilts: vec![Tilt::default()],
        orphans: Vec::new(),
        applied: Vec::new(),
        report: VegetationReport::default(),
        violations: Vec::new(),
        warnings: Vec::new(),
    };
    apply_tree_edits_to(
        &mut built,
        &[edit(1, BELT_PINE, 100.0, edit_of)],
        tags,
        hm,
        &belt_sink,
    );
    built
}

#[test]
fn a_sunk_belt_pine_replaced_by_a_bush_is_not_sunk() {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    let bush = tags
        .iter()
        .find(|(_, t)| t.kind == Kind::Bush)
        .map(|(m, _)| m.clone())
        .unwrap();
    let hm = ramp();
    let built = sunk_pine_with(Override::Replaced { model: bush }, &tags, &hm);
    assert_eq!(built.heights.len(), 1);
    assert!((built.heights[0] - terrain(&hm, 100.0)).abs() < 1e-4);
}

#[test]
fn a_sunk_belt_pine_replaced_by_another_belt_pine_stays_sunk() {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    let hm = ramp();
    let built = sunk_pine_with(
        Override::Replaced {
            model: BELT_PINE.replace("_1f", "_1s"),
        },
        &tags,
        &hm,
    );
    #[expect(clippy::cast_possible_truncation, reason = "a height")]
    let want = terrain(&hm, 100.0) - BELT_SINK_M as f32;
    assert!((built.heights[0] - want).abs() < 1e-4);
}

#[test]
fn a_moved_belt_pine_keeps_the_belt_sink() {
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    let hm = ramp();
    let built = sunk_pine_with(
        Override::Moved {
            x: 150.0,
            y: 100.0,
            yaw: 0.0,
        },
        &tags,
        &hm,
    );
    #[expect(clippy::cast_possible_truncation, reason = "a height")]
    let want = terrain(&hm, 150.0) - BELT_SINK_M as f32;
    assert!((built.heights[0] - want).abs() < 1e-4);
}

/// Level up to x = 400, then rising towards the east as [`ramp`] does.
fn level_then_ramp() -> Heightmap {
    let mut hm = ramp();
    for (i, h) in hm.h.iter_mut().enumerate() {
        let col = u16::try_from(i % 250).unwrap();
        *h = f32::from(col.saturating_sub(100)) * 0.5;
    }
    hm
}

/// The lean that the flat plant gets on [`ramp`]: down the hill, towards the west.
fn downhill() -> Tilt {
    Tilt {
        angle: 0.125_f64.atan(),
        azimuth: 1.5 * std::f64::consts::PI,
    }
}

fn assert_tilt(got: Tilt, want: Tilt) {
    assert!(
        (got.angle - want.angle).abs() < 1e-4 && (got.azimuth - want.azimuth).abs() < 1e-4,
        "{got:?}, not {want:?}"
    );
}

/// The only plant of `built` stands on the ground, not sunk.
fn assert_on_the_ground(built: &VegetationBuilt, hm: &Heightmap) {
    let o = built.objects.first().unwrap();
    let ground = hm.sample_game(o.x, o.y);
    assert!((ground - f64::from(*built.heights.first().unwrap())).abs() < 1e-3);
}

/// One plant at x = 100 with `tilt`, the edit on it, and then the slope followed.
fn edited_and_followed(model: &str, tilt: Tilt, what: Override, hm: &Heightmap) -> VegetationBuilt {
    let mut built = VegetationBuilt {
        objects: vec![plant(1, model, 100.0)],
        heights: vec![terrain(hm, 100.0)],
        tilts: vec![tilt],
        feet: Feet::default(),
        orphans: Vec::new(),
        applied: Vec::new(),
        report: VegetationReport::default(),
        violations: Vec::new(),
        warnings: Vec::new(),
    };
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    apply_tree_edits_to(
        &mut built,
        &[edit(1, model, 100.0, what)],
        &tags,
        hm,
        &|_| 0.0,
    );
    follow_slope(&mut built, hm);
    built
}

fn game_bush() -> String {
    read_tags(SHIPPED_TAGS)
        .unwrap()
        .iter()
        .find(|(_, t)| t.kind == Kind::Bush)
        .map(|(m, _)| m.clone())
        .unwrap()
}

#[test]
fn a_moved_mugo_takes_the_slope_of_its_new_place() {
    let hm = level_then_ramp();
    let to_the_ramp = Override::Moved {
        x: 600.0,
        y: 100.0,
        yaw: 0.0,
    };
    let built = edited_and_followed(
        LIBRARY.first().unwrap().path,
        Tilt::default(),
        to_the_ramp,
        &hm,
    );
    assert_tilt(*built.tilts.first().unwrap(), downhill());
    assert_on_the_ground(&built, &hm);
}

#[test]
fn a_mugo_that_replaces_a_bush_follows_the_slope() {
    let hm = ramp();
    let replaced = Override::Replaced {
        model: LIBRARY.first().unwrap().path.to_owned(),
    };
    let built = edited_and_followed(&game_bush(), Tilt::default(), replaced, &hm);
    assert_tilt(*built.tilts.first().unwrap(), downhill());
    assert_on_the_ground(&built, &hm);
}

#[test]
fn a_bush_that_replaces_a_mugo_does_not() {
    let hm = ramp();
    let random = Tilt {
        angle: 0.1,
        azimuth: 2.0,
    };
    let replaced = Override::Replaced { model: game_bush() };
    let built = edited_and_followed(LIBRARY.first().unwrap().path, random, replaced, &hm);
    assert_eq!(*built.tilts.first().unwrap(), random);
    assert!((*built.heights.first().unwrap() - terrain(&hm, 100.0)).abs() < 1e-4);
}

#[test]
fn an_orphaned_mugo_follows_the_slope() {
    let hm = ramp();
    let moved = Override::Moved {
        x: 500.0,
        y: 100.0,
        yaw: 0.0,
    };
    let mut built = VegetationBuilt {
        objects: Vec::new(),
        heights: Vec::new(),
        tilts: Vec::new(),
        feet: Feet::default(),
        orphans: Vec::new(),
        applied: Vec::new(),
        report: VegetationReport::default(),
        violations: Vec::new(),
        warnings: Vec::new(),
    };
    let tags = read_tags(SHIPPED_TAGS).unwrap();
    let edits = [edit(9, LIBRARY.first().unwrap().path, 600.0, moved)];
    apply_tree_edits_to(&mut built, &edits, &tags, &hm, &|_| 0.0);
    follow_slope(&mut built, &hm);
    assert_eq!(built.orphans.len(), 1);
    assert_eq!(built.objects.len(), 1);
    assert_tilt(*built.tilts.first().unwrap(), downhill());
    assert_on_the_ground(&built, &hm);
}
