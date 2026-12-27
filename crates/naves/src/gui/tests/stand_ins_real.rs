// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The boxes of a real project with the models of the game: pictures to look at, and how long a picture takes.
//!
//! ```text
//! NAVES_3D_PROJECT=<copy of the project> NAVES_3D_OUT=<folder for the pictures> XDG_CACHE_HOME=<folder> \
//!   cargo test -p naves --release boxes_of_a_real_project -- --ignored --nocapture
//! ```
//!
//! `examples/berchtesgaden/images/3d-view.png` is its picture `far`, scaled down from 1920 x 1080 to 1600 x 900.

#![expect(
    clippy::print_stdout,
    reason = "a developer check on real data: it reports what it measured"
)]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use dayzmake_core::render::Surface;
use egui::Key;
use egui_kittest::Harness;
use naves_core::edits::By;
use naves_core::edits::objects::{HeightMode, NewModel};
use naves_core::heightmap::Heightmap;
use naves_core::objects::PlacedObject;
use naves_core::render::MapLayer;
use naves_export::generate::Generated;
use naves_export::model_catalog::{Category, ModelCatalog, ModelInfo};
use naves_export::model_mesh::ModelScene;
use naves_render::{
    Camera, DVec3, Ground, Instance, LoadedModels, MIN_PIXELS, Marks, MeshError, ModelMesh,
    ModelTexture, ModelVertex, ObjectKey, ObjectSet, Objects, OffscreenRenderer, Scene,
    StandInKind, TRIANGLE_BUDGET, Terrain, Tiling, choose_models,
};

use super::gizmo_tool::{gizmo, take};
use super::place3d::{click, models};
use super::stand_ins::place;
use super::viewport3d::gpu;
use super::*;
use crate::gui::edit::EditState;
use crate::gui::edit::gizmo::{Axis, Eye, Handle};
use crate::gui::edit::hit::Target;
use crate::gui::models::Read;
use crate::gui::shortcuts::ToolId;
use crate::gui::viewport::gizmo::shapes;
use crate::gui::viewport::model_library::{MEMORY, ModelLibrary, ModelSource};
use crate::gui::viewport::stand_ins::{Catalogues, built, is_laid_on_the_ground};
use crate::gui::viewport::terrain::screen_of;
use crate::gui::viewport::{ViewFocus, WorldPoint, default_views};
use crate::gui::worker::{ModelsError, RoadsState};

const SIZE: (u32, u32) = (1920, 1080);

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("set {name}")))
}

/// Steps until `done`; a real project takes longer than the ones of the other tests.
fn wait(h: &mut Harness<'_, NavesApp>, what: &str, done: impl Fn(&NavesApp) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < 6 * crate::gui::testing::HANG_GUARD,
            "timed out: {what}"
        );
        h.step();
        std::thread::yield_now();
    }
    println!("{what}: {:.1} s", start.elapsed().as_secs_f64());
}

/// A camera at `eye` that looks at `target`.
fn look_at(eye: DVec3, target: DVec3) -> Camera {
    let d = (target - eye).normalize();
    Camera {
        eye,
        yaw: d.x.atan2(d.y),
        pitch: d.z.asin(),
        ..Camera::default()
    }
}

struct Shots {
    renderer: OffscreenRenderer,
    out: PathBuf,
}

/// What some pictures took, in milliseconds.
struct Took {
    median: f64,
    p99: f64,
    max: f64,
}

impl Took {
    /// Read off the sorted times.
    fn of(mut times: Vec<f64>) -> Took {
        times.sort_by(f64::total_cmp);
        let half = times.len() / 2;
        let near = times.len() * 99 / 100;
        Took {
            median: times.get(half).copied().unwrap_or(0.0),
            p99: times.get(near).copied().unwrap_or(0.0),
            max: times.last().copied().unwrap_or(0.0),
        }
    }
}

impl Shots {
    fn save(&mut self, scene: &Scene, camera: &Camera, name: &str) {
        let picture = self.renderer.render(scene, camera, SIZE).unwrap();
        picture.save(self.out.join(format!("{name}.png"))).unwrap();
        println!("{name}: {} boxes drawn", self.renderer.boxes_drawn());
    }

    /// Renders until the card holds every model of `scene`, so that the next picture shows them.
    fn settle(&mut self, scene: &Scene, camera: &Camera, size: (u32, u32)) {
        for _ in 0..40 {
            self.renderer.render(scene, camera, size).unwrap();
            if !self.renderer.is_sending_models() {
                return;
            }
        }
        panic!("the models of the scene do not reach the card");
    }

    /// The times of `runs` pictures of `size` from `camera` in milliseconds, after `warm_up` ones, the camera turning
    /// by `spin_deg` in each picture. With the copy back to the CPU, which the renderer always does.
    fn times(
        &mut self,
        scene: &Scene,
        camera: &Camera,
        size: (u32, u32),
        warm_up: u32,
        runs: u32,
        spin_deg: f64,
    ) -> Took {
        let mut times = Vec::new();
        for i in 0..warm_up.saturating_add(runs) {
            let turned = Camera {
                yaw: camera.yaw + (f64::from(i) * spin_deg).to_radians(),
                ..*camera
            };
            let start = Instant::now();
            self.renderer.render(scene, &turned, size).unwrap();
            if i >= warm_up {
                times.push(start.elapsed().as_secs_f64() * 1e3);
            }
        }
        Took::of(times)
    }
}

/// `count` boxes of the size of houses, spread evenly over the map.
fn scattered(count: u32, extent: f64, ground: impl Fn(f64, f64) -> f64) -> Vec<Instance> {
    let kinds = [
        StandInKind::Building,
        StandInKind::Plant,
        StandInKind::Prop,
        StandInKind::Bridge,
    ];
    (0..count)
        .map(|i| {
            // the additive recurrence of the plastic number covers a square evenly
            let at = |step: f64| (0.5 + f64::from(i) * step).fract() * extent;
            let (x, y) = (at(0.754_877_666_246_693), at(0.569_840_290_998_053));
            let (sin, cos) = f64::from(i).sin_cos();
            #[expect(clippy::cast_possible_truncation, reason = "metres of a map")]
            let row = |v: [f64; 4]| v.map(|v| v as f32);
            Instance {
                key: ObjectKey::Placed(u64::from(i) + 1),
                matrix: [
                    row([cos, -sin, 0.0, 0.0]),
                    row([0.0, 0.0, 1.0, 0.0]),
                    row([sin, cos, 0.0, 0.0]),
                    row([x, y, ground(x, y), 1.0]),
                ],
                bbox_min: [-4.0, 0.0, -5.0],
                bbox_max: [4.0, 6.0, 5.0],
                kind: kinds[i as usize % kinds.len()],
                lift: [0.0; 4],
                model: None,
            }
        })
        .collect()
}

/// How far the ground stands over the road parts of `scene` where every `step`-th vertex of it is drawn, at 81 points of
/// each part, sorted.
fn over_the_roads(scene: &Scene, cell: f64, step: u32) -> Vec<f64> {
    let side = cell * f64::from(step);
    let last = scene.terrain.extent_m();
    // two triangles per cell, split from north-west to south-east
    let drawn = |x: f64, y: f64| {
        let (u, v) = (x / side, y / side);
        let (left, south) = (u.floor(), v.floor());
        let (u, v) = (u - left, v - south);
        let at = |dx: f64, dy: f64| {
            let (x, y) = ((left + dx) * side, (south + dy) * side);
            scene.terrain.height(x.min(last), y.min(last))
        };
        let (north_west, south_east) = (at(0.0, 1.0), at(1.0, 0.0));
        if u + v <= 1.0 {
            let corner = at(0.0, 0.0);
            corner + (south_east - corner) * u + (north_west - corner) * v
        } else {
            let corner = at(1.0, 1.0);
            corner + (north_west - corner) * (1.0 - u) + (south_east - corner) * (1.0 - v)
        }
    };
    let mut over = Vec::new();
    let boxes = scene.objects.iter().flat_map(|s| s.objects.instances());
    for part in boxes.filter(|b| b.kind == StandInKind::Road) {
        let [_, _, _, _, first, left, across, right] = part.corners().unwrap();
        for i in 0..81_u32 {
            let (u, v) = (f64::from(i % 9) / 8.0, f64::from(i / 9) / 8.0);
            // the top is drawn as two triangles, too, split between its first corner and the one across
            let at = if v <= u {
                first + (right - first) * u + (across - right) * v
            } else {
                first + (left - first) * v + (across - left) * u
            };
            over.push(drawn(at.x, at.y) - at.z);
        }
    }
    over.sort_by(f64::total_cmp);
    over
}

/// Prints how long it takes to make the list of the objects of `generated`, and one of 100 000 of them: the boxes, and
/// with their tiles.
fn time_the_list(app: &NavesApp, generated: &Generated, terrain: &Terrain) {
    let ground = generated.heightmap.clone();
    let catalogues = Catalogues {
        roads: app.catalog.clone(),
        models: app.browser.shared().ok(),
    };
    let mut many = generated.clone();
    let count = 100_000;
    many.objects = generated
        .objects
        .iter()
        .cycle()
        .take(count)
        .cloned()
        .collect();
    many.heights = generated
        .heights
        .iter()
        .cycle()
        .take(count)
        .copied()
        .collect();
    many.pitches = generated
        .pitches
        .iter()
        .cycle()
        .take(count)
        .copied()
        .collect();
    many.rolls = generated
        .rolls
        .iter()
        .cycle()
        .take(count)
        .copied()
        .collect();
    for list in [generated, &many] {
        let mut times: Vec<[f64; 2]> = (0..5)
            .map(|_| {
                let start = Instant::now();
                let boxes = built(list, &BTreeSet::new(), &ground, &catalogues);
                let made = start.elapsed().as_secs_f64() * 1000.0;
                let objects = Objects::new(boxes, terrain);
                let all = start.elapsed().as_secs_f64() * 1000.0;
                assert_ne!(objects.instances().len(), 0);
                [made, all]
            })
            .collect();
        times.sort_by(|a, b| a[1].total_cmp(&b[1]));
        println!(
            "the list of {} objects: {:.1} ms, with its tiles {:.1} ms",
            list.objects.len(),
            times[2][0],
            times[2][1]
        );
    }
}

/// The project of `NAVES_3D_PROJECT` with the models of the installed game, in the 3D view on the Objects level with
/// the layers of the objects only.
fn open_in_3d() -> Harness<'static, NavesApp> {
    let dir = env_path("NAVES_3D_PROJECT");
    let app = NavesApp::open_locating(
        &dir,
        Box::new(|| crate::user_prefs::locate_tools().map_err(|e| e.to_string())),
        Box::new(|| crate::user_prefs::locate_game().map_err(ModelsError::from)),
    )
    .unwrap()
    .with_views(default_views(Some(gpu())));
    let mut h = state_harness(app);
    wait(&mut h, "the map", |a| {
        matches!(a.heightmap, HeightmapState::Ready(_))
    });
    wait(&mut h, "the edits", |a| {
        !matches!(a.edit, EditState::Loading)
    });
    wait(&mut h, "the models", |a| {
        a.catalog_job.is_none() && !a.browser.is_loading()
    });
    wait(&mut h, "the roads", |a| {
        !matches!(a.roads, RoadsState::Generating)
    });
    h.key_press_modifiers(egui::Modifiers::CTRL, Key::Tab);
    h.run_steps(3);
    h.key_press(Key::Num7);
    h.run_steps(3);
    let on = &mut h.state_mut().panel.on;
    on.clear();
    on.extend([MapLayer::Objects, MapLayer::Trees]);
    h
}

/// The busiest place of the road network that is well inside the map: where things stand best.
fn busiest_place(app: &NavesApp) -> (f64, f64) {
    let generated = app.generated_roads().expect("the roads are built");
    let extent = app.form.project.map_size_m();
    let inside = |v: f64| (0.2 * extent..0.8 * extent).contains(&v);
    let near = |x: f64, y: f64, r: f64| {
        let of = generated.objects.iter();
        of.filter(|o| (o.x - x).hypot(o.y - y) < r).count()
    };
    let candidates = generated.objects.iter().step_by(7);
    candidates
        .filter(|o| inside(o.x) && inside(o.y))
        .max_by_key(|o| near(o.x, o.y, 60.0))
        .map(|o| (o.x, o.y))
        .expect("a place inside the map")
}

#[test]
#[ignore = "needs DayZ"]
#[expect(clippy::too_many_lines, reason = "one walk through a real project")]
fn boxes_of_a_real_project() {
    let mut h = open_in_3d();
    let generated = h.state().generated_roads().expect("the roads are built");
    let count = generated.objects.len()
        + generated.vegetation.len()
        + generated.forestry.objects.len()
        + generated.rocks.objects.len();
    println!("{count} objects of the build, with the placed ones of an earlier run");

    // the busiest place of the network that is well inside the map
    let centre = busiest_place(h.state());
    let extent = h.state().form.project.map_size_m();
    let near = |x: f64, y: f64, r: f64| {
        let of = generated.objects.iter();
        of.filter(|o| (o.x - x).hypot(o.y - y) < r).count()
    };
    println!("the busiest place: {centre:?}");
    let models = {
        let read = h.state().browser.shared().expect("the models");
        let of = |part: &str| {
            let all = read.catalog.models();
            let found: Vec<String> = all
                .iter()
                .filter(|m| m.path.contains(part))
                .map(|m| m.path.clone())
                .collect();
            assert!(!found.is_empty(), "no model of {part}");
            found
        };
        [
            of("dz\\structures\\residential\\houses\\"),
            of("dz\\plants\\tree\\"),
            of("dz\\structures\\military\\"),
            of("dz\\structures\\furniture\\"),
        ]
    };
    // a spiral of things to see where the roads leave room
    let mut placed = 0_usize;
    for i in 0..400_u32 {
        let turn = f64::from(i) * 2.4;
        let r = 9.0 * f64::from(i).sqrt() + 8.0;
        let (x, y) = (centre.0 + r * turn.sin(), centre.1 + r * turn.cos());
        if near(x, y, 16.0) > 0 {
            continue;
        }
        let group = [0, 1, 1, 0, 1, 3, 2][placed % 7];
        let of = &models[group];
        let mut model = of[placed * 37 % of.len()].clone();
        if placed % 19 == 18 {
            model = "some_mod\\nobody\\has.p3d".to_string();
        }
        let session = h.state().edit.session().unwrap();
        let new = NewModel {
            model,
            at: session.source.frame.to_geo(x, y).unwrap(),
            yaw_deg: turn.to_degrees().rem_euclid(360.0),
            pitch_deg: 0.0,
            roll_deg: 0.0,
            scale: 1.0,
            height: HeightMode::default(),
            earthwork: None,
            by: By::User,
        };
        let app = h.state_mut();
        app.edit_objects(|objects, _| objects.add_model(new))
            .unwrap();
        placed += 1;
    }
    println!("{placed} placed models");
    h.run_steps(3);
    wait(&mut h, "the boxes", |a| {
        let scene = a.views.active().scene().unwrap();
        let scene = scene.read().unwrap();
        let boxes = scene.objects.iter().map(|s| s.objects.instances().len());
        boxes.sum::<usize>() + 5 >= count + placed
    });
    let scene = h.state().views.active().scene().unwrap();
    let mut scene = scene.write().unwrap();
    let mut shots = Shots {
        renderer: OffscreenRenderer::new().unwrap(),
        out: env_path("NAVES_3D_OUT"),
    };
    println!("adapter: {}", shots.renderer.adapter_name());
    for set in &scene.objects {
        let mut kinds = [0; 6];
        for instance in set.objects.instances() {
            kinds[instance.kind as usize] += 1;
        }
        println!(
            "a set of {} boxes, by kind {kinds:?}",
            set.objects.instances().len()
        );
    }

    time_the_list(h.state(), &generated, &scene.terrain);

    let cell = h.state().form.project.terrain_cell_m();
    for step in [1, 2, 4, 8, 16] {
        let over = over_the_roads(&scene, cell, step);
        let share = |lift: f64| {
            let seen = over.partition_point(|&o| o <= lift);
            #[expect(clippy::cast_precision_loss, reason = "some millions of points")]
            let [hidden, all] = [over.len() - seen, over.len()].map(|count| count as f64);
            100.0 * hidden / all
        };
        let least = over[over.len() * 99 / 100];
        let lifts = [
            0.0, 0.05, 0.1, 0.2, 0.3, 0.4, 0.43, 0.5, 0.6, 0.8, 1.0, 1.5, 2.0, 3.0, 5.0,
        ];
        let shares = lifts.map(|lift| format!("{lift}: {:.2}", share(lift)));
        println!("1 in {step}: 99 % need {least:.2} m; hidden in % by lift {shares:?}");
    }
    let ground = |x: f64, y: f64| scene.terrain.height(x, y);
    let point = |x: f64, y: f64| DVec3::new(x, y, ground(x, y));
    let eye = |x: f64, y: f64, up: f64| point(x, y) + DVec3::Z * up;
    let (cx, cy) = centre;
    let target = point(cx, cy);
    let overview = look_at(eye(cx - 260.0, cy - 260.0, 200.0), target);
    let close = look_at(eye(cx - 40.0, cy - 40.0, 28.0), target);
    let street = look_at(eye(cx - 22.0, cy - 14.0, 2.5), target + DVec3::Z);
    // a road half a kilometre away, seen from as low as the ground between allows
    let far = (0..36_u32)
        .map(|i| f64::from(i) * 10.0_f64.to_radians())
        .map(|a| {
            let (x, y) = (cx + 500.0 * a.sin(), cy + 500.0 * a.cos());
            let over = (1..50_u32).map(|k| {
                let t = f64::from(k) / 50.0;
                let (px, py) = (cx + (x - cx) * t, cy + (y - cy) * t);
                (ground(px, py) + 5.0 - target.z) / t
            });
            (x, y, over.fold(0.0, f64::max))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(x, y, up)| look_at(DVec3::new(x, y, target.z + up), target))
        .unwrap();
    println!("far: {:.1} degrees down", -far.pitch.to_degrees());
    let zoomed = Camera {
        fov_y: 12.0_f64.to_radians(),
        ..far
    };
    let tiling = Tiling::from(&scene.terrain);
    let many = scattered(100_000, scene.terrain.extent_m(), ground);
    let many = vec![ObjectSet::new(Objects::new(many, tiling), 1.0)];
    let cameras = [
        ("overview", overview),
        ("close", close),
        ("street", street),
        ("far", far),
        ("far-zoomed", zoomed),
    ];
    for (name, camera) in &cameras {
        shots.save(&scene, camera, name);
    }
    let bridges: Vec<DVec3> = scene
        .objects
        .iter()
        .flat_map(|set| set.objects.instances())
        .filter(|b| b.kind == StandInKind::Bridge)
        .map(|b| {
            DVec3::new(
                b.matrix[3][0].into(),
                b.matrix[3][1].into(),
                b.matrix[3][2].into(),
            )
        })
        .collect();
    if let Some(&at) = bridges.first() {
        let camera = look_at(at + DVec3::new(35.0, -35.0, 22.0), at);
        shots.save(&scene, &camera, "bridge");
    }
    // the nearest two things of those that were placed
    let mut nearest: Vec<(f64, ObjectKey)> = scene
        .objects
        .iter()
        .flat_map(|set| set.objects.instances())
        .filter(|b| matches!(b.key, ObjectKey::Placed(_)) && b.kind == StandInKind::Building)
        .map(|b| {
            (
                f64::from(b.matrix[3][0]) - cx,
                f64::from(b.matrix[3][1]) - cy,
                &b.key,
            )
        })
        .map(|(x, y, key)| (x.hypot(y), key.clone()))
        .collect();
    nearest.sort_by(|a, b| a.0.total_cmp(&b.0));
    scene.marks = Marks {
        selected: vec![nearest[0].1.clone()],
        hovered: Some(nearest[1].1.clone()),
        hidden: None,
    };
    shots.save(&scene, &close, "marks");
    scene.marks = Marks::default();
    let sets = scene.objects.clone();
    for set in &mut scene.objects {
        set.opacity = 0.4;
    }
    shots.save(&scene, &close, "faded");

    // the times
    scene.objects = sets.clone();
    let above = Camera {
        eye: DVec3::new(extent / 2.0, extent / 2.0, target.z + extent),
        yaw: 0.0,
        pitch: -89.0_f64.to_radians(),
        ..Camera::default()
    };
    scene.objects.clone_from(&many);
    shots.save(&scene, &overview, "many");
    for (name, camera) in [
        ("overview", overview),
        ("close", close),
        ("whole map", above),
    ] {
        let mut row = Vec::new();
        for objects in [Vec::new(), sets.clone(), many.clone()] {
            scene.objects = objects;
            let took = shots.times(&scene, &camera, SIZE, 5, 40, 0.0);
            row.push(format!(
                "{:.2} ms ({} drawn)",
                took.median,
                shots.renderer.boxes_drawn()
            ));
        }
        println!(
            "{name}: terrain only {}, the project {}, 100 000 {}",
            row[0], row[1], row[2]
        );
    }
}

/// The path of a small house of the game.
fn a_house(app: &NavesApp) -> String {
    let read = app.browser.shared().expect("the models");
    let is_one = "dz\\structures\\residential\\houses\\house_1w";
    let mut houses = read.catalog.models().iter();
    let house = houses.find(|m| m.path.contains(is_one));
    house.expect("a house").path.clone()
}

/// Whether the 3D view has a box of `kind`: those of a large map are made on a thread.
fn has_boxes(app: &NavesApp, kind: StandInKind) -> bool {
    app.views.active().scene().is_some_and(|scene| {
        let scene = scene.read().unwrap();
        let mut boxes = scene.objects.iter().flat_map(|s| s.objects.instances());
        boxes.any(|b| b.kind == kind)
    })
}

#[test]
#[ignore = "needs DayZ"]
fn the_hanging_model_in_a_real_project() {
    let mut h = open_in_3d();
    let out = env_path("NAVES_3D_OUT");
    let house = a_house(h.state());
    // a bridge deck with room round it, and the ground 30 m beside it
    wait(&mut h, "the boxes", |a| has_boxes(a, StandInKind::Bridge));
    let deck = {
        let scene = h.state().views.active().scene().unwrap();
        let scene = scene.read().unwrap();
        let mut boxes = scene.objects.iter().flat_map(|s| s.objects.instances());
        let bridge = boxes.find(|b| b.kind == StandInKind::Bridge).unwrap();
        let corners = bridge.corners().unwrap();
        corners[4..].iter().sum::<DVec3>() / 4.0
    };
    let renderer = OffscreenRenderer::new().unwrap();
    let mut shots = Shots { renderer, out };
    for (name, model, target) in [
        (
            "ghost-ground",
            house.clone(),
            deck + DVec3::new(30.0, 30.0, 0.0),
        ),
        ("ghost-deck", house, deck),
    ] {
        h.state_mut().tool = ToolId::SELECT;
        h.state_mut().views.active_mut().set_focus(ViewFocus {
            center: WorldPoint {
                x: target.x,
                y: target.y,
            },
            span_m: 70.0,
        });
        h.run_steps(3);
        let camera = h.state().views.active().camera().expect("a camera");
        let ground = h
            .state()
            .views
            .active()
            .terrain_height(WorldPoint {
                x: target.x,
                y: target.y,
            })
            .unwrap();
        let at = DVec3::new(target.x, target.y, target.z.max(ground));
        let pos = screen_of(&camera, h.state().seen_rect, at).expect("in view");
        let app = h.state_mut();
        app.item = Some(format!("model.{model}"));
        app.tool = ToolId::ADD;
        app.place_yaw = 35.0;
        h.hover_at(pos);
        h.run_steps(5);
        println!("{name}: {:?}", h.state().place_status());
        println!("{name}: {:?}", h.state().pointed);
        let scene = h.state().views.active().scene().unwrap();
        let scene = scene.read().unwrap();
        let eye = at + DVec3::new(-22.0, -28.0, 18.0);
        shots.save(&scene, &look_at(eye, at + DVec3::Z * 2.0), name);
    }
}

/// The path of the model of the game whose path ends with `name`.
fn a_model(app: &NavesApp, name: &str) -> String {
    let read = app.browser.shared().expect("the models");
    let mut models = read.catalog.models().iter();
    let found = models.find(|m| m.path.ends_with(name));
    found.unwrap_or_else(|| panic!("{name}")).path.clone()
}

/// Puts `model` at `spot`, `up` metres over the ground, and gives the corners of its box.
fn put(
    h: &mut Harness<'_, NavesApp>,
    model: &str,
    spot: (f64, f64),
    yaw: f64,
    up: f64,
) -> [DVec3; 8] {
    let key = place(h, model, spot, |new| {
        new.yaw_deg = yaw;
        new.height = HeightMode::Offset(up);
    });
    let scene = h.state().views.active().scene().unwrap();
    let scene = scene.read().unwrap();
    let mut boxes = scene.objects.iter().flat_map(|s| s.objects.instances());
    let corners = boxes.find(|b| b.key == key).unwrap().corners().unwrap();
    println!("{model}: {corners:?}");
    corners
}

/// A crate and one on a pallet, 1 m before the wall of a house, as someone sees them who stands 8 m before it.
#[test]
#[ignore = "needs DayZ"]
fn a_crate_before_a_house_in_a_real_project() {
    let mut h = open_in_3d();
    let out = env_path("NAVES_3D_OUT");
    wait(&mut h, "the boxes", |a| has_boxes(a, StandInKind::Road));
    let house = a_house(h.state());
    let pallet = a_model(h.state(), "\\misc_pallet.p3d");
    let load = a_model(h.state(), "\\misc_woodencrate.p3d");
    // the most level of the places round the middle of the map that no object is near
    let spot = {
        let scene = h.state().views.active().scene().unwrap();
        let scene = scene.read().unwrap();
        let boxes = scene.objects.iter().flat_map(|s| s.objects.instances());
        let boxes: Vec<[f32; 4]> = boxes.map(|b| b.matrix[3]).collect();
        let middle = scene.terrain.extent_m() / 2.0;
        let rise = |x: f64, y: f64| {
            let heights = (0..64_u32).map(|i| {
                let (dx, dy) = (f64::from(i % 8) * 4.0, f64::from(i / 8) * 4.0);
                scene.terrain.height(x - 14.0 + dx, y - 14.0 + dy)
            });
            let (low, high) = heights.fold((f64::MAX, f64::MIN), |(low, high), h| {
                (low.min(h), high.max(h))
            });
            high - low
        };
        let near =
            |b: &[f32; 4], x: f64, y: f64| (f64::from(b[0]) - x).hypot(f64::from(b[1]) - y) < 40.0;
        (0..400_u32)
            .map(|i| (f64::from(i % 20) - 9.5, f64::from(i / 20) - 9.5))
            .map(|(x, y)| (middle + x * 100.0, middle + y * 100.0))
            .filter(|&(x, y)| !boxes.iter().any(|b| near(b, x, y)))
            .min_by(|a, b| rise(a.0, a.1).total_cmp(&rise(b.0, b.1)))
            .expect("a place without objects")
    };
    let corners = put(&mut h, &house, spot, 0.0, 0.0);
    // the south wall: model z is north
    let wall = (corners[0] + corners[1]) / 2.0;
    let before = |x: f64| (wall.x + x, wall.y - 1.0);
    put(&mut h, &load, before(1.2), 0.0, 0.0);
    let below = put(&mut h, &pallet, before(-1.2), 0.0, 0.0);
    put(&mut h, &load, before(-1.2), 0.0, below[4].z - below[0].z);
    let scene = h.state().views.active().scene().unwrap();
    let scene = scene.read().unwrap();
    let ground = |x: f64, y: f64| scene.terrain.height(x, y);
    let (x, y) = (wall.x - 1.0, wall.y - 8.0);
    let eye = DVec3::new(x, y, ground(x, y) + 1.7);
    let at = DVec3::new(wall.x, wall.y - 1.0, ground(wall.x, wall.y - 1.0) + 0.5);
    let renderer = OffscreenRenderer::new().unwrap();
    let mut shots = Shots { renderer, out };
    shots.save(&scene, &look_at(eye, at), "walk");
}

/// A crate on a pallet, in the middle of a road part of the build.
#[test]
#[ignore = "needs DayZ"]
fn a_crate_on_a_pallet_on_a_road_in_a_real_project() {
    let mut h = open_in_3d();
    let out = env_path("NAVES_3D_OUT");
    wait(&mut h, "the boxes", |a| has_boxes(a, StandInKind::Road));
    let pallet = a_model(h.state(), "\\misc_pallet.p3d");
    let load = a_model(h.state(), "\\misc_woodencrate.p3d");
    // the middle of a road part with little slope
    let (spot, yaw) = {
        let app = h.state();
        let view = app.views.active();
        let generated = app.generated_roads().unwrap();
        let level = |o: &&PlacedObject| {
            let at = |e: f64, n: f64| {
                let (x, y) = (o.x + e, o.y + n);
                view.terrain_height(WorldPoint { x, y }).unwrap_or(1e9)
            };
            is_laid_on_the_ground(app.catalog.as_deref(), &o.model)
                && (at(3.0, 0.0) - at(-3.0, 0.0)).abs() < 0.3
                && (at(0.0, 3.0) - at(0.0, -3.0)).abs() < 0.3
        };
        let part = generated.objects.iter().find(level).expect("a level road");
        ((part.x, part.y), part.yaw.to_degrees())
    };
    let below = put(&mut h, &pallet, spot, yaw, 0.0);
    put(&mut h, &load, spot, yaw, below[4].z - below[0].z);
    let ground = h.state().views.active().terrain_height(WorldPoint {
        x: spot.0,
        y: spot.1,
    });
    let at = DVec3::new(spot.0, spot.1, ground.unwrap() + 0.7);
    let renderer = OffscreenRenderer::new().unwrap();
    let mut shots = Shots { renderer, out };
    let scene = h.state().views.active().scene().unwrap();
    let scene = scene.read().unwrap();
    shots.save(
        &scene,
        &look_at(at + DVec3::new(-4.0, -6.0, 3.5), at),
        "stack",
    );
    let flat = look_at(at + DVec3::new(-5.0, -8.0, 1.2), at);
    shots.save(&scene, &flat, "stack-flat");
}

/// A car put on the deck of the metal bridge with a click of Place.
#[test]
#[ignore = "needs DayZ"]
fn a_car_on_the_deck_of_a_truss_bridge_in_a_real_project() {
    let mut h = open_in_3d();
    let out = env_path("NAVES_3D_OUT");
    wait(&mut h, "the boxes", |a| has_boxes(a, StandInKind::Bridge));
    let truss = {
        let bridges = h.state().catalog.as_ref().unwrap().bridges();
        let metal = bridges.iter().find(|b| b.model.contains("bridge_metal_25"));
        metal.expect("the metal bridge").clone()
    };
    let car = {
        let read = h.state().browser.shared().expect("the models");
        let mut models = read.catalog.models().iter();
        let car = models.find(|m| m.path.ends_with("\\wreck_hb02_aban2_red.p3d"));
        car.expect("the car").path.clone()
    };
    // one the build or the user of the project has, else one in a meadow
    let there = |app: &NavesApp| {
        let scene = app.views.active().scene().unwrap();
        let scene = scene.read().unwrap();
        let mut boxes = scene.objects.iter().flat_map(|s| s.objects.instances());
        #[expect(clippy::cast_possible_truncation, reason = "a few metres")]
        let deck = truss.deck_height as f32;
        let is_one =
            |b: &&Instance| b.kind == StandInKind::Bridge && (b.bbox_max[1] - deck).abs() < 1e-3;
        boxes
            .find(is_one)
            .map(|b| (b.corners().unwrap(), b.clone()))
    };
    if there(h.state()).is_none() {
        place(&mut h, &truss.model, (3079.0, 5921.0), |_| {});
    }
    let (corners, bridge) = there(h.state()).expect("a metal bridge");
    println!("{:?}: {:?}", bridge.key, bridge.bbox_max);
    let deck = corners[4..].iter().sum::<DVec3>() / 4.0;
    println!("the deck: {deck}");
    h.state_mut().views.active_mut().set_focus(ViewFocus {
        center: WorldPoint {
            x: deck.x,
            y: deck.y,
        },
        span_m: 100.0,
    });
    h.run_steps(3);
    let camera = h.state().views.active().camera().expect("a camera");
    let pos = screen_of(&camera, h.state().seen_rect, deck).expect("in view");
    let app = h.state_mut();
    app.item = Some(format!("model.{car}"));
    app.tool = ToolId::ADD;
    app.place_yaw = f64::from(bridge.matrix[2][0].atan2(bridge.matrix[2][1])).to_degrees();
    click(&mut h, pos);
    let placed = models(&h).pop().expect("the car");
    println!("{}: {:?}", placed.model, placed.height);
    h.state_mut().tool = ToolId::SELECT;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_steps(3);
    let renderer = OffscreenRenderer::new().unwrap();
    let mut shots = Shots { renderer, out };
    let scene = h.state().views.active().scene().unwrap();
    let scene = scene.read().unwrap();
    let eye = deck + DVec3::new(-16.0, -20.0, 9.0);
    shots.save(&scene, &look_at(eye, deck), "bridge-deck");
}

/// Draws `shapes` over `picture`, whose points are its pixels.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    reason = "places and colours of a small picture"
)]
fn draw_over(ctx: &egui::Context, picture: &mut image::RgbaImage, shapes: Vec<egui::Shape>) {
    let whole = egui::Rect::EVERYTHING;
    // circles as triangles, not as pictures of the font atlas
    ctx.tessellation_options_mut(|options| options.prerasterized_discs = false);
    let clipped = shapes.into_iter().map(|shape| egui::epaint::ClippedShape {
        clip_rect: whole,
        shape,
        transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
    });
    for primitive in ctx.tessellate(clipped.collect(), 1.0) {
        let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive else {
            continue;
        };
        for corners in mesh.triangles() {
            let [a, b, c] = corners.map(|i| mesh.vertices[i as usize]);
            let area = (b.pos - a.pos).rot90().dot(c.pos - a.pos);
            if area.abs() < 1e-6 {
                continue;
            }
            let bounds = egui::Rect::from_points(&[a.pos, b.pos, c.pos]);
            for y in bounds.top().floor().max(0.0) as u32..=bounds.bottom().ceil() as u32 {
                for x in bounds.left().floor().max(0.0) as u32..=bounds.right().ceil() as u32 {
                    let at = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
                    let share = |p: egui::Pos2, q: egui::Pos2| (q - p).rot90().dot(at - p) / area;
                    let (u, v) = (share(c.pos, a.pos), share(a.pos, b.pos));
                    let w = 1.0 - u - v;
                    // a pixel on the edge of two triangles belongs to one of them
                    if u < 0.0 || v < 0.0 || w <= 0.0 {
                        continue;
                    }
                    let Some(pixel) = picture.get_pixel_mut_checked(x, y) else {
                        continue;
                    };
                    let mix = |i: usize| {
                        let of = |vertex: &egui::epaint::Vertex| f32::from(vertex.color[i]);
                        of(&a) * w + of(&b) * u + of(&c) * v
                    };
                    let through = 1.0 - mix(3) / 255.0;
                    for i in 0..3 {
                        let under = f32::from(pixel.0[i]);
                        pixel.0[i] = (mix(i) + under * through).round() as u8;
                    }
                }
            }
        }
    }
}

/// `picture` in grey, as someone sees it who tells no colours apart.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a mean of colours is a colour"
)]
fn in_grey(mut picture: image::RgbaImage) -> image::RgbaImage {
    for pixel in picture.pixels_mut() {
        let [red, green, blue, _] = pixel.0.map(f32::from);
        let grey = (0.2126 * red + 0.7152 * green + 0.0722 * blue).round() as u8;
        pixel.0[..3].fill(grey);
    }
    picture
}

/// A model with a gizmo, for a picture.
struct Posed {
    model: String,
    /// Its yaw, pitch and roll, and how high it stands.
    turn: (f64, f64, f64),
    height: HeightMode,
    tool: ToolId,
    /// The axes are its own.
    local: bool,
    /// The handle under the pointer, and whether it is being dragged.
    marked: Option<Handle>,
    held: bool,
}

#[test]
#[ignore = "needs DayZ"]
fn the_gizmo_in_a_real_project() {
    let mut h = open_in_3d();
    let out = env_path("NAVES_3D_OUT");
    let house = a_house(h.state());
    wait(&mut h, "the boxes", |a| has_boxes(a, StandInKind::Road));
    let (road, spot) = {
        let app = h.state();
        let generated = app.generated_roads().unwrap();
        let is_a_road = |o: &&PlacedObject| is_laid_on_the_ground(app.catalog.as_deref(), &o.model);
        let part = generated.objects.iter().find(is_a_road).unwrap();
        // open ground beside a bridge
        let mut objects = generated.objects.iter();
        let bridge = objects.find(|o| o.model.contains("bridge")).unwrap();
        (part.model.clone(), (bridge.x + 30.0, bridge.y + 30.0))
    };
    let renderer = OffscreenRenderer::new().unwrap();
    let mut shots = Shots { renderer, out };
    let straight = || Posed {
        model: house.clone(),
        turn: (35.0, 0.0, 0.0),
        height: HeightMode::Ground,
        tool: ToolId::MOVE,
        local: false,
        marked: None,
        held: false,
    };
    let tilted = Posed {
        turn: (35.0, 20.0, -15.0),
        height: HeightMode::Offset(4.0),
        tool: ToolId::ROTATE,
        local: true,
        marked: Some(Handle::Turn(Axis::X)),
        ..straight()
    };
    let held = Posed {
        tool: ToolId::ROTATE,
        marked: Some(Handle::Turn(Axis::X)),
        held: true,
        ..straight()
    };
    let scaled = Posed {
        tool: ToolId::SCALE,
        marked: Some(Handle::Scale),
        ..straight()
    };
    let road = Posed {
        model: road,
        tool: ToolId::ROTATE,
        ..straight()
    };
    for (name, posed) in [
        ("gizmo-move", straight()),
        ("gizmo-rotate", tilted),
        ("gizmo-rotate-held", held),
        ("gizmo-scale", scaled),
        ("gizmo-road", road),
    ] {
        let key = place(&mut h, &posed.model, spot, |new| {
            (new.yaw_deg, new.pitch_deg, new.roll_deg) = posed.turn;
            new.height = posed.height;
        });
        let ObjectKey::Placed(id) = key else {
            panic!("{key:?}")
        };
        h.state_mut().gizmo.local = posed.local;
        let center = WorldPoint {
            x: spot.0,
            y: spot.1,
        };
        h.state_mut().views.active_mut().set_focus(ViewFocus {
            center,
            span_m: 70.0,
        });
        take(&mut h, Target::Model(id), posed.tool);
        println!("{name}: {:?}", h.state().gizmo_status());
        let (gizmo, _) = gizmo(&h);
        let from = gizmo.anchor + DVec3::new(-16.0, -22.0, 15.0);
        let camera = look_at(from, gizmo.anchor + DVec3::Z * 2.0);
        let mut picture = {
            let scene = h.state().views.active().scene().unwrap();
            let scene = scene.read().unwrap();
            shots.renderer.render(&scene, &camera, (1280, 800)).unwrap()
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let drawn = shapes(&gizmo, &Eye { camera, rect }, posed.marked, posed.held);
        draw_over(&h.ctx, &mut picture, drawn);
        picture.save(shots.out.join(format!("{name}.png"))).unwrap();
        let grey = in_grey(picture);
        grey.save(shots.out.join(format!("{name}-grey.png")))
            .unwrap();
        h.state_mut().delete_object(id).unwrap();
        h.run_steps(3);
    }
}

// ---- the models of a real game ----

/// How far the box of a mesh may fall short of the box of the catalogue, in metres: a part that is attached to another
/// sticks out of it, which the catalogue's box does not have.
const BOX_SLACK_M: f32 = 0.05;

/// The catalogue of the installed game, with the cache that keeps its indexes.
pub(super) fn real_catalogue() -> ModelCatalog {
    let dirs = crate::user_prefs::locate_game().expect("the game is installed");
    ModelCatalog::open(&dirs.dayz, &[], "english", &dirs.cache_dir.join("catalog"))
        .expect("the models of the game")
}

/// `count` models of `categories`, evenly spread over the catalogue sorted by path.
fn spread(catalog: &ModelCatalog, categories: &[Category], count: usize) -> Vec<ModelInfo> {
    let mut all: Vec<ModelInfo> = catalog
        .models()
        .iter()
        .filter(|model| categories.contains(&model.category))
        .cloned()
        .collect();
    all.sort_by(|one, other| one.path.cmp(&other.path));
    let step = all.len().max(1).div_ceil(count);
    all.into_iter().step_by(step).take(count).collect()
}

/// A model whose mesh is not the box that the catalogue has for it: its path, the box of the mesh and the one of the
/// catalogue.
type ShortBox = (String, [f32; 3], [f32; 3], [f32; 3], [f32; 3]);

/// The same for a box that is the larger one: and by how much it sticks out furthest, in metres.
type WideBox = (String, [f32; 3], [f32; 3], [f32; 3], [f32; 3], f32);

/// The box of the points of `mesh`, in the space of a model: the one of the catalogue.
fn box_of(mesh: &ModelMesh) -> ([f32; 3], [f32; 3]) {
    let covered = |min: Option<[f32; 3]>, max: Option<[f32; 3]>, vertex: &ModelVertex| {
        let mut min = min.unwrap_or([f32::INFINITY; 3]);
        let mut max = max.unwrap_or([f32::NEG_INFINITY; 3]);
        for axis in 0..3 {
            min[axis] = min[axis].min(vertex.at[axis]);
            max[axis] = max[axis].max(vertex.at[axis]);
        }
        (Some(min), Some(max))
    };
    let (min, max) = mesh
        .vertices()
        .iter()
        .fold((None, None), |(min, max), vertex| covered(min, max, vertex));
    (min.unwrap_or([0.0; 3]), max.unwrap_or([0.0; 3]))
}

/// Metres as a value of the matrix of an instance.
fn metres(v: f64) -> f32 {
    #[expect(clippy::cast_possible_truncation, reason = "metres of a map")]
    let narrowed = v as f32;
    narrowed
}

/// The models of a real game, read one by one through the source that the window uses: how many there are, which of
/// them fail and whether each keeps the shape that the catalogue has for it.
#[test]
#[ignore = "needs DayZ"]
#[expect(clippy::too_many_lines, reason = "one check of the boxes of the game")]
fn models_of_a_real_game() {
    let catalog = real_catalogue();
    let chosen = spread(
        &catalog,
        &[Category::Buildings, Category::Props, Category::Military],
        200,
    );
    println!(
        "{} of the {} buildings, props and military structures, of {} models",
        chosen.len(),
        catalog
            .models()
            .iter()
            .filter(|m| matches!(
                m.category,
                Category::Buildings | Category::Props | Category::Military
            ))
            .count(),
        catalog.models().len()
    );
    let source: Arc<dyn ModelSource> = Arc::new(Read {
        catalog,
        items: Vec::new(),
    });
    let mut read = 0_usize;
    let mut failed: Vec<String> = Vec::new();
    let mut short: Vec<ShortBox> = Vec::new();
    let mut wide: Vec<WideBox> = Vec::new();
    let mut slowest = (std::time::Duration::ZERO, String::new());
    for model in &chosen {
        let path: Arc<str> = Arc::from(model.path.as_str());
        let start = Instant::now();
        let mut job = std::iter::once(Arc::clone(&path));
        let mut result = None;
        source.serve(&mut job, &mut |_, got| result = Some(got));
        let took = start.elapsed();
        if took > slowest.0 {
            slowest = (took, model.path.clone());
        }
        match result {
            Some(Ok(mesh)) => {
                read += 1;
                let (min, max) = box_of(&mesh);
                let short_of = |axis: usize| {
                    min[axis] > model.bounds.min[axis] + BOX_SLACK_M
                        || max[axis] < model.bounds.max[axis] - BOX_SLACK_M
                };
                if (0..3).any(short_of) {
                    short.push((
                        model.path.clone(),
                        min,
                        max,
                        model.bounds.min,
                        model.bounds.max,
                    ));
                }
                let over = (0..3)
                    .map(|axis| {
                        f32::max(
                            model.bounds.min[axis] - min[axis],
                            max[axis] - model.bounds.max[axis],
                        )
                    })
                    .fold(0.0_f32, f32::max);
                if over > BOX_SLACK_M {
                    wide.push((
                        model.path.clone(),
                        min,
                        max,
                        model.bounds.min,
                        model.bounds.max,
                        over,
                    ));
                }
            }
            Some(Err(why)) => failed.push(format!("{}: {why}", model.path)),
            None => failed.push(format!("{}: no answer", model.path)),
        }
    }
    println!(
        "{read} read, {} failed, slowest {:.3} s ({})",
        failed.len(),
        slowest.0.as_secs_f64(),
        slowest.1
    );
    for why in &failed {
        println!("failed: {why}");
    }
    println!(
        "{} of {read} have a box smaller than the catalogue's by more than {} cm",
        short.len(),
        BOX_SLACK_M * 100.0
    );
    for (path, min, max, want_min, want_max) in &short {
        println!(
            "short: {path}\n  the mesh {min:?} .. {max:?}\n  the catalogue {want_min:?} .. {want_max:?}"
        );
    }
    wide.sort_by(|(_, _, _, _, _, one), (_, _, _, _, _, other)| other.total_cmp(one));
    println!(
        "{} of {read} have a box larger than the catalogue's by more than {} cm, worst {:.2} m",
        wide.len(),
        BOX_SLACK_M * 100.0,
        wide.first().map_or(0.0, |(_, _, _, _, _, over)| *over)
    );
    for (path, min, max, want_min, want_max, over) in wide.iter().take(10) {
        println!(
            "wide: {path} by {over:.2} m\n  the mesh {min:?} .. {max:?}\n  the catalogue {want_min:?} .. {want_max:?}"
        );
    }
    assert!(read >= 190, "only {read} of {} were read", chosen.len());
    assert!(
        short.len() * 20 <= read,
        "{} of {read} have no box",
        short.len()
    );
}

/// What the process takes now: its resident memory and the highest that it reached, in KiB.
fn memory_now() -> (u64, u64) {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        return (0, 0);
    };
    let of = |what: &str| {
        status
            .lines()
            .find(|line| line.starts_with(what))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|kb| kb.parse::<u64>().ok())
            .unwrap_or(0)
    };
    (of("VmRSS:"), of("VmHWM:"))
}

/// The models of the real-data check read through the library on one thread: how long it takes, and what the process
/// takes at the end. One reader for the models of a thread keeps only the headers of the archives it read, so this is
/// the measurement of that: the same set, before and after the change (the memory is large enough that nothing goes).
#[test]
#[ignore = "needs DayZ"]
fn models_of_a_real_game_on_one_thread() {
    let catalog = real_catalogue();
    let chosen = spread(
        &catalog,
        &[Category::Buildings, Category::Props, Category::Military],
        200,
    );
    let read = Arc::new(Read {
        catalog,
        items: Vec::new(),
    });
    let source: Arc<dyn ModelSource> = Arc::clone(&read) as Arc<dyn ModelSource>;
    let again = Arc::clone(&source);
    let mut library = ModelLibrary::new(
        source,
        egui::Context::default(),
        1,
        MEMORY.saturating_mul(8),
    );
    let paths: Vec<Arc<str>> = chosen.iter().map(|m| Arc::from(m.path.as_str())).collect();
    let (rss, peak) = memory_now();
    println!(
        "{} models on one thread; before: {rss} KiB resident, {peak} KiB at the highest",
        paths.len()
    );
    let start = Instant::now();
    let mut rounds = 0_u64;
    loop {
        library.poll();
        library.want(&paths);
        rounds += 1;
        assert!(
            start.elapsed() < 6 * crate::gui::testing::HANG_GUARD,
            "the models: {} of {}",
            library.loaded().len(),
            paths.len()
        );
        if library.loaded().len() == paths.len() {
            break;
        }
        std::thread::yield_now();
    }
    let took = start.elapsed().as_secs_f64();
    let (rss, peak) = memory_now();
    println!(
        "{} of {} read in {took:.2} s ({rounds} rounds of poll and want)",
        library.loaded().len(),
        paths.len()
    );
    println!("after: {rss} KiB resident, {peak} KiB at the highest");
    let triangles: u64 = library.loaded().values().map(|mesh| mesh.triangles()).sum();
    println!("{triangles} triangles held");
    // the same models the way the library read them before one reader served a whole thread: one reader for each
    // model (the second pass of the two has the warmer cache, so it is the one that is favoured)
    drop(library);
    let start = Instant::now();
    let mut read_again = 0_usize;
    for path in &paths {
        let mut job = std::iter::once(Arc::clone(path));
        again.serve(&mut job, &mut |_, result| {
            if result.is_ok() {
                read_again += 1;
            }
        });
    }
    println!(
        "the same {read_again} models with one reader each: {:.2} s",
        start.elapsed().as_secs_f64()
    );
}

/// Twelve different buildings of the installed game in two rows, seen from above at an angle, as
/// `task-5-houses.png`: the same path that the window takes, the source, the library and the scene.
#[test]
#[ignore = "needs DayZ"]
#[expect(clippy::too_many_lines, reason = "one picture of one row of houses")]
fn houses_of_a_real_game() {
    let out = env_path("NAVES_3D_OUT");
    let catalog = real_catalogue();
    let chosen: Vec<ModelInfo> = spread(&catalog, &[Category::Buildings], 120)
        .into_iter()
        // a proxy is the ruin of a building and draws as its frame; a house shows walls, a roof and windows
        .filter(|model| !model.path.contains("\\proxy\\"))
        .filter(|model| {
            let [width, height, length] = model.bounds.size();
            (8.0..30.0).contains(&length) && height > 3.0 && width > 5.0
        })
        .take(12)
        .collect();
    assert_eq!(chosen.len(), 12, "12 buildings of the game");
    // the low ones in the near row and the tall ones behind them: every one of the twelve is seen whole
    let mut chosen = chosen;
    chosen.sort_by(|one, other| {
        one.bounds.size()[1]
            .total_cmp(&other.bounds.size()[1])
            .then_with(|| one.path.cmp(&other.path))
    });
    let read = Arc::new(Read {
        catalog,
        items: Vec::new(),
    });
    let source: Arc<dyn ModelSource> = Arc::clone(&read) as Arc<dyn ModelSource>;
    let mut library = ModelLibrary::new(source, egui::Context::default(), 4, MEMORY);
    let paths: Vec<Arc<str>> = chosen.iter().map(|m| Arc::from(m.path.as_str())).collect();
    let start = Instant::now();
    loop {
        library.poll();
        library.want(&paths);
        let left = library.is_reading();
        assert!(
            start.elapsed() < 6 * crate::gui::testing::HANG_GUARD,
            "the models of the houses: {} of {}",
            library.loaded().len(),
            paths.len()
        );
        if library.loaded().len() == paths.len() || !left {
            break;
        }
        std::thread::yield_now();
    }
    println!(
        "{} of {} houses read in {:.1} s",
        library.loaded().len(),
        paths.len(),
        start.elapsed().as_secs_f64()
    );
    // flat ground, large enough for the two rows
    let side = 320_u32;
    let heights = Heightmap {
        size: side,
        cell_m: 1.0,
        h: vec![0.0; usize::try_from(side * side).unwrap()],
    };
    let terrain = Terrain::new(Arc::new(heights));
    let tiling = Tiling::from(&terrain);
    let mut instances = Vec::new();
    for half in 0..2_usize {
        let mut east = 30.0_f64;
        for (i, model) in chosen.iter().skip(half * 6).take(6).enumerate() {
            let Some(mesh) = library.loaded().get(&*paths[half * 6 + i]) else {
                continue;
            };
            let (min, max) = box_of(mesh);
            let width = f64::from(max[0] - min[0]);
            // the model is placed by its middle across and along, and stands with its floor on the ground
            let across = f64::midpoint(f64::from(min[0]), f64::from(max[0]));
            let along = f64::midpoint(f64::from(min[2]), f64::from(max[2]));
            let centre = east + width / 2.0;
            let north = 150.0 + f64::from(u8::try_from(half).unwrap_or(0)) * 120.0;
            let [_, _, length] = model.bounds.size();
            println!(
                "{:>5.1} x {:>5.1} m at {centre:.1} east, {north:.1} north: {}",
                width,
                f64::from(length),
                model.path
            );
            instances.push(Instance {
                key: ObjectKey::Placed(u64::try_from(half * 6 + i).unwrap_or(0)),
                matrix: [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [
                        metres(centre - across),
                        metres(north - along),
                        metres(-f64::from(min[1])),
                        1.0,
                    ],
                ],
                bbox_min: min,
                bbox_max: max,
                kind: StandInKind::Building,
                lift: [0.0; 4],
                model: Some(Arc::clone(&paths[half * 6 + i])),
            });
            east = centre + width / 2.0 + 8.0;
        }
    }
    let camera = Camera {
        eye: DVec3::new(110.0, 90.0, 70.0),
        yaw: 0.0,
        pitch: -28.0_f64.to_radians(),
        ..Camera::default()
    };
    let scene = Scene {
        terrain,
        base: naves_render::Drape {
            image: Arc::new(image::RgbaImage::from_pixel(
                4,
                4,
                image::Rgba([90, 110, 60, 255]),
            )),
            generation: 1,
        },
        layers: Vec::new(),
        opacities: Vec::new(),
        sky: [0.62, 0.72, 0.84],
        objects: vec![ObjectSet::new(
            Arc::new(Objects::new(instances, tiling)),
            1.0,
        )],
        look: crate::gui::viewport::stand_ins::look(1.0),
        marks: Marks::default(),
        models: library.loaded().clone(),
    };
    let mut renderer = OffscreenRenderer::new().expect("a graphics device");
    println!("adapter: {}", renderer.adapter_name());
    // a frame sends a few megabytes of models: the picture is the one of the frame that has them all
    let mut picture = renderer.render(&scene, &camera, (1600, 900)).unwrap();
    for _ in 0..12 {
        if !renderer.is_sending_models() {
            break;
        }
        picture = renderer.render(&scene, &camera, (1600, 900)).unwrap();
    }
    picture.save(out.join("task-5-houses.png")).unwrap();
    println!(
        "{} models drawn with {} triangles, {} boxes beside them",
        renderer.models_drawn(),
        renderer.triangles_drawn(),
        renderer.boxes_drawn()
    );
    assert!(
        renderer.models_drawn() >= 10,
        "the houses are drawn as models"
    );
}

// ---- the village: how fast the view draws 400 houses of the game ----

/// The size of the pictures of the measurement.
const BIG: (u32, u32) = (2560, 1440);

/// How far apart the houses of the village stand, in metres.
const SPACED_M: f64 = 30.0;

/// The houses along one side of the village; 20 of them are 400.
const SIDE: u32 = 20;

/// The rows of the village that fills the triangle budget: 20 columns of 30 are 600 houses.
const ROWS_FULL: u32 = 30;

/// The paths of the models of the houses of the game. The folder `houses\\proxy\\` holds parts of houses, such as the set
/// of windows of one or the boards of a pub, which stand in that folder but are no houses.
fn house_models(app: &NavesApp) -> Vec<String> {
    let read = app.browser.shared().expect("the models");
    let houses = "dz\\structures\\residential\\houses\\";
    let mut found: Vec<String> = read
        .catalog
        .models()
        .iter()
        .filter(|model| model.path.contains(houses) && !model.path.contains("\\proxy\\"))
        .map(|model| model.path.clone())
        .collect();
    found.sort();
    found.dedup();
    assert!(!found.is_empty(), "no house of the game");
    found
}

/// Removes every object that an earlier run placed, as a user would: the runs of one measurement share a project copy,
/// and houses put on top of houses are not a village.
fn remove_placed_models(h: &mut Harness<'_, NavesApp>) -> usize {
    let ids: Vec<u64> = h.state().edit.session().map_or_else(Vec::new, |session| {
        session
            .source
            .objects
            .models
            .iter()
            .map(|model| model.id)
            .collect()
    });
    for id in &ids {
        let app = h.state_mut();
        app.delete_object(*id).expect("a placed object goes");
    }
    if !ids.is_empty() {
        h.run_steps(3);
    }
    let left = h
        .state()
        .edit
        .session()
        .map_or(0, |session| session.source.objects.models.len());
    assert_eq!(left, 0, "the project still has {left} placed objects");
    ids.len()
}

/// Puts `columns` times `rows` houses around `centre`, [`SPACED_M`] apart, each a different model where there are that
/// many, on a project without other placed objects; how many were placed.
fn village(
    h: &mut Harness<'_, NavesApp>,
    centre: (f64, f64),
    houses: &[String],
    columns: u32,
    rows: u32,
) -> usize {
    let earlier = remove_placed_models(h);
    if earlier > 0 {
        println!("{earlier} objects of an earlier run removed");
    }
    let half_x = f64::from(columns.saturating_sub(1)) / 2.0;
    let half_y = f64::from(rows.saturating_sub(1)) / 2.0;
    let mut placed = 0;
    for row in 0..rows {
        for column in 0..columns {
            let i = row * columns + column;
            let Some(model) = houses
                .get(usize::try_from(i).unwrap_or(0) % houses.len())
                .cloned()
            else {
                continue;
            };
            let (x, y) = (
                centre.0 + (f64::from(column) - half_x) * SPACED_M,
                centre.1 + (f64::from(row) - half_y) * SPACED_M,
            );
            let session = h.state().edit.session().expect("a session");
            let Some(at) = session.source.frame.to_geo(x, y).ok() else {
                continue;
            };
            let new = NewModel {
                model,
                at,
                yaw_deg: (f64::from(i) * 13.0) % 360.0,
                pitch_deg: 0.0,
                roll_deg: 0.0,
                scale: 1.0,
                height: HeightMode::Ground,
                earthwork: None,
                by: By::User,
            };
            let app = h.state_mut();
            app.edit_objects(|objects, _| objects.add_model(new))
                .expect("a house");
            placed += 1;
        }
    }
    let count = h
        .state()
        .edit
        .session()
        .map_or(0, |session| session.source.objects.models.len());
    assert_eq!(count, placed, "the project has {count} placed objects");
    placed
}

/// How many models the 3D view holds, and whether a thread of it still reads one.
fn models_of_the_view(app: &NavesApp) -> (usize, bool) {
    match app.views.active().model_library() {
        Some(library) => (library.loaded().len(), library.is_reading()),
        None => (0, false),
    }
}

/// Steps until the 3D view reads no model any more; the seconds from the first picture to the last model.
fn wait_for_the_models(h: &mut Harness<'_, NavesApp>) -> f64 {
    let start = Instant::now();
    loop {
        h.step();
        let (loaded, reading) = models_of_the_view(h.state());
        if loaded > 0 && !reading {
            break;
        }
        assert!(
            start.elapsed() < 6 * crate::gui::testing::HANG_GUARD,
            "the models of the village: {loaded} read"
        );
        std::thread::yield_now();
    }
    start.elapsed().as_secs_f64()
}

/// The bytes of the geometry of the models of `scene`, and of their pictures, each picture counted once.
fn bytes_loaded(scene: &Scene) -> (u64, u64) {
    let mut geometry = 0_u64;
    let mut pictures: BTreeMap<u64, u64> = BTreeMap::new();
    for mesh in scene.models.values() {
        geometry = geometry.saturating_add(mesh.geometry_bytes());
        for texture in mesh.textures() {
            pictures
                .entry(texture.hash())
                .or_insert_with(|| texture.bytes());
        }
    }
    (geometry, pictures.values().sum())
}

/// `bytes` in megabytes.
fn mb(bytes: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "megabytes of a few hundred million"
    )]
    let megabytes = bytes as f64 / (1024.0 * 1024.0);
    megabytes
}

/// How many placed objects the scene of the 3D view of `app` has.
fn placed_in_the_view(app: &NavesApp) -> usize {
    app.views.active().scene().map_or(0, |scene| {
        let scene = scene.read().expect("the scene");
        let objects = scene.objects.iter().flat_map(|set| set.objects.instances());
        objects
            .filter(|instance| matches!(instance.key, ObjectKey::Placed(_)))
            .count()
    })
}

/// The window at 2560 x 1440 with `columns` times `rows` houses of the game placed 30 m apart around the busiest place
/// of the map, with every model that the 3D view wants read in: the centre of the village and its scene.
fn a_village(
    h: &mut Harness<'_, NavesApp>,
    columns: u32,
    rows: u32,
) -> ((f64, f64), Arc<RwLock<Scene>>) {
    h.set_size(egui::vec2(2560.0, 1440.0));
    h.run_steps(3);
    let centre = busiest_place(h.state());
    let houses = house_models(h.state());
    println!(
        "{} different models of houses, {SPACED_M} m apart, around {centre:?}",
        houses.len()
    );
    let placed = village(h, centre, &houses, columns, rows);
    println!("{placed} houses placed");
    let houses = placed;
    wait(h, "the houses of the village", move |app| {
        placed_in_the_view(app) >= houses
    });
    h.state_mut().views.active_mut().set_focus(ViewFocus {
        center: WorldPoint {
            x: centre.0,
            y: centre.1,
        },
        span_m: 700.0,
    });
    let seconds = wait_for_the_models(h);
    let (loaded, _) = models_of_the_view(h.state());
    println!(
        "the first picture to the last model: {seconds:.1} s, {loaded} models held by the view"
    );
    (centre, h.state().views.active().scene().expect("a scene"))
}

#[test]
#[ignore = "needs DayZ"]
fn the_village_of_a_real_game() {
    let mut h = open_in_3d();
    let (centre, scene) = a_village(&mut h, SIDE, SIDE);
    let scene = scene.read().expect("the scene");
    let (geometry, pictures) = bytes_loaded(&scene);
    println!(
        "{} models in the scene, {:.1} MB of geometry and {:.1} MB of pictures",
        scene.models.len(),
        mb(geometry),
        mb(pictures)
    );
    let camera = h.state().views.active().camera().expect("a camera");
    let mut shots = Shots {
        renderer: OffscreenRenderer::new().expect("a graphics device"),
        out: env_path("NAVES_3D_OUT"),
    };
    println!("adapter: {}", shots.renderer.adapter_name());
    shots.settle(&scene, &camera, BIG);
    let mut saved = shots
        .renderer
        .render(&scene, &camera, SIZE)
        .expect("a picture");
    saved
        .save(shots.out.join("village.png"))
        .expect("a picture");
    let houses = house_keys(&scene);
    let counted = Houses::of(&scene, &camera, SIZE, &houses);
    println!(
        "village at 1920x1080: {} of {} houses drawn as models, {} outside the picture, {} smaller than {MIN_PIXELS} px, {} over the budget; {} models drawn with {} triangles, {} boxes",
        counted.drawn,
        counted.all,
        counted.behind,
        counted.small,
        counted.over_budget,
        shots.renderer.models_drawn(),
        shots.renderer.triangles_drawn(),
        shots.renderer.boxes_drawn()
    );
    assert_eq!(
        counted.drawn + counted.behind + counted.small,
        counted.all,
        "every house of the village is drawn as its model, outside the picture or too small for one: {counted:?}"
    );
    assert_eq!(
        counted.over_budget, 0,
        "the triangle budget holds the whole village: {counted:?}"
    );
    counted.marked(&mut saved, &camera, SIZE);
    saved
        .save(shots.out.join("village-marked.png"))
        .expect("a picture");
    let house = nearest(&scene, centre);
    let at = DVec3::new(
        f64::from(house.matrix[3][0]),
        f64::from(house.matrix[3][1]),
        f64::from(house.matrix[3][2]),
    );
    let near = look_at(at + DVec3::new(-9.0, -13.0, 6.5), at + DVec3::Z * 3.0);
    let face = look_at(at + DVec3::new(-4.0, -6.0, 1.7), at + DVec3::Z * 1.5);
    for (name, camera) in [("house", near), ("house-face", face)] {
        let picture = shots
            .renderer
            .render(&scene, &camera, SIZE)
            .expect("a picture");
        picture
            .save(shots.out.join(format!("{name}.png")))
            .expect("a picture");
    }
    println!(
        "one house near: {} models drawn with {} triangles",
        shots.renderer.models_drawn(),
        shots.renderer.triangles_drawn()
    );
}

#[test]
#[ignore = "needs DayZ"]
fn the_times_of_the_village_of_a_real_game() {
    let mut h = open_in_3d();
    let (_, scene) = a_village(&mut h, SIDE, SIDE);
    let camera = h.state().views.active().camera().expect("a camera");
    let mut shots = Shots {
        renderer: OffscreenRenderer::new().expect("a graphics device"),
        out: env_path("NAVES_3D_OUT"),
    };
    println!("adapter: {}", shots.renderer.adapter_name());
    {
        let mut scene = scene.write().expect("the scene");
        // the same picture without a model first: the pipelines, the terrain and all boxes then are warm, and what
        // follows measures the models alone
        let models = Arc::clone(&scene.models);
        scene.models = LoadedModels::default();
        for _ in 0..3 {
            shots
                .renderer
                .render(&scene, &camera, BIG)
                .expect("a warm picture");
        }
        println!(
            "warm without a model: {} boxes drawn, {} models",
            shots.renderer.boxes_drawn(),
            shots.renderer.models_drawn()
        );
        scene.models = models;

        // every picture in which the models go to the card
        let mut arriving = Vec::new();
        for _ in 0..40 {
            let start = Instant::now();
            shots
                .renderer
                .render(&scene, &camera, BIG)
                .expect("a picture");
            arriving.push(start.elapsed().as_secs_f64() * 1e3);
            if !shots.renderer.is_sending_models() {
                break;
            }
        }
        let each: Vec<String> = arriving.iter().map(|ms| format!("{ms:.1}")).collect();
        let longest = arriving.iter().copied().fold(0.0, f64::max);
        let together: f64 = arriving.iter().sum();
        println!(
            "the models arrive in {} pictures, in ms: {} (longest {longest:.1}, together {together:.0}); {} models drawn with {} triangles",
            arriving.len(),
            each.join(", "),
            shots.renderer.models_drawn(),
            shots.renderer.triangles_drawn()
        );

        // at rest, and with the camera turning a little in each picture
        for (what, spin) in [("at rest", 0.0), ("turning", 0.04)] {
            let took = shots.times(&scene, &camera, BIG, 30, 300, spin);
            println!(
                "village {what}, 2560x1440: median {:.2} ms, 99 % {:.2} ms, longest {:.2} ms; {} models drawn, {} triangles",
                took.median,
                took.p99,
                took.max,
                shots.renderer.models_drawn(),
                shots.renderer.triangles_drawn()
            );
        }

        // a jump from an empty side to the village: the choice changes for every box, so their marks change as well
        let away = Camera {
            yaw: camera.yaw + std::f64::consts::PI,
            ..camera
        };
        shots.times(&scene, &away, BIG, 2, 1, 0.0);
        let jump = shots.times(&scene, &camera, BIG, 0, 1, 0.0);
        println!(
            "the jump from the empty side to the village: {:.1} ms for its picture, {} models drawn, {} triangles, {} boxes",
            jump.max,
            shots.renderer.models_drawn(),
            shots.renderer.triangles_drawn(),
            shots.renderer.boxes_drawn()
        );
    }

    // the village that fills the triangle budget, for what the budget buys when it is used up
    let (_, scene) = a_village(&mut h, SIDE, ROWS_FULL);
    let scene = scene.read().expect("the scene");
    let houses = house_keys(&scene);
    let counted = Houses::of(&scene, &camera, BIG, &houses);
    println!(
        "the village that fills the budget: {} of {} houses drawn as models, {} over the budget, {} outside the picture, {} smaller than {MIN_PIXELS} px",
        counted.drawn, counted.all, counted.over_budget, counted.behind, counted.small
    );
    let took = shots.times(&scene, &camera, BIG, 30, 300, 0.0);
    println!(
        "village of {} houses at rest, 2560x1440: median {:.2} ms, 99 % {:.2} ms, longest {:.2} ms; {} models drawn, {} triangles",
        counted.all,
        took.median,
        took.p99,
        took.max,
        shots.renderer.models_drawn(),
        shots.renderer.triangles_drawn()
    );
}

/// The keys of the houses that a village placed in `scene`.
fn house_keys(scene: &Scene) -> BTreeSet<ObjectKey> {
    let objects = scene.objects.iter().flat_map(|set| set.objects.instances());
    objects
        .filter(|instance| matches!(instance.key, ObjectKey::Placed(_)) && instance.model.is_some())
        .map(|instance| instance.key.clone())
        .collect()
}

/// The distance from the eye that the choice of the models clamps to, in metres, as in the renderer.
const NEAR_M: f64 = 0.5;

/// What a picture makes of one house of a village.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// It is drawn as its model.
    Model,
    /// Its box is outside the picture.
    Behind,
    /// Its box is smaller than [`MIN_PIXELS`] on the screen, so its model would not be seen.
    Small,
    /// The triangle budget left it as a box.
    Budget,
}

/// How many houses of a village a picture of `scene` draws as models, and why the others are not drawn.
#[derive(Debug)]
struct Houses {
    /// The houses in the scene.
    all: usize,
    /// Those drawn as their model.
    drawn: usize,
    /// Those whose box the picture does not show.
    behind: usize,
    /// Those whose box is smaller than [`MIN_PIXELS`] on the screen.
    small: usize,
    /// Those that the triangle budget left as boxes.
    over_budget: usize,
    /// Where each house stands on the map, the middle of its box, and what the picture makes of it.
    places: Vec<(DVec3, Shown)>,
}

/// The picture of `size` pixels as the part of it that a camera draws into.
fn picture_rect(size: (u32, u32)) -> egui::Rect {
    #[expect(clippy::cast_precision_loss, reason = "pixels of a picture")]
    let (width, height) = (size.0 as f32, size.1 as f32);
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))
}

impl Houses {
    /// What the picture of `size` from `camera` makes of `houses`, by the rules that the renderer chooses with: what
    /// is marked first, then the nearest until [`TRIANGLE_BUDGET`] triangles are used up, and a box smaller than
    /// [`MIN_PIXELS`] on the screen keeps its box.
    fn of(
        scene: &Scene,
        camera: &Camera,
        size: (u32, u32),
        houses: &BTreeSet<ObjectKey>,
    ) -> Houses {
        let triangles = |path: &str| scene.models.get(path).map(|mesh| mesh.triangles());
        let chosen = choose_models(
            camera,
            size,
            &scene.objects,
            &scene.marks,
            &triangles,
            TRIANGLE_BUDGET,
        );
        let half_fov = (camera.fov_y / 2.0).tan();
        let height = f64::from(size.1);
        let rect = picture_rect(size);
        let mut counted = Houses {
            all: houses.len(),
            drawn: 0,
            behind: 0,
            small: 0,
            over_budget: 0,
            places: Vec::with_capacity(houses.len()),
        };
        for (set, group) in scene.objects.iter().enumerate() {
            for (index, instance) in group.objects.instances().iter().enumerate() {
                if !houses.contains(&instance.key) {
                    continue;
                }
                // the box of the choice: the corners as a box along the axes, its nearest point, its longest side
                let Some(corners) = instance.corners() else {
                    counted.small += 1;
                    continue;
                };
                let (lo, hi) = corners.iter().fold(
                    (DVec3::INFINITY, DVec3::NEG_INFINITY),
                    |(lo, hi), &corner| (lo.min(corner), hi.max(corner)),
                );
                let middle = (lo + hi) / 2.0;
                let shown = if chosen.drawn.contains(&(set, index)) {
                    Shown::Model
                } else {
                    let distance = camera.eye.clamp(lo, hi).distance(camera.eye).max(NEAR_M);
                    let pixels = (hi - lo).max_element() * height / (2.0 * half_fov * distance);
                    if pixels < MIN_PIXELS {
                        Shown::Small
                    } else if screen_of(camera, rect, middle).is_some_and(|at| rect.contains(at)) {
                        Shown::Budget
                    } else {
                        Shown::Behind
                    }
                };
                match shown {
                    Shown::Model => counted.drawn += 1,
                    Shown::Behind => counted.behind += 1,
                    Shown::Small => counted.small += 1,
                    Shown::Budget => counted.over_budget += 1,
                }
                counted.places.push((middle, shown));
            }
        }
        counted
    }

    /// The picture with a mark on every house of the village: red where the model stands, blue where its box does, so
    /// that the marks and the numbers can be held against the houses themselves.
    fn marked(&self, picture: &mut image::RgbaImage, camera: &Camera, size: (u32, u32)) {
        const SIDE: u32 = 3;
        let rect = picture_rect(size);
        let mut marks = 0;
        for (middle, shown) in &self.places {
            let Some(at) = screen_of(camera, rect, *middle) else {
                continue;
            };
            let colour = match shown {
                Shown::Model => image::Rgba([255, 0, 0, 255]),
                Shown::Behind | Shown::Small | Shown::Budget => image::Rgba([0, 128, 255, 255]),
            };
            #[expect(clippy::cast_possible_truncation, reason = "pixels of a picture")]
            let (x, y) = (at.x.round() as i64, at.y.round() as i64);
            for dy in 0..i64::from(SIDE) {
                for dx in 0..i64::from(SIDE) {
                    let (Ok(px), Ok(py)) = (u32::try_from(x + dx), u32::try_from(y + dy)) else {
                        continue;
                    };
                    if px < size.0 && py < size.1 {
                        picture.put_pixel(px, py, colour);
                    }
                }
            }
            marks += 1;
        }
        println!("{marks} houses marked in the picture of the village");
    }
}

/// How far from a place of the map the picture of one house looks for room, in metres.
const CLEAR_M: f64 = 25.0;

/// The cell of [`CLEAR_M`] that a place of the map is in.
fn cell(x: f64, y: f64) -> (i64, i64) {
    #[expect(clippy::cast_possible_truncation, reason = "cells of a map")]
    let cell = |v: f64| (v / CLEAR_M).floor() as i64;
    (cell(x), cell(y))
}

/// The building of `scene` that stands nearest to `centre` and alone, so that nothing hides it from the camera; the
/// nearest building when none does.
fn nearest(scene: &Scene, centre: (f64, f64)) -> Instance {
    let mut taken: BTreeMap<(i64, i64), usize> = BTreeMap::new();
    let mut placed: Vec<(f64, &Instance)> = Vec::new();
    for instance in scene.objects.iter().flat_map(|set| set.objects.instances()) {
        let (x, y) = (
            f64::from(instance.matrix[3][0]),
            f64::from(instance.matrix[3][1]),
        );
        *taken.entry(cell(x, y)).or_default() += 1;
        let longest = (0..3)
            .map(|axis| instance.bbox_max[axis] - instance.bbox_min[axis])
            .fold(0.0_f32, f32::max);
        // a house, not a barrel: what is drawn as a model and stands as tall as a house
        if instance.model.is_some() && instance.kind == StandInKind::Building && longest > 8.0 {
            placed.push(((x - centre.0).hypot(y - centre.1), instance));
        }
    }
    let alone = |instance: &Instance| {
        let (cx, cy) = cell(
            f64::from(instance.matrix[3][0]),
            f64::from(instance.matrix[3][1]),
        );
        let near: usize = (cx - 1..=cx + 1)
            .flat_map(|x| (cy - 1..=cy + 1).map(move |y| (x, y)))
            .filter_map(|at| taken.get(&at))
            .sum();
        near == 1
    };
    placed.sort_by(|(one, _), (other, _)| one.total_cmp(other));
    let house = placed
        .iter()
        .find(|(_, instance)| alone(instance))
        .or_else(|| placed.first())
        .map(|(_, instance)| *instance)
        .expect("a house of the village");
    house.clone()
}

/// The models of the installed game without a single solid pixel, and the water of the example map in the 3D view: the
/// surface of a river, a lake or a pond keeps the box, because nothing of it is drawn, while the beds around it are
/// models.
#[test]
#[ignore = "needs DayZ"]
fn the_water_of_a_real_game() {
    let mut h = open_in_3d();
    let seen_through = see_through_models(h.state());
    assert!(
        seen_through.iter().any(|path| path.to_lowercase() == LAKE),
        "the lake is not on the list of the models that show nothing"
    );
    let mut shots = Shots {
        renderer: OffscreenRenderer::new().expect("a graphics device"),
        out: env_path("NAVES_3D_OUT"),
    };
    println!("adapter: {}", shots.renderer.adapter_name());
    let centre = busiest_water(h.state());
    println!("the water of the map around {centre:?}");
    water_picture(&mut h, &mut shots, centre);
    let centre = busiest_place(h.state());
    houses_picture(&mut h, &mut shots, centre);
}

/// The largest alpha among the pictures of the surfaces of a model that have triangles, each as it is sent: below the
/// rule's solid alpha for every one of them when the model has nothing that is not see-through.
fn largest_alpha(scene: &ModelScene) -> u8 {
    let mut used = vec![false; scene.scene.surfaces.len()];
    for triangle in &scene.scene.triangles {
        if let Some(slot) = used.get_mut(triangle.surface) {
            *slot = true;
        }
    }
    let mut largest = 0_u8;
    for (used, surface) in used.iter().zip(&scene.scene.surfaces) {
        if !used {
            continue;
        }
        match surface {
            Surface::Texture(picture) => {
                // the largest level as it is sent, which is what the rule reads
                let levels = ModelTexture::new(picture);
                for pixel in levels
                    .levels()
                    .first()
                    .into_iter()
                    .flat_map(|level| level.pixels())
                {
                    let [_, _, _, alpha] = pixel.0;
                    largest = largest.max(alpha);
                }
            }
            Surface::Colour([_, _, _, alpha]) => largest = largest.max(*alpha),
            // a layered surface is never see-through
            _ => {}
        }
    }
    largest
}

/// Reads every model of the installed game and prints the ones without a solid pixel: all of them keep their box.
fn see_through_models(app: &NavesApp) -> Vec<String> {
    let read = app.browser.shared().expect("the models");
    let mut reader = read.catalog.reader();
    let models = read.catalog.models();
    let start = Instant::now();
    let mut seen_through: Vec<String> = Vec::new();
    let mut unreadable = Vec::new();
    for (n, model) in models.iter().enumerate() {
        match reader.read(&model.path) {
            Ok(scene) => match ModelMesh::from_scene(&scene.scene, scene.centre) {
                Ok(_) => {}
                Err(MeshError::Invisible) => {
                    println!(
                        "  nothing of it shows: {} (largest alpha {})",
                        model.path,
                        largest_alpha(&scene)
                    );
                    seen_through.push(model.path.clone());
                }
                Err(error) => unreadable.push(format!("{}: {error}", model.path)),
            },
            Err(error) => unreadable.push(error.to_string()),
        }
        if n % 1000 == 0 {
            println!(
                "{n} of {} models read, {:.0} s",
                models.len(),
                start.elapsed().as_secs_f64()
            );
        }
    }
    println!(
        "{} models of the game read in {:.0} s: {} that do not read, {} that nothing of shows",
        models.len(),
        start.elapsed().as_secs_f64(),
        unreadable.len(),
        seen_through.len()
    );
    for path in &unreadable {
        println!("  does not read: {path}");
    }
    seen_through
}

/// Puts the view on the water around `centre`, reads its models and saves them as `final-water.png`.
fn water_picture(h: &mut Harness<'_, NavesApp>, shots: &mut Shots, centre: (f64, f64)) {
    h.state_mut().views.active_mut().set_focus(ViewFocus {
        center: WorldPoint {
            x: centre.0,
            y: centre.1,
        },
        span_m: WATER_SPAN_M,
    });
    h.run_steps(3);
    let seconds = wait_for_the_models(h);
    println!("the models of the water: {seconds:.1} s");
    let scene = h.state().views.active().scene().expect("a scene");
    let camera = h.state().views.active().camera().expect("a camera");
    let scene = scene.read().expect("the scene");
    let held: Vec<String> = scene
        .models
        .keys()
        .map(ToString::to_string)
        .filter(|path| path.to_lowercase().contains("water"))
        .collect();
    println!("{} models of the water in view: {held:?}", held.len());
    // the surface of a river, a lake or a pond keeps its box: none of the ponds may be a model here
    let ponds: Vec<&String> = held
        .iter()
        .filter(|path| path.to_lowercase().starts_with(PONDS))
        .collect();
    assert!(
        ponds.is_empty(),
        "the view holds a model of a pond: {ponds:?}"
    );
    shots.settle(&scene, &camera, BIG);
    let picture = shots
        .renderer
        .render(&scene, &camera, SIZE)
        .expect("a picture");
    picture
        .save(shots.out.join("final-water.png"))
        .expect("a picture");
    println!(
        "final-water: {} models drawn with {} triangles, {} boxes",
        shots.renderer.models_drawn(),
        shots.renderer.triangles_drawn(),
        shots.renderer.boxes_drawn()
    );
}

/// Puts a few houses of the game around `centre`, reads their models and saves the picture for the corner as
/// `switch-background.png`.
fn houses_picture(h: &mut Harness<'_, NavesApp>, shots: &mut Shots, centre: (f64, f64)) {
    let houses = house_models(h.state());
    println!("{} houses of the game around {centre:?}", houses.len());
    village(h, centre, &houses, 5, 5);
    h.state_mut().views.active_mut().set_focus(ViewFocus {
        center: WorldPoint {
            x: centre.0,
            y: centre.1,
        },
        span_m: CORNER_SPAN_M,
    });
    h.run_steps(3);
    let seconds = wait_for_the_models(h);
    println!("the models of the houses: {seconds:.1} s");
    let scene = h.state().views.active().scene().expect("a scene");
    let camera = h.state().views.active().camera().expect("a camera");
    let scene = scene.read().expect("the scene");
    shots.settle(&scene, &camera, CORNER_SIZE);
    let picture = shots
        .renderer
        .render(&scene, &camera, CORNER_SIZE)
        .expect("a picture");
    picture
        .save(shots.out.join("switch-background.png"))
        .expect("a picture");
    println!(
        "switch-background: {} models drawn with {} triangles, {} boxes",
        shots.renderer.models_drawn(),
        shots.renderer.triangles_drawn(),
        shots.renderer.boxes_drawn()
    );
}

/// The model of a lake: it has no solid pixel in its pictures and keeps its box. The folder of the ponds as a model path
/// prefix.
const LAKE: &str = "dz\\water\\ponds\\lake_50x50.p3d";
const PONDS: &str = "dz\\water\\ponds\\";

/// The picture for the corner of the map, and how far it reaches, in metres.
const CORNER_SIZE: (u32, u32) = (1200, 675);
const CORNER_SPAN_M: f64 = 220.0;

/// How far the water around a place of the picture reaches, in metres, and how far the picture of the water reaches.
const WATER_AROUND_M: f64 = 120.0;
const WATER_SPAN_M: f64 = 300.0;

/// Where on the map a lake, a river and a bed of a stream lie closest together, and what is around it there.
fn busiest_water(app: &NavesApp) -> (f64, f64) {
    let generated = app.generated_roads().expect("the roads are built");
    // 0 a lake, 1 another surface of water, 2 a bed
    let kind = |model: &str| {
        let model = model.to_lowercase();
        if !model.starts_with("dz\\water\\") {
            return None;
        }
        if model.contains("streambed") {
            Some(2)
        } else if model.contains("lake") {
            Some(0)
        } else {
            Some(1)
        }
    };
    let pieces: Vec<(f64, f64, usize)> = generated
        .objects
        .iter()
        .filter_map(|object| kind(&object.model).map(|kind| (object.x, object.y, kind)))
        .collect();
    let count = |kind: usize| pieces.iter().filter(|piece| piece.2 == kind).count();
    println!(
        "{} pieces of water on the map: {} of lakes, {} of rivers and streams, {} beds",
        pieces.len(),
        count(0),
        count(1),
        count(2)
    );
    let around = pieces.iter().map(|(x, y, _)| {
        let mut near = [0_usize; 3];
        for (other_x, other_y, other_kind) in &pieces {
            if (other_x - x).hypot(other_y - y) < WATER_AROUND_M {
                near[*other_kind] += 1;
            }
        }
        (*x, *y, near)
    });
    let (x, y, [lakes, surfaces, beds]) = around
        .max_by_key(|(_, _, near)| {
            // a lake, a river and a bed first, then the most of them
            (
                near.iter().all(|count| *count > 0),
                near[0],
                near[1] + near[2],
            )
        })
        .expect("water on the map");
    println!("around ({x}, {y}): {lakes} of lakes, {surfaces} of rivers and streams, {beds} beds");
    (x, y)
}

/// The path of a wire fence of the game: a model of `dz\structures\walls\` whose pictures draw the fewest of their
/// pixels, which is the net of a fence and not a plank of it.
fn a_wire_fence(app: &NavesApp) -> String {
    let read = app.browser.shared().expect("the models");
    let mut reader = read.catalog.reader();
    let mut nets: Vec<(u64, String)> = Vec::new();
    for model in read.catalog.models() {
        let path = model.path.to_lowercase();
        let name = path.rsplit('\\').next().unwrap_or_default();
        if !path.starts_with("dz\\structures\\walls\\") || !name.starts_with("wall_fen") {
            continue;
        }
        let Ok(one) = reader.read(&model.path) else {
            continue;
        };
        let Ok(mesh) = ModelMesh::from_scene(&one.scene, one.centre) else {
            continue;
        };
        let mut drawn = 0_u64;
        let mut pixels = 0_u64;
        for level in mesh.textures().iter().filter_map(|t| t.levels().first()) {
            pixels += u64::from(level.width()) * u64::from(level.height());
            drawn += u64::try_from(level.pixels().filter(|p| p.0[3] >= 128).count()).unwrap_or(0);
        }
        let share = drawn.saturating_mul(100).checked_div(pixels).unwrap_or(0);
        println!("{name}: {share} % of its pixels are drawn");
        nets.push((share, model.path.clone()));
    }
    nets.sort();
    let (share, path) = nets.first().cloned().expect("a fence of the game");
    println!("the fence: {path}, {share} % of its pixels are drawn");
    path
}

/// The square of 25 m of the map that a metre is in.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the map is a few hundred squares wide"
)]
fn square(v: f64) -> i64 {
    (v / 25.0).round() as i64
}

/// A point of the map, a heading and the height there, where `span` metres of ground are level and no water lies on it.
fn a_level_line(h: &Harness<'_, NavesApp>, span: f64) -> (f64, f64, f64, f64) {
    let generated = h.state().generated_roads().expect("the roads are built");
    let extent = h.state().form.project.map_size_m();
    // the pieces of water, in squares of 25 m, so that a look at the map is quick
    let water: HashSet<(i64, i64)> = generated
        .objects
        .iter()
        .filter(|object| object.model.to_lowercase().starts_with("dz\\water\\"))
        .map(|object| (square(object.x), square(object.y)))
        .collect();
    let wet = |(x, y): (f64, f64)| {
        let (cx, cy) = (square(x), square(y));
        (-1..=1).any(|dx: i64| (-1..=1).any(|dy: i64| water.contains(&(cx + dx, cy + dy))))
    };
    let ground = |(x, y): (f64, f64)| h.state().views.active().terrain_height(WorldPoint { x, y });
    let mut best = (f64::INFINITY, (0.0, 0.0, 0.0, 0.0));
    let roads: Vec<(f64, f64)> = generated
        .objects
        .iter()
        // well inside the map: a line that runs over its edge has no ground to stand on
        .filter(|object| (0.15 * extent..0.85 * extent).contains(&object.x))
        .filter(|object| (0.15 * extent..0.85 * extent).contains(&object.y))
        .filter(|object| object.model.to_lowercase().contains("\\roads\\"))
        .map(|object| (object.x, object.y))
        .step_by(3)
        .collect();
    println!(
        "level lines: {} places beside a road, {} squares of water",
        roads.len(),
        water.len()
    );
    for (x, y) in roads {
        for turn in 0..8 {
            let heading = f64::from(turn) * std::f64::consts::FRAC_PI_4;
            let (sin, cos) = heading.sin_cos();
            let mut heights = Vec::new();
            let mut crossings = 0;
            for t in 0..=8 {
                let at = (
                    x + sin * span * f64::from(t) / 8.0,
                    y + cos * span * f64::from(t) / 8.0,
                );
                if wet(at) {
                    crossings += 1;
                }
                match ground(at) {
                    Some(height) if height.is_finite() => heights.push(height),
                    _ => break,
                }
            }
            if heights.len() < 9 || crossings > 0 {
                continue;
            }
            let low = heights.iter().copied().fold(f64::MAX, f64::min);
            let high = heights.iter().copied().fold(f64::MIN, f64::max);
            if high - low < best.0 {
                best = (high - low, (x, y, heading, low));
            }
        }
    }
    let (spread, line) = best;
    assert!(spread.is_finite(), "no level line without water on it");
    println!(
        "the line: {spread:.1} m of fall over {span} m, at ({:.0}, {:.0}) heading {:.0} degrees, {:.1} m up",
        line.0,
        line.1,
        line.2.to_degrees(),
        line.3
    );
    line
}

/// The models that the view holds, by their paths.
fn held(h: &Harness<'_, NavesApp>) -> Vec<String> {
    let Some(scene) = h.state().views.active().scene() else {
        return Vec::new();
    };
    let scene = scene.read().unwrap();
    scene
        .models
        .keys()
        .map(std::string::ToString::to_string)
        .collect()
}

/// Whether the view holds the model at `path`.
fn loaded(h: &Harness<'_, NavesApp>, path: &str) -> bool {
    let Some(scene) = h.state().views.active().scene() else {
        return false;
    };
    let scene = scene.read().unwrap();
    scene.models.contains_key(path)
}

/// Renders `scene` from `camera` until the card holds every model of it, and gives the picture.
fn rendered(
    renderer: &mut OffscreenRenderer,
    scene: &Scene,
    camera: &Camera,
    size: (u32, u32),
) -> image::RgbaImage {
    for _ in 0..40 {
        let picture = renderer.render(scene, camera, size).unwrap();
        if !renderer.is_sending_models() {
            return picture;
        }
    }
    panic!("the models of the scene do not reach the card");
}

/// Five wire fences of the game in a row, seen from 40 to 160 m: as the view draws them, and as it drew them when every
/// level of a picture was only averaged, side by side.
#[test]
#[ignore = "needs DayZ"]
fn a_wire_fence_from_far_away_in_a_real_project() {
    let mut h = open_in_3d();
    let out = env_path("NAVES_3D_OUT");
    wait(&mut h, "the boxes", |a| has_boxes(a, StandInKind::Prop));
    let fence = a_wire_fence(h.state());
    let (x, y, heading, ground) = a_level_line(&h, 200.0);
    let (sin, cos) = heading.sin_cos();
    // five of them, 30 m apart along the line, each a little to one side so that one does not stand in front of the next
    let mut places = Vec::new();
    for k in 0..5_u32 {
        let along = 40.0 + 30.0 * f64::from(k);
        let aside = if k % 2 == 0 { 7.0 } else { -7.0 };
        places.push((x + sin * along + cos * aside, y + cos * along - sin * aside));
    }
    for (index, spot) in places.iter().enumerate() {
        place(&mut h, &fence, *spot, |new| {
            new.yaw_deg = heading.to_degrees();
        });
        let ground = h
            .state()
            .views
            .active()
            .terrain_height(WorldPoint {
                x: spot.0,
                y: spot.1,
            })
            .unwrap_or(f64::NAN);
        println!("fence {index} at {spot:?}, the ground {ground:.1} m");
    }
    // the view of the window looks at the first of them, so that its threads read the model
    h.state_mut().views.active_mut().set_focus(ViewFocus {
        center: WorldPoint {
            x: places[0].0,
            y: places[0].1,
        },
        span_m: 100.0,
    });
    h.run_steps(3);
    let mut steps = 0;
    while !loaded(&h, &fence) {
        assert!(
            steps < 600,
            "the model of the fence is never read: {:?}",
            held(&h)
        );
        h.step();
        steps += 1;
    }
    println!("the model of the fence is read after {steps} steps");
    // 8 m before the first one and 6 m over the ground, looking along the row through a long lens
    let eye = DVec3::new(x - sin * 8.0, y - cos * 8.0, ground + 6.0);
    let at = DVec3::new(x + sin * 120.0, y + cos * 120.0, ground + 1.0);
    let camera = Camera {
        fov_y: 20.0_f64.to_radians(),
        ..look_at(eye, at)
    };
    let scene = h.state().views.active().scene().unwrap();
    let mut scene = scene.write().unwrap();
    let size = (960, 1080);
    let mut renderer = OffscreenRenderer::new().unwrap();
    println!("adapter: {}", renderer.adapter_name());
    let now = rendered(&mut renderer, &scene, &camera, size);
    println!("as it is: {} models drawn", renderer.models_drawn());
    // the same models, with every level below the largest only averaged: what the view made of them before
    let mut shrunk: BTreeMap<Arc<str>, Arc<ModelMesh>> = (*scene.models).clone();
    {
        let read = h.state().browser.shared().expect("the models");
        let mut reader = read.catalog.reader();
        let one = reader.read(&fence).expect("the fence of the game");
        let mut mesh = ModelMesh::from_scene(&one.scene, one.centre).expect("the fence is a mesh");
        mesh.share(|texture| match texture.levels().first() {
            Some(level) => Arc::new(ModelTexture::new(level)),
            None => Arc::clone(texture),
        });
        shrunk.insert(Arc::from(fence.as_str()), Arc::new(mesh));
    }
    let before_models = std::mem::replace(&mut scene.models, Arc::new(shrunk));
    let mut before = OffscreenRenderer::new().unwrap();
    let then = rendered(&mut before, &scene, &camera, size);
    println!("as it was: {} models drawn", before.models_drawn());
    scene.models = before_models;
    let (width, height) = then.dimensions();
    let mut both = image::RgbaImage::new(width * 2 + 4, height);
    image::imageops::replace(&mut both, &then, 0, 0);
    image::imageops::replace(&mut both, &now, i64::from(width) + 4, 0);
    both.save(out.join("review-fence.png")).unwrap();
    println!(
        "review-fence.png: {} x {height}, before left and after right",
        both.width()
    );
}
