// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mapped hunting stands and feeding places and the free places of the forest objects, on synthetic maps.

#![expect(
    clippy::cast_possible_truncation,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test helper code; failing loudly is the point and the numbers are tiny"
)]

use std::collections::BTreeMap;

use naves_core::fill::Form;
use naves_core::forestry::mapped::{LeftOut, mapped};
use naves_core::forestry::models::{FOREST_MODELS, ForestModel, ObjectKind};
use naves_core::forestry::random::{Placed, TILE_M, stands};
use naves_core::forestry::space::{Space, kept_free};
use naves_core::forestry::{ForestObject, ForestryInput};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::ObjectId;
use naves_core::project::Project;
use naves_core::surface::{SurfaceClass, SurfaceGrid};
use naves_core::surround::{Earthwork, ExclusionMask, KeepKind, KeptShape, Outline, Surroundings};
use naves_core::validate::Rule;
use naves_core::vegetation::bands::Band;
use naves_core::vegetation::forest::Forest;
use naves_formats::osm::{Node, OsmData, Way};

const CELLS: u32 = 256;
const CELL: f64 = 2.0;
const MAP: f64 = 512.0;
const MID: (f64, f64) = (256.0, 256.0);

fn project() -> Project {
    let mut p = Project::new("f", 47.55, 12.975, MAP);
    p.scale.horizontal = 1.0;
    p
}

fn flat() -> Heightmap {
    plane(0.0)
}

/// Ground that rises to the east at `deg` degrees.
fn plane(deg: f64) -> Heightmap {
    let rise = deg.to_radians().tan();
    Heightmap {
        size: CELLS,
        cell_m: CELL as f32,
        h: (0..CELLS)
            .flat_map(|_| (0..CELLS).map(move |col| (100.0 + f64::from(col) * CELL * rise) as f32))
            .collect(),
    }
}

struct World {
    cells: u32,
    cell: f64,
    /// Cells that are bare water on the ground.
    water_bed: fn(f64, f64) -> bool,
    project: Project,
    osm: OsmData,
    forest: Forest,
    surroundings: Surroundings,
    heightmap: Heightmap,
    /// The terrain before the build moved it.
    base: Heightmap,
    next_id: i64,
    bands: Vec<Band>,
}

impl World {
    /// Flat ground that is forest everywhere.
    fn new() -> World {
        World {
            cells: CELLS,
            cell: CELL,
            water_bed: |_, _| false,
            project: project(),
            osm: OsmData::default(),
            forest: Forest::from_fn(CELLS, CELL, |_, _| true),
            surroundings: Surroundings::default(),
            heightmap: flat(),
            base: flat(),
            next_id: 1,
            bands: Vec::new(),
        }
    }

    /// Flat forest of 2048 m.
    fn big() -> World {
        let mut w = World::new();
        w.cells = 1024;
        w.project = Project::new("f", 47.55, 12.975, 2048.0);
        w.project.scale.horizontal = 1.0;
        let flat = Heightmap {
            size: w.cells,
            cell_m: CELL as f32,
            h: vec![100.0; 1024 * 1024],
        };
        w.base = flat.clone();
        w.heightmap = flat;
        w.forest = Forest::from_fn(w.cells, CELL, |_, _| true);
        w
    }

    /// The forest outline, `inside` in map metres.
    fn forest(&mut self, inside: impl Fn(f64, f64) -> bool) {
        let cell = self.cell;
        self.forest = Forest::from_fn(self.cells, cell, |c, r| {
            inside((f64::from(c) + 0.5) * cell, (f64::from(r) + 0.5) * cell)
        });
    }

    fn building(&mut self, low: (f64, f64), high: (f64, f64)) {
        self.keep(
            KeepKind::Building,
            Outline::Ring {
                outer: vec![low, (high.0, low.1), high, (low.0, high.1)],
                holes: Vec::new(),
            },
        );
    }

    /// The random hunting stands at `density` per km².
    fn stands(&mut self, density: f64) -> Placed {
        self.project.forest_objects.hunting_stand = density;
        self.with(|input| stands(input, &mut Space::new(input), 0))
    }

    fn frame(&self) -> MapGeo {
        MapGeo::new(&self.project).expect("a frame")
    }

    fn node_at(&mut self, at: (f64, f64), tags: &[(&str, &str)]) -> i64 {
        let (lat, lon) = self.frame().to_geo(at.0, at.1).expect("a place");
        let id = self.next_id;
        self.next_id += 1;
        let tags = tags
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        self.osm.nodes.insert(id, Node { id, lat, lon, tags });
        id
    }

    fn stand(&mut self, at: (f64, f64)) -> i64 {
        self.node_at(at, &[("amenity", "hunting_stand")])
    }

    fn feeding(&mut self, at: (f64, f64)) -> i64 {
        self.node_at(at, &[("amenity", "game_feeding")])
    }

    /// A square area with these tags.
    fn area(&mut self, at: (f64, f64), half: f64, tags: &[(&str, &str)]) -> i64 {
        let mut nodes: Vec<i64> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .iter()
            .map(|(x, y)| self.node_at((at.0 + x * half, at.1 + y * half), &[]))
            .collect();
        nodes.push(nodes[0]);
        let id = self.next_id;
        self.next_id += 1;
        let tags: BTreeMap<String, String> = tags
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        self.osm.ways.insert(id, Way { id, nodes, tags });
        id
    }

    fn keep(&mut self, kind: KeepKind, outline: Outline) {
        self.surroundings.kept.push(KeptShape {
            kind,
            outline,
            trees_m: 1.0,
            bushes_m: 1.0,
            crown_air_m: None,
            way: None,
        });
    }

    fn road(&mut self, from: (f64, f64), to: (f64, f64), half_m: f64) {
        self.keep(
            KeepKind::Road,
            Outline::Strip {
                line: vec![from, to],
                half_m,
            },
        );
    }

    fn with<T>(&self, run: impl FnOnce(&ForestryInput<'_>) -> T) -> T {
        let frame = self.frame();
        let earth = Earthwork::new(&self.base, &self.heightmap);
        let surfaces = SurfaceGrid::from_fn(self.cells, self.cell, |c, r| {
            let at = |i: u32| (f64::from(i) + 0.5) * self.cell;
            if (self.water_bed)(at(c), at(r)) {
                SurfaceClass::WaterBed
            } else {
                SurfaceClass::Grass
            }
        });
        let share = |_: (f64, f64)| 1.0;
        run(&ForestryInput {
            project: &self.project,
            osm: Some(&self.osm),
            frame: &frame,
            forest: &self.forest,
            bands: &self.bands,
            earth: &earth,
            surfaces: &surfaces,
            surroundings: &self.surroundings,
            heightmap: &self.heightmap,
            conifer_share: &share,
        })
    }

    fn mapped(&self) -> (Vec<ForestObject>, Vec<LeftOut>) {
        self.with(|input| mapped(input, &mut Space::new(input)))
    }
}

fn model(name: &str) -> &'static ForestModel {
    FOREST_MODELS
        .iter()
        .find(|m| m.path.ends_with(&format!("\\{name}.p3d")))
        .expect("the model is in the table")
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The way (east, north) that the model direction `(x, z)` of an object points.
fn world(o: &ForestObject, (x, z): (f64, f64)) -> (f64, f64) {
    let (sin, cos) = o.yaw.sin_cos();
    (x * cos + z * sin, z * cos - x * sin)
}

fn ladder(o: &ForestObject) -> (f64, f64) {
    world(o, o.model.ladder.expect("a ladder"))
}

fn outline(o: &ForestObject) -> [(f64, f64); 4] {
    o.model.shape.outline(o.at, o.yaw, 1.0)
}

fn angle_deg(a: (f64, f64), b: (f64, f64)) -> f64 {
    let cos = (a.0 * b.0 + a.1 * b.1) / (a.0.hypot(a.1) * b.0.hypot(b.1));
    cos.clamp(-1.0, 1.0).acos().to_degrees()
}

#[test]
fn a_mapped_stand_on_a_road_moves_off_it() {
    let mut w = World::new();
    w.road((0.0, MID.1), (MAP, MID.1), 4.0);
    let id = w.stand(MID);
    let (objects, left) = w.mapped();
    assert!(left.is_empty(), "{left:?}");
    let [o] = objects.as_slice() else {
        panic!("one object: {objects:?}");
    };
    assert_eq!(o.model.kind, ObjectKind::Stand);
    assert_eq!(o.id.to_string(), format!("forest/node/{id}/0"));
    assert!(dist(o.at, MID) <= 25.0 + 1e-6);
    let north = outline(o).iter().all(|c| c.1 >= MID.1 + 6.0 - 1e-6);
    let south = outline(o).iter().all(|c| c.1 <= MID.1 - 6.0 + 1e-6);
    assert!(north || south, "2 m from the road: {:?}", outline(o));
}

#[test]
fn a_mapped_stand_without_a_free_place_is_left_out() {
    let mut w = World::new();
    let ring = vec![
        (200.0, 200.0),
        (312.0, 200.0),
        (312.0, 312.0),
        (200.0, 312.0),
    ];
    w.keep(
        KeepKind::Lot,
        Outline::Ring {
            outer: ring,
            holes: Vec::new(),
        },
    );
    let id = w.stand(MID);
    let (objects, left) = w.mapped();
    assert!(objects.is_empty(), "{objects:?}");
    let [out] = left.as_slice() else {
        panic!("one left out: {left:?}");
    };
    assert!(dist(out.at, MID) < 0.1);
    let v = out.violation();
    assert_eq!(v.rule, Rule::ForestObjectLeftOut);
    assert!(v.message.contains(&format!("node {id}")), "{}", v.message);
    assert_eq!(v.at, out.at);
}

#[test]
fn raised_no_is_a_stand() {
    let mut w = World::new();
    w.node_at(MID, &[("amenity", "hunting_stand"), ("raised", "no")]);
    let (objects, _) = w.mapped();
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].model.kind, ObjectKind::Stand);
    assert!(dist(objects[0].at, MID) < 0.1, "the place itself is free");
}

#[test]
fn a_feeding_place_is_a_shack_where_it_fits_else_a_rack() {
    let mut w = World::new();
    w.feeding(MID);
    let (objects, _) = w.mapped();
    assert_eq!(objects[0].model.kind, ObjectKind::Shack);

    // too steep for a shack, a mapped rack has no limit
    w.heightmap = plane(13.5);
    w.base = plane(13.5);
    let (objects, left) = w.mapped();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(objects[0].model.kind, ObjectKind::Rack);
}

#[test]
fn the_ladder_of_a_shack_points_to_the_nearest_way() {
    let mut w = World::new();
    w.road((0.0, MID.1 + 40.0), (MAP, MID.1 + 40.0), 3.0);
    w.feeding(MID);
    let (objects, _) = w.mapped();
    assert_eq!(objects[0].model.kind, ObjectKind::Shack);
    assert!(angle_deg(ladder(&objects[0]), (0.0, 1.0)) < 1.0);
}

#[test]
fn the_ladder_points_into_the_forest() {
    type Side = (fn(u32, u32) -> bool, (f64, f64));
    let sides: [Side; 4] = [
        (|c, _| c < CELLS / 2, (-1.0, 0.0)),
        (|c, _| c >= CELLS / 2, (1.0, 0.0)),
        (|_, r| r < CELLS / 2, (0.0, -1.0)),
        (|_, r| r >= CELLS / 2, (0.0, 1.0)),
    ];
    for (inside, inward) in sides {
        for depth in [-10.0, 10.0] {
            let mut w = World::new();
            w.forest = Forest::from_fn(CELLS, CELL, inside);
            w.stand((MID.0 + inward.0 * depth, MID.1 + inward.1 * depth));
            let (objects, _) = w.mapped();
            let angle = angle_deg(ladder(&objects[0]), inward);
            assert!(angle < 10.0, "{inward:?} {depth}: {angle}");
        }
    }
}

#[test]
fn deep_in_the_forest_the_view_is_the_most_open_way() {
    let mut w = World::new();
    // a clearing 40 to 100 m east of the stand
    w.forest = Forest::from_fn(CELLS, CELL, |c, r| {
        !((148..178).contains(&c) && (108..148).contains(&r))
    });
    w.stand(MID);
    let (objects, _) = w.mapped();
    let view = ladder(&objects[0]);
    assert!(angle_deg((-view.0, -view.1), (1.0, 0.0)) < 30.0);
}

#[test]
fn node_and_area_give_one_stand() {
    let mut w = World::new();
    w.area((MID.0 + 1.0, MID.1), 3.0, &[("amenity", "hunting_stand")]);
    let id = w.stand(MID);
    let (objects, left) = w.mapped();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(objects.len(), 1, "{objects:?}");
    assert_eq!(
        objects[0].id.feature,
        format!("node/{id}"),
        "nodes come first"
    );
}

#[test]
fn an_area_stands_at_its_centroid() {
    let mut w = World::new();
    let id = w.area(MID, 8.0, &[("amenity", "game_feeding")]);
    let (objects, _) = w.mapped();
    assert_eq!(objects[0].id.to_string(), format!("forest/way/{id}/0"));
    assert!(dist(objects[0].at, MID) < 0.1);
}

#[test]
fn two_nodes_at_one_place_give_one_stand() {
    let mut w = World::new();
    w.stand(MID);
    w.stand((MID.0 + 3.0, MID.1));
    // a feeding place there is another object
    w.feeding(MID);
    let (objects, _) = w.mapped();
    let kinds: Vec<ObjectKind> = objects.iter().map(|o| o.model.kind).collect();
    assert_eq!(kinds, [ObjectKind::Stand, ObjectKind::Shack], "{objects:?}");
}

#[test]
fn a_mapped_stand_at_the_map_edge() {
    let mut w = World::new();
    w.stand((0.5, MID.1));
    let (objects, left) = w.mapped();
    assert!(left.is_empty(), "{left:?}");
    assert!(
        outline(&objects[0])
            .iter()
            .all(|&(x, y)| (0.0..=MAP).contains(&x) && (0.0..=MAP).contains(&y))
    );
}

#[test]
fn outside_the_map_is_nothing() {
    let mut w = World::new();
    w.stand((-5.0, MID.1));
    w.feeding((MID.0, MAP + 5.0));
    let (objects, left) = w.mapped();
    assert!(
        objects.is_empty() && left.is_empty(),
        "{objects:?} {left:?}"
    );
}

#[test]
fn both_stand_models_are_used_and_the_same_every_time() {
    let mut w = World::new();
    for i in 0..20 {
        w.stand((30.0 + 24.0 * f64::from(i), MID.1));
    }
    let (first, _) = w.mapped();
    let (second, _) = w.mapped();
    assert_eq!(first, second);
    let ones = first
        .iter()
        .filter(|o| o.model.path.ends_with("deerstand1.p3d"))
        .count();
    assert!((1..20).contains(&ones), "{ones}");
}

#[test]
fn the_view_is_a_sector() {
    let mut w = World::new();
    w.stand(MID);
    let (objects, _) = w.mapped();
    let o = &objects[0];
    let front = {
        let l = ladder(o);
        (-l.0, -l.1)
    };
    let mask = ExclusionMask::new(
        &Surroundings {
            lines: Vec::new(),
            kept: kept_free(o),
        },
        MAP,
    );
    let at = |d: f64| (o.at.0 + d * front.0, o.at.1 + d * front.1);
    assert!(mask.blocked(at(25.0), Form::Tree));
    assert!(!mask.blocked(at(25.0), Form::Bush), "bushes stay");
    assert!(!mask.blocked(at(35.0), Form::Tree));
    assert!(!mask.blocked(at(-10.0), Form::Tree));
}

fn object(name: &str, at: (f64, f64)) -> ForestObject {
    ForestObject {
        id: ObjectId {
            preset: "forest".to_owned(),
            feature: "test".to_owned(),
            slot: 0,
        },
        model: model(name),
        at,
        yaw: 0.0,
        seat: naves_core::seat::Seat {
            zero_m: 100.0,
            buried_m: 0.0,
            tilt: naves_core::objects::Tilt::default(),
        },
    }
}

#[test]
fn a_shack_keeps_the_foot_of_its_ladder_free() {
    let shack = object("misc_feedshack", MID);
    let mask = ExclusionMask::new(
        &Surroundings {
            lines: Vec::new(),
            kept: kept_free(&shack),
        },
        MAP,
    );
    // the ladder is at x = -5.38 and points west
    assert!(mask.blocked((MID.0 - 9.5, MID.1), Form::Bush));
    assert!(!mask.blocked((MID.0 - 11.0, MID.1), Form::Tree));
    assert!(!mask.blocked((MID.0 - 9.5, MID.1 + 3.0), Form::Tree));
}

fn fits(w: &World, name: &str, at: (f64, f64), mapped: bool) -> bool {
    w.with(|input| {
        Space::new(input)
            .fits(model(name), at, 0.0, mapped)
            .is_some()
    })
}

#[test]
fn margins_depend_on_the_model_and_the_shape() {
    let mut w = World::new();
    // a road whose edge is at y = 256
    w.road((0.0, 253.0), (MAP, 253.0), 3.0);
    // the pile reaches 0.78 m south of its zero, the rack 0.77 m
    assert!(fits(&w, "misc_woodpile_forest1", (100.0, 257.9), false));
    assert!(!fits(&w, "misc_woodpile_forest1", (100.0, 257.7), false));
    assert!(!fits(&w, "misc_feedrack", (100.0, 257.9), false));
    assert!(fits(&w, "misc_feedrack", (100.0, 258.9), false));
    // a line in the air
    w.keep(
        KeepKind::PowerLine,
        Outline::Strip {
            line: vec![(0.0, 400.0), (MAP, 400.0)],
            half_m: 0.0,
        },
    );
    assert!(!fits(&w, "misc_deerstand1", (100.0, 400.0), false));
    assert!(!fits(&w, "misc_feedshack", (100.0, 400.0), true));
    assert!(fits(&w, "misc_feedrack", (100.0, 400.0), false));
    assert!(fits(&w, "forest_anthill", (100.0, 400.0), false));
    // inside a big area, far from every edge
    w.keep(
        KeepKind::WaterBank,
        Outline::Ring {
            outer: vec![(300.0, 0.0), (500.0, 0.0), (500.0, 200.0), (300.0, 200.0)],
            holes: vec![vec![
                (380.0, 80.0),
                (420.0, 80.0),
                (420.0, 120.0),
                (380.0, 120.0),
            ]],
        },
    );
    assert!(!fits(&w, "misc_feedrack", (340.0, 100.0), false));
    assert!(fits(&w, "misc_feedrack", (400.0, 100.0), false), "a hole");
}

#[test]
fn stands_and_shacks_keep_beyond_the_outer_wires() {
    // the reach of the conductors beside the line, and 1 m: 3 m, 3.76 m and, for an aerialway, 4 m
    for (kind, refused_m, free_m) in [
        (KeepKind::MinorPowerLine, 2.9, 3.1),
        (KeepKind::PowerLine, 3.7, 3.82),
        (KeepKind::Aerialway, 3.9, 4.1),
    ] {
        let mut w = World::new();
        w.keep(
            kind,
            Outline::Strip {
                line: vec![(0.0, 200.0), (MAP, 200.0)],
                half_m: 0.0,
            },
        );
        for name in ["misc_deerstand1", "misc_feedshack"] {
            // the south side of the outline is this far north of the line
            let at = |gap: f64| (100.0, 200.0 + gap - model(name).shape.min[2]);
            for gap in [2.0, refused_m] {
                assert!(!fits(&w, name, at(gap), true), "{kind:?} {name} {gap}");
            }
            assert!(fits(&w, name, at(free_m), true), "{kind:?} {name}");
        }
        let rack = model("misc_feedrack");
        assert!(fits(
            &w,
            "misc_feedrack",
            (100.0, 202.0 - rack.shape.min[2]),
            false
        ));
    }
}

#[test]
fn what_lies_under_the_outline_is_in_the_way() {
    // a pole wholly inside the outline of the shack
    let mut w = World::new();
    w.keep(
        KeepKind::PowerPole,
        Outline::Strip {
            line: vec![(MID.0 - 1.5, MID.1)],
            half_m: 0.1,
        },
    );
    assert!(!fits(&w, "misc_feedshack", MID, true));
    // a thin path across it, with no corner of the one near the other
    let mut w = World::new();
    w.keep(
        KeepKind::Path,
        Outline::Strip {
            line: vec![(MID.0 - 1.5, MID.1 - 40.0), (MID.0 - 1.5, MID.1 + 40.0)],
            half_m: 0.05,
        },
    );
    assert!(!fits(&w, "misc_feedshack", MID, true));
}

#[test]
fn an_object_that_is_taken_and_its_view_are_in_the_way() {
    let w = World::new();
    w.with(|input| {
        let mut space = Space::new(input);
        let stand = object("misc_deerstand1", MID);
        space.take(&stand);
        let free = |name: &str, at| space.fits(model(name), at, 0.0, false).is_some();
        assert!(!free("misc_feedrack", MID));
        // in the view, which is to the south
        let ahead = (MID.0 - 1.0, MID.1 - 15.0);
        assert!(!free("misc_deerstand1", ahead));
        assert!(!free("misc_feedshack", ahead));
        assert!(free("misc_feedrack", ahead));
        assert!(free("forest_beetletrap1", ahead));
    });
}

#[test]
fn a_random_object_has_limits_that_a_mapped_one_has_not() {
    // moved ground
    let mut w = World::new();
    w.base.h.iter_mut().for_each(|h| *h -= 1.5);
    assert!(!fits(&w, "misc_feedrack", MID, false));
    assert!(fits(&w, "misc_feedrack", MID, true));
    assert!(fits(&w, "misc_feedshack", MID, true));
    // slope
    let mut w = World::new();
    w.heightmap = plane(16.0);
    w.base = plane(16.0);
    assert!(!fits(&w, "forest_beetletrap1", MID, false));
    assert!(fits(&w, "misc_deerstand1", MID, true));
    assert!(!fits(&w, "misc_feedshack", MID, true));
    // a buried corner: within the slope limit, but the shack's west end is 5.4 m from its zero
    w.heightmap = plane(11.9);
    w.base = plane(11.9);
    assert!(!fits(&w, "misc_feedshack", MID, false));
    assert!(fits(&w, "misc_feedrack", MID, false));
}

/// Forest but for a square clearing of `side` metres in the middle.
fn clearing(side: f64) -> World {
    let mut w = World::new();
    w.forest(|x, y| (x - MID.0).abs() > side / 2.0 || (y - MID.1).abs() > side / 2.0);
    w
}

/// Forest west of the middle, open ground east of it.
fn forest_line() -> World {
    let mut w = World::new();
    w.forest(|x, _| x < MID.0);
    w
}

/// Forest with clearings of 60 m every 200 m.
fn clearings() -> World {
    let mut w = World::big();
    w.forest(|x, y| !((x % 200.0) < 60.0 && (y % 200.0) < 60.0));
    w
}

#[test]
fn a_clearing_of_0_3_ha_gets_a_stand() {
    let mut w = clearing(56.0);
    let placed = w.stands(50.0);
    let [o] = placed.objects.as_slice() else {
        panic!("one stand: {placed:?}");
    };
    assert_eq!(o.model.kind, ObjectKind::Stand);
    let edge = w.forest.signed_edge_m(o.at);
    assert!((0.0..=6.0).contains(&edge), "{edge}");
    assert!(dist(o.at, MID) < 45.0, "at the clearing: {:?}", o.at);
    let id = o.id.to_string();
    assert!(id.starts_with("forest/hunting_stand:"), "{id}");
    let tile = |v: f64| (v / TILE_M).floor() as i32;
    let feature = format!("hunting_stand:{}:{}", tile(o.at.0), tile(o.at.1));
    // the point is moved by a few metres at most, so it is still in or beside its tile
    assert_eq!(o.id.feature.split(':').next(), feature.split(':').next());
    assert!(o.id.slot < 16);
}

#[test]
fn a_gap_of_0_1_ha_gets_none() {
    // 0.21 ha too: enough open ground in front, but no clearing
    for side in [32.0, 46.0] {
        let placed = clearing(side).stands(50.0);
        assert!(placed.wanted > 0);
        assert!(placed.objects.is_empty(), "{side}: {placed:?}");
    }
}

#[test]
fn every_ladder_points_to_the_forest() {
    type Side = (fn(f64, f64) -> bool, (f64, f64));
    let sides: [Side; 4] = [
        (|x, _| x < MID.0, (-1.0, 0.0)),
        (|x, _| x >= MID.0, (1.0, 0.0)),
        (|_, y| y < MID.1, (0.0, -1.0)),
        (|_, y| y >= MID.1, (0.0, 1.0)),
    ];
    for (inside, inward) in sides {
        let mut w = World::new();
        w.forest(inside);
        let placed = w.stands(50.0);
        assert!(!placed.objects.is_empty(), "{inward:?}");
        for o in &placed.objects {
            let angle = angle_deg(ladder(o), inward);
            assert!(angle < 10.0, "{inward:?}: {angle}");
            let edge = w.forest.signed_edge_m(o.at);
            assert!((0.0..=6.0).contains(&edge), "{edge}");
        }
    }
}

#[test]
fn no_stand_looks_at_a_building() {
    let mut w = forest_line();
    w.building((MID.0 + 120.0, 0.0), (MID.0 + 128.0, MAP));
    assert_eq!(w.stands(50.0).objects.len(), 0);
    let mut w = forest_line();
    w.building((MID.0 + 160.0, 0.0), (MID.0 + 168.0, MAP));
    assert_ne!(w.stands(50.0).objects.len(), 0);
}

#[test]
fn none_within_100_m() {
    // behind the stands
    let mut w = forest_line();
    w.building((MID.0 - 90.0, 0.0), (MID.0 - 82.0, MAP));
    assert_eq!(w.stands(50.0).objects.len(), 0);
    let mut w = forest_line();
    w.building((MID.0 - 120.0, 0.0), (MID.0 - 112.0, MAP));
    assert_ne!(w.stands(50.0).objects.len(), 0);
}

#[test]
fn water_and_lots_in_front_are_not_open() {
    let ring = |w: &mut World, kind| {
        w.keep(
            kind,
            Outline::Ring {
                outer: vec![
                    (MID.0 + 8.0, -8.0),
                    (MAP, -8.0),
                    (MAP, MAP + 8.0),
                    (MID.0 + 8.0, MAP + 8.0),
                ],
                holes: Vec::new(),
            },
        );
    };
    for kind in [KeepKind::WaterBank, KeepKind::Lot] {
        let mut w = forest_line();
        ring(&mut w, kind);
        assert!(w.stands(50.0).objects.is_empty(), "{kind:?}");
    }
    let mut w = forest_line();
    w.water_bed = |x, _| x > MID.0 + 8.0;
    assert_eq!(w.stands(50.0).objects.len(), 0);
}

#[test]
fn a_stand_keeps_10_m_from_a_road() {
    let mut w = forest_line();
    w.road((MID.0 + 3.0, 0.0), (MID.0 + 3.0, MAP), 2.0);
    // the road's edge is 1 m from the forest
    assert_eq!(w.stands(50.0).objects.len(), 0);
    let mut w = forest_line();
    w.road((MID.0 + 12.0, 0.0), (MID.0 + 12.0, MAP), 2.0);
    let placed = w.stands(50.0);
    assert_ne!(placed.objects.len(), 0);
    for o in &placed.objects {
        assert!(MID.0 + 10.0 - o.at.0 >= 10.0, "{:?}", o.at);
    }
}

#[test]
fn stands_keep_300_m() {
    let mut w = clearings();
    let placed = w.stands(50.0);
    assert!(placed.objects.len() > 15, "{}", placed.objects.len());
    assert!(placed.objects.len() < placed.wanted, "no rule is relaxed");
    for (i, a) in placed.objects.iter().enumerate() {
        for b in &placed.objects[i + 1..] {
            assert!(dist(a.at, b.at) >= 300.0, "{:?} {:?}", a.at, b.at);
        }
    }
}

#[test]
fn the_number_follows_the_density_and_the_forest_area() {
    let mut w = forest_line();
    // 512 m by 256 m of forest
    assert_eq!(w.stands(50.0).wanted, 7);
    assert_eq!(w.stands(16.0).wanted, 2);
    let placed = w.stands(0.0);
    assert_eq!((placed.wanted, placed.objects.len()), (0, 0));
}

#[test]
fn the_dwarf_pine_belt_is_no_forest() {
    let mut w = forest_line();
    // the northern half lies far above the tree line
    for (i, h) in w.heightmap.h.iter_mut().enumerate() {
        if i >= (CELLS * CELLS / 2) as usize {
            *h = 3000.0;
        }
    }
    w.base = w.heightmap.clone();
    let band = |below_m, trees: &str, bushes: &str| {
        let list = |name: &str| (!name.is_empty()).then(|| (name.to_owned(), 1.0));
        Band {
            below_m,
            broadleaved: 0.0,
            density: 1.0,
            trees: list(trees).into_iter().collect(),
            bushes: list(bushes).into_iter().collect(),
        }
    };
    w.bands = vec![
        band(1500.0, "t_piceaabies", ""),
        band(10_000.0, "", "b_pinusmugo"),
    ];
    let placed = w.stands(50.0);
    // 256 m by 256 m of forest, not 512 by 256
    assert_eq!(placed.wanted, 3);
    assert_ne!(placed.objects.len(), 0);
    for o in &placed.objects {
        assert!(o.at.1 < MID.1, "{:?}", o.at);
    }
}

#[test]
fn mapped_ones_count() {
    let mut w = clearings();
    w.project.forest_objects.hunting_stand = 2.0;
    let all = w.stands(2.0).wanted;
    for at in [(400.0, 430.0), (1200.0, 1230.0)] {
        w.stand(at);
    }
    let (first, placed) = w.with(|input| {
        let mut space = Space::new(input);
        let (first, _) = mapped(input, &mut space);
        let placed = stands(input, &mut space, first.len());
        (first, placed)
    });
    assert_eq!(first.len(), 2);
    assert_eq!(placed.wanted, all - 2);
    assert_eq!(placed.objects.len(), all - 2);
    for a in &placed.objects {
        for b in &first {
            assert!(dist(a.at, b.at) >= 300.0, "{:?} {:?}", a.at, b.at);
        }
    }
    let none = w.with(|input| stands(input, &mut Space::new(input), all + 3));
    assert_eq!((none.wanted, none.objects.len()), (0, 0));
}

#[test]
fn no_stand_on_moved_ground() {
    let mut w = forest_line();
    w.base.h.iter_mut().for_each(|h| *h -= 1.5);
    let placed = w.stands(50.0);
    assert!(placed.wanted > 0);
    assert!(placed.objects.is_empty(), "{placed:?}");
}

#[test]
fn no_stand_on_a_slope_over_15_degrees() {
    for (deg, any) in [(8.0, true), (16.0, false)] {
        let mut w = forest_line();
        w.heightmap = plane(deg);
        w.base = plane(deg);
        assert_eq!(!w.stands(50.0).objects.is_empty(), any, "{deg}");
    }
}

#[test]
fn a_change_elsewhere_keeps_the_ids() {
    let mut w = clearings();
    let before = w.stands(50.0).objects;
    w.road((0.0, 1700.0), (2048.0, 1700.0), 3.0);
    let after = w.stands(50.0).objects;
    let far = |o: &ForestObject| o.at.1 < 700.0;
    let tile = |o: &ForestObject| o.id.feature.clone();
    let mut both = 0;
    for a in before.iter().filter(|o| far(o)) {
        if let Some(b) = after.iter().find(|b| tile(b) == tile(a)) {
            assert_eq!(a, b);
            both += 1;
        }
    }
    assert!(both > 3, "{both}");
}

#[test]
fn the_same_seed_gives_the_same_stands() {
    let mut w = clearings();
    let first = w.stands(50.0);
    assert_eq!(first, w.stands(50.0));
    w.project.vegetation.seed = 1;
    let other = w.stands(50.0);
    assert_ne!(first.objects, other.objects);
}

#[test]
fn density_above_50_is_an_error() {
    let text = |line: &str| {
        let mut toml = toml::to_string_pretty(&project()).expect("toml");
        assert!(
            !toml.contains("forest_objects"),
            "the defaults are not written"
        );
        toml.push_str("\n[forest_objects]\n");
        toml.push_str(line);
        toml
    };
    let ok = Project::parse(&text("hunting_stand = 50.0\nanthill = 0.0\n")).expect("valid");
    assert!((ok.forest_objects.hunting_stand - 50.0).abs() < 1e-12);
    assert!((ok.forest_objects.feed_shack - 1.2).abs() < 1e-12);
    assert!((ok.forest_objects.feed_rack - 3.0).abs() < 1e-12);
    assert!((ok.forest_objects.beetle_trap - 1.7).abs() < 1e-12);
    assert!((ok.forest_objects.wood_piles - 2.0).abs() < 1e-12);
    let defaults = project().forest_objects;
    assert!((defaults.hunting_stand - 2.0).abs() < 1e-12);
    assert!((defaults.anthill - 10.0).abs() < 1e-12);
    for key in [
        "hunting_stand",
        "feed_shack",
        "feed_rack",
        "beetle_trap",
        "anthill",
        "wood_piles",
    ] {
        for bad in ["50.1", "-0.1", "nan", "inf"] {
            let error = Project::parse(&text(&format!("{key} = {bad}\n")))
                .expect_err("out of range")
                .to_string();
            assert!(error.contains(&format!("forest_objects.{key}")), "{error}");
        }
    }
}
