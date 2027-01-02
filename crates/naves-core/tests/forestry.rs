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
use naves_core::forestry::edits::{EditedForest, apply_forest_edits};
use naves_core::forestry::mapped::LeftOut;
use naves_core::forestry::models::{FOREST_MODELS, ForestModel, ObjectKind, seat_of};
use naves_core::forestry::random::TILE_M;
use naves_core::forestry::space::{Space, kept_free};
use naves_core::forestry::{ForestObject, ForestryBuilt, ForestryInput, build};
use naves_core::heightmap::{Heightmap, MapGeo};
use naves_core::objects::{ObjectId, Override, PinnedEdit, PlacedObject, Tilt};
use naves_core::project::Project;
use naves_core::surface::{SurfaceClass, SurfaceGrid};
use naves_core::surround::{
    BuiltLine, Earthwork, ExclusionMask, KeepKind, KeptShape, LineKind, Outline, Surroundings,
};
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

/// The random hunting stands of a map.
#[derive(Debug, PartialEq)]
struct Stands {
    objects: Vec<ForestObject>,
    wanted: usize,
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
    /// The share of conifers at a place.
    conifer: fn((f64, f64)) -> f64,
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
            conifer: |_| 1.0,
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
    fn stands(&mut self, density: f64) -> Stands {
        self.densities([density, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let built = self.build();
        let report = built.report.hunting_stand;
        // the mapped ones come first
        let mut objects = built.objects;
        objects.drain(..report.mapped);
        assert_eq!(objects.len(), report.random);
        Stands {
            objects,
            wanted: report.wanted,
        }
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

    /// A road with its built line, as `road_surroundings` gives them.
    fn built_road(&mut self, line: &[(f64, f64)], half_m: f64, unpaved: bool) {
        self.keep(
            KeepKind::Road,
            Outline::Strip {
                line: line.to_vec(),
                half_m,
            },
        );
        self.surroundings.lines.push(BuiltLine {
            id: format!("osm/way/{}", self.surroundings.lines.len()),
            kind: LineKind::Road,
            original: line.to_vec(),
            built: vec![line.to_vec()],
            half_width_m: half_m,
            unpaved,
            main: false,
        });
    }

    fn track(&mut self, from: (f64, f64), to: (f64, f64)) {
        self.built_road(&[from, to], 2.0, true);
    }

    /// Sets the densities: stands, shacks, racks, wood piles, traps, anthills.
    fn densities(&mut self, d: [f64; 6]) {
        let s = &mut self.project.forest_objects;
        [
            s.hunting_stand,
            s.feed_shack,
            s.feed_rack,
            s.wood_piles,
            s.beetle_trap,
            s.anthill,
        ] = d;
    }

    fn build(&self) -> ForestryBuilt {
        self.with(build)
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
        let share = self.conifer;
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

    /// The mapped objects alone.
    fn mapped(&self) -> (Vec<ForestObject>, Vec<LeftOut>) {
        let mut none = self.project.clone();
        let s = &mut none.forest_objects;
        for density in [
            &mut s.hunting_stand,
            &mut s.feed_shack,
            &mut s.feed_rack,
            &mut s.wood_piles,
            &mut s.beetle_trap,
            &mut s.anthill,
        ] {
            *density = 0.0;
        }
        let built = self.with(|input| {
            build(&ForestryInput {
                project: &none,
                ..*input
            })
        });
        (built.objects, built.left_out)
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
fn no_object_stands_in_front_of_a_door() {
    let mut w = World::new();
    // the 2 m of ground in front of the doors of a long house, across the middle of the map
    w.keep(
        KeepKind::Entrance,
        Outline::Ring {
            outer: vec![
                (160.0, 250.0),
                (352.0, 250.0),
                (352.0, 252.0),
                (160.0, 252.0),
            ],
            holes: Vec::new(),
        },
    );
    let id = w.stand((MID.0, 251.0));
    let (objects, left) = w.mapped();
    assert!(left.is_empty(), "{left:?}");
    let [o] = objects.as_slice() else {
        panic!("one object: {objects:?}");
    };
    assert_eq!(o.id.to_string(), format!("forest/node/{id}/0"));
    let in_front = |p: (f64, f64)| (160.0..352.0).contains(&p.0) && (250.0..252.0).contains(&p.1);
    assert!(!in_front(o.at), "the front itself is no free place: {o:?}");
    assert!(
        !outline(o).iter().any(|&c| in_front(c)),
        "an object of {o:?} is in the front"
    );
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
fn a_cross_keeps_forest_objects_three_metres_off() {
    let mut w = World::new();
    // its edge is at y = 256, and the rack reaches 0.77 m south of its zero
    w.keep(
        KeepKind::Cross,
        Outline::Ring {
            outer: vec![(99.0, 255.0), (101.0, 255.0), (101.0, 256.0), (99.0, 256.0)],
            holes: Vec::new(),
        },
    );
    assert!(!fits(&w, "misc_feedrack", (100.0, 259.6), false));
    assert!(fits(&w, "misc_feedrack", (100.0, 259.9), false));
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
    // the point is moved by a few metres at most, so it is still in or beside its tile
    let numbers: Vec<i32> =
        o.id.feature
            .split(':')
            .skip(1)
            .map(|n| n.parse().expect("a number"))
            .collect();
    let [x, y] = numbers[..] else {
        panic!("a tile: {id}");
    };
    assert!((x - tile(o.at.0)).abs() <= 1, "{id} {:?}", o.at);
    assert!((y - tile(o.at.1)).abs() <= 1, "{id} {:?}", o.at);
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
    let all = w.stands(2.0).wanted;
    for at in [(400.0, 430.0), (1200.0, 1230.0)] {
        w.stand(at);
    }
    let (first, _) = w.mapped();
    let placed = w.stands(2.0);
    assert_eq!(first.len(), 2);
    assert_eq!(placed.wanted, all - 2);
    assert_eq!(placed.objects.len(), all - 2);
    for a in &placed.objects {
        for b in &first {
            assert!(dist(a.at, b.at) >= 300.0, "{:?} {:?}", a.at, b.at);
        }
    }
    // one is wanted, two are mapped
    let none = w.stands(0.3);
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

const STANDS: usize = 0;
const SHACKS: usize = 1;
const RACKS: usize = 2;
const PILES: usize = 3;

fn only(kind: usize) -> [f64; 6] {
    let mut d = [0.0; 6];
    d[kind] = 50.0;
    d
}

fn of(built: &ForestryBuilt, kind: ObjectKind) -> Vec<&ForestObject> {
    built
        .objects
        .iter()
        .filter(|o| o.model.kind == kind)
        .collect()
}

/// The distance from `p` to the segment `a`-`b`.
fn from_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    dist(p, (a.0 + t * dx, a.1 + t * dy))
}

/// The rows of piles by their id, the piles of each by slot.
fn rows(built: &ForestryBuilt) -> BTreeMap<(String, u32), Vec<&ForestObject>> {
    let mut rows: BTreeMap<(String, u32), Vec<&ForestObject>> = BTreeMap::new();
    for o in of(built, ObjectKind::WoodPile) {
        rows.entry((o.id.feature.clone(), o.id.slot / 8))
            .or_default()
            .push(o);
    }
    rows
}

#[test]
fn the_shack_ladder_points_to_the_road() {
    let mut w = World::big();
    w.road((0.0, 1000.0), (2048.0, 1000.0), 3.0);
    w.densities(only(SHACKS));
    let built = w.build();
    let shacks = of(&built, ObjectKind::Shack);
    assert!(!shacks.is_empty(), "{:?}", built.report);
    for o in shacks {
        let to_road = (0.0, (1000.0 - o.at.1).signum());
        assert!(angle_deg(ladder(o), to_road) < 1.0, "{o:?}");
    }
}

#[test]
fn a_shack_keeps_10_to_100_m_from_the_road() {
    let mut w = World::big();
    w.densities(only(SHACKS));
    assert!(
        of(&w.build(), ObjectKind::Shack).is_empty(),
        "no road, no shack"
    );
    w.road((0.0, 1000.0), (2048.0, 1000.0), 3.0);
    let built = w.build();
    let shacks = of(&built, ObjectKind::Shack);
    assert!(!shacks.is_empty(), "{:?}", w.project.forest_objects);
    for (i, a) in shacks.iter().enumerate() {
        let d = (a.at.1 - 1000.0).abs() - 3.0;
        assert!((10.0..=100.0).contains(&d), "{d}");
        assert_eq!(a.id.slot / 8, 0, "8 candidates a tile");
        for b in &shacks[i + 1..] {
            assert!(dist(a.at, b.at) >= 400.0);
        }
    }
    // the forest is only 8 m deep
    let mut w = World::big();
    w.forest(|_, y| (1020.0..1036.0).contains(&y));
    w.road((0.0, 1000.0), (2048.0, 1000.0), 3.0);
    w.densities(only(SHACKS));
    assert!(
        of(&w.build(), ObjectKind::Shack).is_empty(),
        "{:?}",
        w.project.forest_objects
    );
}

#[test]
fn piles_stand_parallel_1_m_beside_the_track() {
    let mut w = World::big();
    // a slanting track
    let (from, to) = ((0.0, 500.0), (2048.0, 1400.0));
    w.track(from, to);
    w.densities(only(PILES));
    let built = w.build();
    let rows = rows(&built);
    assert!(rows.len() >= 5, "{:?}", built.report);
    assert_eq!(built.report.wood_piles.random, rows.len());
    let along = {
        let length = dist(from, to);
        ((to.0 - from.0) / length, (to.1 - from.1) / length)
    };
    let mut sides = [0, 0];
    for row in rows.values() {
        assert!((2..=5).contains(&row.len()), "{}", row.len());
        for o in row {
            let x = world(o, (1.0, 0.0));
            assert!((x.0 * along.1 - x.1 * along.0).abs() < 1e-6, "parallel");
            let c = outline(o);
            // the track is straight and longer than the row: a corner is the nearest point
            let near = c
                .iter()
                .map(|&p| from_segment(p, from, to))
                .fold(f64::MAX, f64::min)
                - 2.0;
            assert!((near - 1.0).abs() < 0.01, "{near}");
            let left = along.0 * (o.at.1 - from.1) - along.1 * (o.at.0 - from.0) > 0.0;
            sides[usize::from(left)] += 1;
        }
        for pair in row.windows(2) {
            assert!((dist(pair[0].at, pair[1].at) - 2.5).abs() < 0.1);
        }
    }
    assert!(sides[0] > 0 && sides[1] > 0, "{sides:?}");
    let all: Vec<_> = rows.values().collect();
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            for p in *a {
                assert!(b.iter().all(|q| dist(p.at, q.at) >= 150.0));
            }
        }
    }
}

#[test]
fn piles_need_an_unpaved_road_with_forest_on_both_sides() {
    let count = |w: &mut World| {
        w.densities(only(PILES));
        of(&w.build(), ObjectKind::WoodPile).len()
    };
    let (a, b) = ((0.0, 1000.0), (2048.0, 1000.0));
    let mut w = World::big();
    w.built_road(&[a, b], 2.0, false);
    assert_eq!(count(&mut w), 0, "paved");
    let mut w = World::big();
    w.track(a, b);
    w.forest(|_, y| y < 1000.0);
    assert_eq!(count(&mut w), 0, "forest on one side");
    w.forest(|_, y| !(1000.0..1030.0).contains(&y));
    assert_eq!(count(&mut w), 0, "forest more than 20 m away");
    w.forest(|_, y| !(1000.0..1015.0).contains(&y));
    assert!(count(&mut w) > 0);
    // a bridge is no place for a row
    let mut w = World::big();
    w.track(a, b);
    w.keep(
        KeepKind::Deck,
        Outline::Ring {
            outer: vec![
                (0.0, 998.0),
                (2048.0, 998.0),
                (2048.0, 1002.0),
                (0.0, 1002.0),
            ],
            holes: Vec::new(),
        },
    );
    assert_eq!(count(&mut w), 0, "on a deck");
}

#[test]
fn a_row_on_a_bent_road_stays_within_1_to_4_m() {
    let mut w = World::big();
    // a zigzag: bends of 90 degrees every 14 m
    let line: Vec<(f64, f64)> = (0..200)
        .map(|i| (f64::from(i) * 10.0, 1000.0 + f64::from(i % 2) * 10.0))
        .collect();
    w.built_road(&line, 2.0, true);
    w.densities(only(PILES));
    let built = w.build();
    let piles = of(&built, ObjectKind::WoodPile);
    assert!(!piles.is_empty(), "{:?}", w.project.forest_objects);
    for o in piles {
        let gap = outline(o)
            .iter()
            .flat_map(|&p| line.windows(2).map(move |s| from_segment(p, s[0], s[1])))
            .fold(f64::MAX, f64::min)
            - 2.0;
        assert!((1.0 - 1e-6..=4.0 + 1e-6).contains(&gap), "{gap}");
    }
}

#[test]
fn a_row_that_does_not_fit_is_shorter_never_1() {
    let mut w = World::big();
    w.track((0.0, 1000.0), (2048.0, 1000.0));
    // lots that leave 6 m of every 40 m: room for 2 piles, not for 3; also at the map's west edge
    for i in -1..52 {
        let x = f64::from(i) * 40.0;
        for (low, high) in [(975.0, 997.0), (1003.0, 1025.0)] {
            w.keep(
                KeepKind::Lot,
                Outline::Ring {
                    outer: vec![
                        (x + 8.5, low),
                        (x + 40.0, low),
                        (x + 40.0, high),
                        (x + 8.5, high),
                    ],
                    holes: Vec::new(),
                },
            );
        }
    }
    w.densities(only(PILES));
    let built = w.build();
    let rows = rows(&built);
    assert!(!rows.is_empty());
    for row in rows.values() {
        assert_eq!(row.len(), 2, "{row:?}");
    }
    assert!(built.report.wood_piles.random < built.report.wood_piles.wanted);
    // room for one pile only
    for shape in &mut w.surroundings.kept {
        if let Outline::Ring { outer, .. } = &mut shape.outline {
            for p in outer {
                if (p.0 % 40.0 - 8.5).abs() < 1e-9 {
                    p.0 -= 2.0;
                }
            }
        }
    }
    assert!(
        of(&w.build(), ObjectKind::WoodPile).is_empty(),
        "{:?}",
        w.project.forest_objects
    );
}

#[test]
fn traps_and_anthills_only_among_conifers() {
    let mut w = World::big();
    w.conifer = |at| if at.0 < 1024.0 { 0.5 } else { 0.49 };
    w.densities([0.0, 0.0, 0.0, 0.0, 50.0, 50.0]);
    let built = w.build();
    let (traps, hills) = (
        of(&built, ObjectKind::Trap),
        of(&built, ObjectKind::Anthill),
    );
    assert!(traps.len() > 20 && hills.len() > 20, "{:?}", built.report);
    for o in traps.iter().chain(&hills) {
        assert!(o.at.0 < 1024.0, "{:?}", o.at);
    }
    let models: std::collections::BTreeSet<_> = traps.iter().map(|o| o.model.path).collect();
    assert_eq!(models.len(), 3);
    // groups of 1 to 3 within 25 m, the hills counted
    let mut groups: BTreeMap<(&str, u32), Vec<&ForestObject>> = BTreeMap::new();
    for o in &hills {
        groups
            .entry((&o.id.feature, o.id.slot / 4))
            .or_default()
            .push(o);
    }
    assert!(groups.values().any(|g| g.len() == 1));
    assert!(groups.values().any(|g| g.len() > 1));
    for g in groups.values() {
        assert!(g.len() <= 3);
        assert!(g.iter().all(|a| g.iter().all(|b| dist(a.at, b.at) <= 25.0)));
    }
    assert_eq!(built.report.anthill.random, hills.len());
    // 1024 m by 2048 m of 2048 m by 2048 m of forest: the number is the forest's, not the conifers'
    assert_eq!(built.report.anthill.wanted, 210);
}

#[test]
fn racks_keep_off_roads_and_decks_and_so_do_stands() {
    let mut w = World::big();
    w.densities(only(RACKS));
    w.road((0.0, 500.0), (2048.0, 500.0), 3.0);
    let deck = |x0: f64, x1: f64| Outline::Ring {
        outer: vec![(x0, 0.0), (x1, 0.0), (x1, 2048.0), (x0, 2048.0)],
        holes: Vec::new(),
    };
    // a deck over all of the west half, so that its edges alone do not count
    w.keep(KeepKind::Deck, deck(0.0, 1024.0));
    let built = w.build();
    let racks = of(&built, ObjectKind::Rack);
    assert!(racks.len() > 20);
    for o in racks {
        assert!(o.at.0 >= 1034.0, "{:?}", o.at);
        assert!((o.at.1 - 500.0).abs() >= 13.0, "{:?}", o.at);
    }
    // decks every 20 m: no place is 10 m from all of them
    let mut w = World::big();
    w.densities(only(RACKS));
    for i in 0..103 {
        let x = f64::from(i) * 20.0;
        w.keep(KeepKind::Deck, deck(x, x + 2.0));
    }
    assert!(
        of(&w.build(), ObjectKind::Rack).is_empty(),
        "{:?}",
        w.project.forest_objects
    );
    // the deck is 1 m from the forest edge, as the road of `a_stand_keeps_10_m_from_a_road`
    let mut w = forest_line();
    w.keep(KeepKind::Deck, deck(MID.0 + 1.0, MID.0 + 5.0));
    assert_eq!(w.stands(50.0).objects.len(), 0);
}

/// The rows of 2 piles and the longer ones.
fn short_and_long(rows: &BTreeMap<(String, u32), Vec<&ForestObject>>) -> (usize, usize) {
    let short = rows.values().filter(|r| r.len() == 2).count();
    (short, rows.len() - short)
}

#[test]
fn rows_on_curved_tracks_stand_on_both_sides_and_are_mostly_3_or_longer() {
    let mut w = World::big();
    let centre = (1024.0, 1024.0);
    // rings, as a track that bends the whole way: a straight row on the inner side comes nearer at its ends
    let radii = [100.0, 250.0, 400.0, 550.0, 700.0, 850.0];
    let rings: Vec<Vec<(f64, f64)>> = radii
        .iter()
        .map(|&r| {
            #[expect(clippy::cast_sign_loss, reason = "a small positive number")]
            let n = (std::f64::consts::TAU * r / 5.0).ceil() as u32;
            (0..=n)
                .map(|i| {
                    let a = f64::from(i) / f64::from(n) * std::f64::consts::TAU;
                    (centre.0 + r * a.cos(), centre.1 + r * a.sin())
                })
                .collect()
        })
        .collect();
    for ring in &rings {
        w.built_road(ring, 2.0, true);
    }
    w.densities(only(PILES));
    let built = w.build();
    let rows = rows(&built);
    let (mut inside, mut outside) = (0, 0);
    for row in rows.values() {
        let from_centre = dist(row[0].at, centre);
        let r = radii
            .into_iter()
            .min_by(|a, b| (a - from_centre).abs().total_cmp(&(b - from_centre).abs()))
            .expect("a ring");
        if from_centre < r {
            inside += 1;
        } else {
            outside += 1;
        }
        for o in row {
            let gap = outline(o)
                .iter()
                .flat_map(|&p| {
                    rings
                        .iter()
                        .flat_map(move |l| l.windows(2).map(move |s| from_segment(p, s[0], s[1])))
                })
                .fold(f64::MAX, f64::min)
                - 2.0;
            assert!((1.0 - 1e-6..=4.0 + 1e-6).contains(&gap), "{gap}");
        }
        for pair in row.windows(2) {
            assert!((dist(pair[0].at, pair[1].at) - 2.5).abs() < 0.1);
        }
    }
    assert!(inside * 3 >= outside, "{inside} inside, {outside} outside");
    let (short, long) = short_and_long(&rows);
    assert!(long >= 2 * short, "{short} of 2, {long} longer");
}

#[test]
fn a_place_with_room_for_the_whole_row_comes_first() {
    let mut w = World::big();
    let tracks: Vec<f64> = (1..10).map(|i| f64::from(i) * 200.0).collect();
    // lots that leave 16 m of every 40 m: many places hold 2 piles only, many hold the whole row
    for &y in &tracks {
        w.track((0.0, y), (2048.0, y));
        for i in -1..52 {
            let x = f64::from(i) * 40.0;
            for (low, high) in [(y - 25.0, y - 3.0), (y + 3.0, y + 25.0)] {
                w.keep(
                    KeepKind::Lot,
                    Outline::Ring {
                        outer: vec![
                            (x + 16.0, low),
                            (x + 40.0, low),
                            (x + 40.0, high),
                            (x + 16.0, high),
                        ],
                        holes: Vec::new(),
                    },
                );
            }
        }
    }
    w.densities(only(PILES));
    w.project.forest_objects.wood_piles = 10.0;
    let built = w.build();
    let rows = rows(&built);
    assert_eq!(rows.len(), built.report.wood_piles.wanted);
    let (short, long) = short_and_long(&rows);
    assert!(long >= 2 * short, "{short} of 2, {long} longer");
}

#[test]
fn a_cut_row_keeps_the_slots_of_the_drawn_row() {
    let mut w = World::big();
    // a track of 1 cm: every row has its middle there
    w.track((1000.0, 1000.0), (1000.01, 1000.0));
    // what ends 3 m west of it is in the way of the first pile of every row, of the first two of 4 and 5
    w.keep(
        KeepKind::Lot,
        Outline::Ring {
            outer: vec![
                (900.0, 970.0),
                (997.0, 970.0),
                (997.0, 1030.0),
                (900.0, 1030.0),
            ],
            holes: Vec::new(),
        },
    );
    w.densities(only(PILES));
    let built = w.build();
    let rows = rows(&built);
    assert_eq!(rows.len(), 1, "{rows:?}");
    for row in rows.values() {
        let slots: Vec<u32> = row.iter().map(|o| o.id.slot % 8).collect();
        assert!(slots[0] >= 1, "{slots:?}");
        // the end of the row fits, so the last pile gives the length that was drawn
        let length = slots.last().expect("a pile") + 1;
        for (o, slot) in row.iter().zip(slots) {
            let x = 1000.0 + (f64::from(slot) - f64::from(length - 1) / 2.0) * 2.5;
            assert!((o.at.0 - x).abs() < 0.02, "slot {slot} at {:?}", o.at);
        }
    }
}

#[test]
fn a_row_is_set_out_past_what_stands_beside_the_track() {
    let piles = |beside: Option<f64>| {
        let mut w = World::big();
        w.track((0.0, 1000.0), (2048.0, 1000.0));
        if let Some(width) = beside {
            for (low, high) in [(998.0 - width, 998.0), (1002.0, 1002.0 + width)] {
                w.keep(
                    KeepKind::Lot,
                    Outline::Ring {
                        outer: vec![(0.0, low), (2048.0, low), (2048.0, high), (0.0, high)],
                        holes: Vec::new(),
                    },
                );
            }
        }
        w.densities(only(PILES));
        of(&w.build(), ObjectKind::WoodPile)
            .into_iter()
            .map(|o| (o.id.clone(), o.at))
            .collect::<Vec<_>>()
    };
    let free = piles(None);
    assert_ne!(free, Vec::new());
    // a strip this wide from the road's edge needs a row this much further out than 1 m
    for (width, out) in [(0.4, 0.5), (0.9, 1.0), (1.4, 1.5)] {
        let set = piles(Some(width));
        assert_eq!(set.len(), free.len(), "no row is shortened");
        for ((id, at), (free_id, free_at)) in set.iter().zip(&free) {
            assert_eq!(id, free_id);
            assert!((at.0 - free_at.0).abs() < 1e-9);
            let further = (at.1 - 1000.0).abs() - (free_at.1 - 1000.0).abs();
            assert!((further - out).abs() < 1e-9, "{width}: {further}");
        }
    }
}

#[test]
fn no_two_objects_touch() {
    let mut w = clearings();
    w.road((0.0, 1000.0), (2048.0, 1000.0), 3.0);
    w.track((500.0, 0.0), (500.0, 2048.0));
    w.track((1500.0, 0.0), (1500.0, 2048.0));
    w.densities([50.0; 6]);
    let built = w.build();
    for kind in [
        ObjectKind::Stand,
        ObjectKind::Shack,
        ObjectKind::Rack,
        ObjectKind::WoodPile,
        ObjectKind::Trap,
        ObjectKind::Anthill,
    ] {
        assert!(!of(&built, kind).is_empty(), "{kind:?}");
    }
    let row = |o: &ForestObject| {
        (o.model.kind == ObjectKind::WoodPile).then(|| (o.id.feature.clone(), o.id.slot / 8))
    };
    for (i, a) in built.objects.iter().enumerate() {
        for b in &built.objects[i + 1..] {
            if row(a).is_some() && row(a) == row(b) {
                continue;
            }
            assert_ne!(a.id, b.id);
            let apart = apart(&outline(a), &outline(b));
            assert!(apart >= 1.0 - 1e-6, "{apart}: {a:?} {b:?}");
        }
    }
    assert_eq!(built, w.build(), "the same seed gives the same");
}

/// The distance between two convex outlines, 0 where they meet.
fn apart(first: &[(f64, f64); 4], second: &[(f64, f64); 4]) -> f64 {
    let side = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let holds = |ring: &[(f64, f64); 4], c: (f64, f64)| {
        let sides: Vec<f64> = (0..4)
            .map(|i| side(ring[i], ring[(i + 1) % 4], c))
            .collect();
        sides.iter().all(|&s| s > 0.0) || sides.iter().all(|&s| s < 0.0)
    };
    let mut least = f64::MAX;
    for (one, other) in [(first, second), (second, first)] {
        for &c in one {
            if holds(other, c) {
                return 0.0;
            }
            for i in 0..4 {
                least = least.min(from_segment(c, other[i], other[(i + 1) % 4]));
            }
        }
    }
    for i in 0..4 {
        for j in 0..4 {
            let (from, to) = (first[i], first[(i + 1) % 4]);
            let (low, high) = (second[j], second[(j + 1) % 4]);
            if side(from, to, low) * side(from, to, high) < 0.0
                && side(low, high, from) * side(low, high, to) < 0.0
            {
                return 0.0;
            }
        }
    }
    least
}

#[test]
fn under_a_power_line_no_stand_and_no_shack() {
    let mut w = clearings();
    w.road((0.0, 1000.0), (2048.0, 1000.0), 3.0);
    w.track((500.0, 0.0), (500.0, 2048.0));
    for i in 0..205 {
        let y = f64::from(i) * 10.0 + 5.0;
        w.keep(
            KeepKind::PowerLine,
            Outline::Strip {
                line: vec![(0.0, y), (2048.0, y)],
                half_m: 0.0,
            },
        );
    }
    w.densities([50.0; 6]);
    let built = w.build();
    assert!(
        of(&built, ObjectKind::Stand).is_empty(),
        "{:?}",
        w.project.forest_objects
    );
    assert!(
        of(&built, ObjectKind::Shack).is_empty(),
        "{:?}",
        w.project.forest_objects
    );
    assert!(
        !of(&built, ObjectKind::Rack).is_empty(),
        "{:?}",
        w.project.forest_objects
    );
    assert!(
        !of(&built, ObjectKind::Trap).is_empty(),
        "{:?}",
        w.project.forest_objects
    );
    assert!(
        !of(&built, ObjectKind::WoodPile).is_empty(),
        "{:?}",
        built.report
    );
    assert!(
        !of(&built, ObjectKind::Anthill).is_empty(),
        "{:?}",
        w.project.forest_objects
    );
}

#[test]
fn density_0_places_none_but_the_mapped() {
    let mut w = World::big();
    w.track((0.0, 700.0), (2048.0, 700.0));
    w.stand((1000.0, 700.0));
    w.feeding((300.0, 300.0));
    // nowhere to go
    let lot = vec![
        (1480.0, 1480.0),
        (1560.0, 1480.0),
        (1560.0, 1560.0),
        (1480.0, 1560.0),
    ];
    w.keep(
        KeepKind::Lot,
        Outline::Ring {
            outer: lot,
            holes: Vec::new(),
        },
    );
    w.feeding((1520.0, 1520.0));
    w.densities([0.0; 6]);
    let built = w.build();
    assert_eq!(built.objects.len(), 2, "{:?}", built.objects);
    assert_eq!(built.left_out.len(), 1);
    let r = built.report;
    let numbers =
        |k: naves_core::forestry::KindReport| [k.mapped, k.random, k.wanted, k.moved, k.left_out];
    assert_eq!(numbers(r.hunting_stand), [1, 0, 0, 1, 0]);
    assert_eq!(numbers(r.feed_shack), [1, 0, 0, 0, 0]);
    assert_eq!(numbers(r.feed_rack), [0, 0, 0, 0, 1]);
    assert_eq!(numbers(r.wood_piles), [0; 5]);
    let json = serde_json::to_value(r).expect("json");
    assert_eq!(json["hunting_stand"]["moved"], 1);

    // mapped shacks count against the shack number
    w.densities([0.0, 1.2, 0.0, 0.0, 0.0, 0.0]);
    let r = w.build().report;
    assert_eq!(r.feed_shack.wanted, 4, "1.2 per km2 of 4.19 km2, less one");
}

#[test]
fn a_map_without_forest_places_nothing() {
    let mut w = World::big();
    w.forest(|_, _| false);
    w.track((0.0, 700.0), (2048.0, 700.0));
    w.densities([50.0; 6]);
    let built = w.build();
    assert!(built.objects.is_empty(), "{:?}", built.objects);
    assert_eq!(
        built.report,
        naves_core::forestry::ForestryReport::default()
    );
}

#[test]
fn a_row_does_not_reach_beside_a_bridge() {
    let mut w = World::big();
    w.track((0.0, 1000.0), (2048.0, 1000.0));
    // decks of 100 m in every 140 m: many rows have their anchor just before one
    let decks: Vec<(f64, f64)> = (0..14)
        .map(|i| (f64::from(i) * 140.0 + 40.0, f64::from(i) * 140.0 + 140.0))
        .collect();
    for &(x0, x1) in &decks {
        w.keep(
            KeepKind::Deck,
            Outline::Ring {
                outer: vec![(x0, 998.0), (x1, 998.0), (x1, 1002.0), (x0, 1002.0)],
                holes: Vec::new(),
            },
        );
    }
    w.densities(only(PILES));
    for seed in 0..8 {
        w.project.vegetation.seed = seed;
        let built = w.build();
        for o in of(&built, ObjectKind::WoodPile) {
            let xs = outline(o).map(|c| c.0);
            let low = xs.into_iter().fold(f64::MAX, f64::min);
            let high = xs.into_iter().fold(f64::MIN, f64::max);
            for &(x0, x1) in &decks {
                assert!(high < x0 || low > x1, "{low}..{high} beside {x0}..{x1}");
            }
        }
    }
}

#[test]
fn a_row_is_measured_from_the_road_where_it_stands() {
    let mut w = World::big();
    w.track((0.0, 1000.0), (2048.0, 1000.0));
    // a wider piece elsewhere, a bridge say, makes the width of the whole line larger
    w.surroundings.lines[0].half_width_m = 6.0;
    w.densities(only(PILES));
    let built = w.build();
    let piles = of(&built, ObjectKind::WoodPile);
    assert!(!piles.is_empty(), "{:?}", built.report);
    for o in piles {
        let near = outline(o)
            .iter()
            .map(|c| (c.1 - 1000.0).abs())
            .fold(f64::MAX, f64::min)
            - 2.0;
        assert!((near - 1.0).abs() < 0.01, "{near}");
    }
}

#[test]
fn a_shack_takes_a_road_bridge_but_no_rail_bridge_as_its_road() {
    let deck = Outline::Strip {
        line: vec![(0.0, 1000.0), (2048.0, 1000.0)],
        half_m: 3.0,
    };
    let mut w = World::big();
    w.keep(KeepKind::Deck, deck.clone());
    w.densities(only(SHACKS));
    let built = w.build();
    assert!(
        of(&built, ObjectKind::Shack).is_empty(),
        "a rail bridge: {:?}",
        built.report
    );
    // a road bridge has the line of its road
    w.surroundings.lines.push(BuiltLine {
        id: "osm/way/1".to_owned(),
        kind: LineKind::Road,
        original: vec![(0.0, 1000.0), (2048.0, 1000.0)],
        built: vec![vec![(0.0, 1000.0), (2048.0, 1000.0)]],
        half_width_m: 3.0,
        unpaved: false,
        main: false,
    });
    let built = w.build();
    let shacks = of(&built, ObjectKind::Shack);
    assert!(!shacks.is_empty(), "{:?}", built.report);
    for o in shacks {
        let to_road = (0.0, (1000.0 - o.at.1).signum());
        assert!(angle_deg(ladder(o), to_road) < 1.0, "{o:?}");
    }
}

#[test]
fn another_kinds_density_moves_nothing_that_is_chosen_again() {
    let mut w = clearings();
    w.road((0.0, 1000.0), (2048.0, 1000.0), 3.0);
    w.track((500.0, 0.0), (500.0, 2048.0));
    w.densities([50.0; 6]);
    let before = w.build().objects;
    for changed in [STANDS, RACKS] {
        let mut densities = [50.0; 6];
        densities[changed] = 2.0;
        w.densities(densities);
        let after = w.build().objects;
        let mut both: BTreeMap<&str, usize> = BTreeMap::new();
        for a in &after {
            if let Some(b) = before.iter().find(|b| b.id == a.id) {
                assert_eq!(a, b);
                *both.entry(a.model.path).or_default() += 1;
            }
        }
        assert!(both.len() > 5, "{both:?}");
    }
}

// The user's edits (design 5.7).

const FOREIGN: &str = "dz\\structures\\residential\\misc\\misc_bench.p3d";

/// A forest world without random objects.
fn edit_world() -> World {
    let mut w = World::new();
    w.densities([0.0; 6]);
    w
}

fn node_id(node: i64) -> ObjectId {
    forest_id(&format!("node/{node}"), 0)
}

fn forest_id(feature: &str, slot: u32) -> ObjectId {
    ObjectId {
        preset: "forest".to_owned(),
        feature: feature.to_owned(),
        slot,
    }
}

/// An edit of `id` that was made for `model` at `at`, unturned.
fn pinned(id: ObjectId, model: &ForestModel, at: (f64, f64), edit: Override) -> PinnedEdit {
    PinnedEdit {
        id,
        generated_model: model.path.to_owned(),
        generated_at: at,
        generated_yaw: 0.0,
        edit,
    }
}

fn moved(at: (f64, f64), yaw: f64) -> Override {
    Override::Moved {
        x: at.0,
        y: at.1,
        yaw,
    }
}

fn replaced(model: &str) -> Override {
    Override::Replaced {
        model: model.to_owned(),
    }
}

fn apply(w: &World, edits: &[PinnedEdit]) -> EditedForest {
    let mut built = w.build();
    apply_forest_edits(&mut built, edits, &w.heightmap)
}

/// The object, zero and tilt at `i`, after checking that the three lists are in step.
fn at_index(edited: &EditedForest, i: usize) -> (&PlacedObject, f32, Tilt) {
    let o = &edited.objects;
    assert_eq!(o.zeros_m.len(), o.objects.len());
    assert_eq!(o.tilts.len(), o.objects.len());
    (&o.objects[i], o.zeros_m[i], o.tilts[i])
}

fn only_one(edited: &EditedForest) -> (&PlacedObject, f32, Tilt) {
    assert_eq!(edited.objects.objects.len(), 1, "{:?}", edited.objects);
    at_index(edited, 0)
}

fn mask_of(kept: &[KeptShape]) -> ExclusionMask {
    ExclusionMask::new(
        &Surroundings {
            lines: Vec::new(),
            kept: kept.to_vec(),
        },
        MAP,
    )
}

fn close(a: (f64, f64), b: (f64, f64)) -> bool {
    dist(a, b) < 1e-9
}

/// A world on a slope with one mapped stand in the middle.
fn sloped_stand() -> (World, ForestObject, ObjectId) {
    let mut w = edit_world();
    w.base = plane(5.0);
    w.heightmap = plane(5.0);
    let node = w.stand(MID);
    let built = w.build();
    assert_eq!(built.objects.len(), 1);
    (w, built.objects[0].clone(), node_id(node))
}

#[test]
fn without_edits_every_object_stays_as_built() {
    let (w, stand, id) = sloped_stand();
    let edited = apply(&w, &[]);
    let (o, zero, tilt) = only_one(&edited);
    assert_eq!(o.id, Some(id));
    assert_eq!(o.model, stand.model.path);
    assert!(close((o.x, o.y), stand.at));
    assert!((o.yaw - stand.yaw).abs() < 1e-9);
    assert!((o.scale - 1.0).abs() < 1e-9);
    assert!((f64::from(zero) - stand.seat.zero_m).abs() < 1e-4);
    assert_eq!(tilt, stand.seat.tilt);
    assert_eq!(edited.kept, kept_free(&stand));
    assert!(edited.orphans.is_empty() && edited.applied.is_empty());
}

#[test]
fn a_moved_stand_takes_the_ground_of_its_new_place() {
    let (w, stand, id) = sloped_stand();
    let to = (stand.at.0 + 50.0, stand.at.1);
    let edit = pinned(id.clone(), stand.model, stand.at, moved(to, stand.yaw));
    let edited = apply(&w, &[edit]);
    let (o, zero, _) = only_one(&edited);
    assert!(close((o.x, o.y), to));
    let seat = seat_of(stand.model, to, stand.yaw, &w.heightmap);
    assert!((f64::from(zero) - seat.zero_m).abs() < 1e-4);
    assert!(f64::from(zero) - stand.seat.zero_m > 3.0);
    assert_eq!(edited.applied, [id]);
    let mask = mask_of(&edited.kept);
    assert!(mask.blocked(to, Form::Tree));
    assert!(!mask.blocked((stand.at.0 - 5.0, stand.at.1), Form::Bush));
}

#[test]
fn a_moved_object_stands_where_the_user_put_it_whatever_the_rules_say() {
    let mut w = edit_world();
    w.road((0.0, 300.0), (MAP, 300.0), 3.0);
    let node = w.stand(MID);
    let stand = w.build().objects[0].clone();
    let edit = pinned(
        node_id(node),
        stand.model,
        stand.at,
        moved((100.0, 300.0), 1.25),
    );
    let edited = apply(&w, &[edit]);
    let (o, _, _) = only_one(&edited);
    assert!(close((o.x, o.y), (100.0, 300.0)));
    assert!((o.yaw - 1.25).abs() < 1e-12);
}

#[test]
fn a_turned_shack_is_seated_anew() {
    let mut w = edit_world();
    let node = w.feeding(MID);
    let shack = w.build().objects[0].clone();
    assert_eq!(shack.model.kind, ObjectKind::Shack);
    let yaw = shack.yaw + std::f64::consts::FRAC_PI_2;
    let edit = pinned(node_id(node), shack.model, shack.at, moved(shack.at, yaw));
    // the finished terrain is steep, so that the turn moves the corners
    let steep = plane(20.0);
    let edited = apply_forest_edits(&mut w.build(), &[edit], &steep);
    let (o, zero, _) = only_one(&edited);
    assert!((o.yaw - yaw).abs() < 1e-12);
    let seat = seat_of(shack.model, shack.at, yaw, &steep);
    assert!((f64::from(zero) - seat.zero_m).abs() < 1e-4);
    let unturned = seat_of(shack.model, shack.at, shack.yaw, &steep);
    assert!((f64::from(zero) - unturned.zero_m).abs() > 0.05);
    let turned = ForestObject { yaw, seat, ..shack };
    assert_eq!(edited.kept, kept_free(&turned));
}

#[test]
fn a_deleted_one_keeps_nothing_free_and_is_not_replaced() {
    let mut w = World::big();
    w.densities(only(2));
    let built = w.build();
    let gone = built.objects[0].clone();
    let edit = pinned(gone.id.clone(), gone.model, gone.at, Override::Deleted);
    let edited = apply(&w, &[edit]);
    assert_eq!(edited.objects.objects.len(), built.objects.len() - 1);
    assert!(
        edited
            .objects
            .objects
            .iter()
            .all(|o| o.id.as_ref() != Some(&gone.id))
    );
    assert!(!mask_of(&edited.kept).blocked(gone.at, Form::Tree));
    assert_eq!(edited.applied, [gone.id]);
    assert_eq!(edited.orphans.len(), 0);
}

#[test]
fn a_replacement_by_a_foreign_model_stands_on_its_zero() {
    let (w, stand, id) = sloped_stand();
    let mut edit = pinned(id.clone(), stand.model, stand.at, replaced(FOREIGN));
    edit.generated_yaw = stand.yaw;
    let edited = apply(&w, &[edit]);
    let (o, zero, tilt) = only_one(&edited);
    assert_eq!(o.model, FOREIGN);
    assert!(close((o.x, o.y), stand.at));
    assert!((o.yaw - stand.yaw).abs() < 1e-12);
    let ground = w.heightmap.sample_game(stand.at.0, stand.at.1);
    assert!((f64::from(zero) - ground).abs() < 1e-4);
    assert_eq!(tilt, Tilt::default());
    assert_eq!(edited.applied, [id]);
    let mask = mask_of(&edited.kept);
    for form in [Form::Tree, Form::Bush] {
        assert!(mask.blocked((stand.at.0 + 2.5, stand.at.1), form));
        assert!(!mask.blocked((stand.at.0 + 4.5, stand.at.1), form));
        // the view of the stand is gone
        assert!(!mask.blocked((stand.at.0 - 12.0, stand.at.1), form));
    }
}

#[test]
fn a_replacement_by_a_model_of_the_table_gets_its_seat_and_shapes() {
    let (w, stand, id) = sloped_stand();
    let other = FOREST_MODELS
        .iter()
        .find(|m| m.kind == ObjectKind::Stand && m.path != stand.model.path)
        .expect("there are two stands");
    let written = other.path.to_uppercase().replace('\\', "/");
    let mut edit = pinned(id, stand.model, stand.at, replaced(&written));
    edit.generated_yaw = stand.yaw;
    let edited = apply(&w, &[edit]);
    let (o, zero, _) = only_one(&edited);
    assert_eq!(o.model, written);
    let seat = seat_of(other, stand.at, stand.yaw, &w.heightmap);
    assert!((f64::from(zero) - seat.zero_m).abs() < 1e-4);
    let swapped = ForestObject {
        model: other,
        seat,
        ..stand
    };
    assert_eq!(edited.kept, kept_free(&swapped));
}

#[test]
fn an_edited_candidate_that_lost_stays() {
    let w = edit_world();
    let [stand, rack] = [model("misc_deerstand1"), model("misc_feedrack")];
    let lost = forest_id("hunting_stand:1:2", 15);
    let other = forest_id("feed_rack:0:3", 7);
    let mut first = pinned(
        lost.clone(),
        stand,
        (150.0, 300.0),
        moved((200.0, 210.0), 2.0),
    );
    first.generated_yaw = 0.5;
    let mut second = pinned(other.clone(), rack, (50.0, 400.0), replaced(FOREIGN));
    second.generated_yaw = 1.5;
    let gone = pinned(
        forest_id("anthill:2:2", 4),
        model("forest_anthill"),
        (300.0, 300.0),
        Override::Deleted,
    );
    let edited = apply(&w, &[first, second, gone.clone()]);
    assert_eq!(edited.objects.objects.len(), 2);
    let (a, _, _) = at_index(&edited, 0);
    assert_eq!(a.id.as_ref(), Some(&other));
    assert_eq!(a.model, FOREIGN);
    assert!(close((a.x, a.y), (50.0, 400.0)) && (a.yaw - 1.5).abs() < 1e-12);
    let (b, _, _) = at_index(&edited, 1);
    assert_eq!(b.id.as_ref(), Some(&lost));
    assert_eq!(b.model, stand.path);
    assert!(close((b.x, b.y), (200.0, 210.0)) && (b.yaw - 2.0).abs() < 1e-12);
    assert_eq!(edited.applied, [gone.id, other, lost]);
    assert_eq!(edited.orphans.len(), 0);
}

#[test]
fn a_mapped_one_that_is_gone_is_an_orphan() {
    let w = edit_world();
    let stand = model("misc_deerstand1");
    let moving = pinned(
        node_id(901),
        stand,
        (100.0, 100.0),
        moved((120.0, 130.0), 1.0),
    );
    let mut swapping = pinned(
        forest_id("way/902", 0),
        stand,
        (200.0, 100.0),
        replaced(FOREIGN),
    );
    swapping.generated_yaw = 0.75;
    let deleting = pinned(
        forest_id("relation/903", 0),
        stand,
        (300.0, 100.0),
        Override::Deleted,
    );
    let unknown = pinned(
        forest_id("something", 0),
        stand,
        (400.0, 100.0),
        moved((400.0, 120.0), 0.0),
    );
    let edited = apply(&w, &[moving, swapping, deleting, unknown]);
    assert_eq!(edited.applied.len(), 0);
    let orphans: Vec<(&str, (f64, f64))> = edited
        .orphans
        .iter()
        .map(|o| (o.id.feature.as_str(), o.at))
        .collect();
    assert_eq!(
        orphans,
        [
            ("node/901", (120.0, 130.0)),
            ("something", (400.0, 120.0)),
            ("way/902", (200.0, 100.0)),
        ]
    );
    // moved and replaced ones are kept as objects of their own, in the order of the edits' ids
    assert_eq!(edited.objects.objects.len(), 3);
    assert!(edited.objects.objects.iter().all(|o| o.id.is_none()));
    let (first, _, _) = at_index(&edited, 0);
    assert_eq!(first.model, stand.path);
    assert!(close((first.x, first.y), (120.0, 130.0)) && (first.yaw - 1.0).abs() < 1e-12);
    let (last, _, _) = at_index(&edited, 2);
    assert_eq!(last.model, FOREIGN);
    assert!(close((last.x, last.y), (200.0, 100.0)) && (last.yaw - 0.75).abs() < 1e-12);
    assert!(mask_of(&edited.kept).blocked((120.0, 130.0), Form::Tree));
}

#[test]
fn an_edit_of_a_left_out_one_is_no_orphan() {
    let mut w = edit_world();
    w.building((200.0, 200.0), (312.0, 312.0));
    let node = w.stand(MID);
    let stand = model("misc_deerstand1");
    let mut built = w.build();
    assert_eq!(built.left_out.len(), 1);
    let edit = pinned(node_id(node), stand, MID, moved((100.0, 100.0), 0.0));
    let edited = apply_forest_edits(&mut built, &[edit], &w.heightmap);
    let (o, _, _) = only_one(&edited);
    assert_eq!(o.id, Some(node_id(node)));
    assert_eq!(edited.orphans.len(), 0);
    assert_eq!(edited.applied, [node_id(node)]);
    // it stands now, so there is no finding about it
    assert_eq!(built.left_out.len(), 0);
    assert_eq!(built.report.hunting_stand.left_out, 0);

    let mut built = w.build();
    let edit = pinned(node_id(node), stand, MID, Override::Deleted);
    let edited = apply_forest_edits(&mut built, &[edit], &w.heightmap);
    assert!(edited.objects.objects.is_empty() && edited.orphans.is_empty());
    assert_eq!(edited.applied, [node_id(node)]);
    assert_eq!(built.left_out.len(), 0);
}

#[test]
fn an_edit_outside_the_map_is_not_built() {
    let (w, stand, id) = sloped_stand();
    let out = (MAP + 1.0, 100.0);
    let edit = pinned(id.clone(), stand.model, stand.at, moved(out, 0.0));
    let lost = pinned(
        forest_id("hunting_stand:9:9", 0),
        stand.model,
        (-5.0, 100.0),
        replaced(FOREIGN),
    );
    let gone = pinned(
        node_id(999),
        stand.model,
        (50.0, 50.0),
        moved((10.0, -1.0), 0.0),
    );
    let edited = apply(&w, &[edit, lost.clone(), gone]);
    assert_eq!(edited.objects.objects.len(), 0);
    assert!(edited.objects.zeros_m.is_empty() && edited.objects.tilts.is_empty());
    assert!(edited.kept.is_empty() && edited.applied.is_empty());
    let orphans: Vec<(&ObjectId, (f64, f64))> =
        edited.orphans.iter().map(|o| (&o.id, o.at)).collect();
    assert_eq!(
        orphans,
        [
            (&lost.id, (-5.0, 100.0)),
            (&id, out),
            (&node_id(999), (10.0, -1.0)),
        ]
    );
}

#[test]
fn numbers_that_are_not_finite_build_nothing() {
    let (w, stand, id) = sloped_stand();
    let nowhere = pinned(
        id.clone(),
        stand.model,
        stand.at,
        moved((f64::NAN, 1.0), 0.0),
    );
    let mut turned = pinned(
        forest_id("feed_rack:0:0", 0),
        stand.model,
        (10.0, 10.0),
        replaced(FOREIGN),
    );
    turned.generated_yaw = f64::INFINITY;
    let lost = pinned(
        node_id(999),
        stand.model,
        (f64::NAN, f64::NAN),
        replaced(FOREIGN),
    );
    let edited = apply(&w, &[nowhere, turned.clone(), lost]);
    assert!(edited.objects.objects.is_empty() && edited.applied.is_empty());
    assert_eq!(edited.kept.len(), 0);
    let orphans: Vec<(&ObjectId, (f64, f64))> =
        edited.orphans.iter().map(|o| (&o.id, o.at)).collect();
    assert_eq!(
        orphans,
        [
            (&turned.id, (10.0, 10.0)),
            (&id, stand.at),
            (&node_id(999), (0.0, 0.0)),
        ]
    );
}

#[test]
fn the_later_edit_wins_and_their_order_does_not_matter() {
    let mut w = edit_world();
    let (a, b) = (w.stand((100.0, 100.0)), w.stand((400.0, 400.0)));
    let built = w.build();
    let model = built.objects[0].model;
    let first = pinned(node_id(a), model, (100.0, 100.0), Override::Deleted);
    let second = pinned(
        node_id(a),
        model,
        (100.0, 100.0),
        moved((120.0, 100.0), 0.0),
    );
    let third = pinned(
        node_id(b),
        model,
        (400.0, 400.0),
        moved((410.0, 400.0), 0.0),
    );
    let mut other = third.clone();
    other.id.preset = "tree".to_owned();
    other.edit = Override::Deleted;
    let one = apply(
        &w,
        &[first.clone(), second.clone(), third.clone(), other.clone()],
    );
    let two = apply(&w, &[other, third, first, second]);
    assert_eq!(one, two);
    let places: Vec<(f64, f64)> = one.objects.objects.iter().map(|o| (o.x, o.y)).collect();
    assert_eq!(places, [(120.0, 100.0), (410.0, 400.0)]);
    assert_eq!(one.applied, [node_id(a), node_id(b)]);
}

/// A new road makes the build put a mapped stand elsewhere: the replacement stays where the user saw it.
#[test]
fn a_replacement_stays_where_the_edit_was_made() {
    let mut w = edit_world();
    let node = w.stand(MID);
    let seen = w.build().objects[0].clone();
    let mut edit = pinned(node_id(node), seen.model, seen.at, replaced(FOREIGN));
    edit.generated_yaw = seen.yaw;
    w.road((0.0, MID.1), (MAP, MID.1), 3.0);
    let relocated = w.build().objects[0].clone();
    assert!(dist(relocated.at, seen.at) > 1.0);
    let edited = apply(&w, &[edit]);
    let (o, _, _) = only_one(&edited);
    assert_eq!(o.id, Some(node_id(node)));
    assert!(close((o.x, o.y), seen.at));
    assert!((o.yaw - seen.yaw).abs() < 1e-12);
}

/// An edit that brings back what the build did not place counts it; one of an object that stands anyway does not.
#[test]
fn a_restored_object_is_counted() {
    let mut w = edit_world();
    w.building((200.0, 200.0), (312.0, 312.0));
    let node = w.stand(MID);
    let stand = model("misc_deerstand1");
    let there = moved((100.0, 100.0), 0.0);
    let back = pinned(node_id(node), stand, MID, there.clone());
    let candidate = |feature: &str, name: &str, slot: u32| {
        let id = forest_id(feature, slot);
        pinned(id, model(name), (50.0, 50.0), there.clone())
    };
    let edits = [
        back.clone(),
        candidate("hunting_stand:1:2", "misc_deerstand1", 15),
        // two piles of one row, and one of another
        candidate("wood_piles:1:1", "misc_woodpile_forest1", 8),
        candidate("wood_piles:1:1", "misc_woodpile_forest1", 9),
        candidate("wood_piles:1:1", "misc_woodpile_forest1", 16),
    ];
    let mut built = w.build();
    let before = built.report;
    assert_eq!(before.hunting_stand.left_out, 1);
    apply_forest_edits(&mut built, &edits, &w.heightmap);
    let after = built.report;
    assert_eq!(after.hunting_stand.left_out, 0);
    assert_eq!(after.hunting_stand.mapped, 1);
    assert_eq!(after.hunting_stand.random, 1);
    assert_eq!(after.wood_piles.random, 2);

    // a deletion places nothing
    let gone = PinnedEdit {
        edit: Override::Deleted,
        ..back
    };
    let mut built = w.build();
    apply_forest_edits(&mut built, &[gone], &w.heightmap);
    assert_eq!(built.report.hunting_stand.mapped, 0);

    // one that stands is not counted twice
    let (w, stand, id) = sloped_stand();
    let mut built = w.build();
    let before = built.report;
    let edit = pinned(id, stand.model, stand.at, there);
    apply_forest_edits(&mut built, &[edit], &w.heightmap);
    assert_eq!(built.report, before);
}
