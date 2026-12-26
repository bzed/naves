// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The models of the 3D view: the threads that read them, the memory they may take and the pictures they share.
//! No GPU: the library and the scene are read, nothing is drawn.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};

use dayzmake_core::render::{Scene, Surface, Triangle};
use image::{Rgba, RgbaImage};
use naves_core::objects::PlacedObject;
use naves_core::rocks::ROCK_PRESET;
use naves_export::vegetation_stage::Tilt;
use naves_render::{ModelMesh, ObjectKey};

use super::built::Setup;
use super::stand_ins::marks;
use super::stand_ins::{BARREL, HOUSE, NOBODY_HAS, OAK, TOWER, boxes, generated, in_3d, place};
use super::viewport3d::{camera, run_until};
use super::*;
use crate::gui::shortcuts::ToolId;
use crate::gui::testing::HANG_GUARD;
use crate::gui::trees::TreeIndex;
use crate::gui::viewport::model_library::{MEMORY, ModelLibrary, ModelSource};
use crate::gui::viewport::terrain::screen_of;
use crate::gui::viewport::{ViewFocus, WorldPoint};
use crate::gui::worker::RoadsState;

/// The railway track of the test game, placed by the rail stage and by the user.
const TRACK: &str = "dz\\structures\\rail\\tracks\\rail_tracke_25.p3d";
/// The culvert pipe of the test game.
const PIPE: &str = "dz\\structures\\industrial\\misc\\misc_concretepipe.p3d";

// ---- the library, without a window ----

/// What the fake source gives back for one model.
enum Answer {
    /// The model.
    Mesh(ModelMesh),
    /// The failure that a damaged file gives.
    Failed(String),
    /// The panic that a damaged file gives the reader.
    Panic,
}

/// A source that reads nothing: it says which model it was given and waits for the test to answer it.
#[derive(Clone, Default)]
struct Fake {
    /// The answer of each model, taken by its first read.
    answers: Arc<Mutex<BTreeMap<String, Receiver<Answer>>>>,
    /// The models that the source was given, in the order the threads took them.
    asked: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    /// The sender that answers the read of `path`.
    fn answer(&self, path: &str) -> Sender<Answer> {
        let (answer, answers) = mpsc::channel();
        self.answers
            .lock()
            .unwrap()
            .insert(path.to_string(), answers);
        answer
    }

    /// The models that were read, in order.
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    /// How often `path` was read.
    fn reads(&self, path: &str) -> usize {
        self.asked().iter().filter(|asked| *asked == path).count()
    }
}

impl ModelSource for Fake {
    fn serve(
        &self,
        jobs: &mut dyn Iterator<Item = Arc<str>>,
        done: &mut dyn FnMut(Arc<str>, Result<ModelMesh, String>),
    ) {
        for path in jobs {
            self.asked.lock().unwrap().push(path.to_string());
            // the answer of a model is given once: a second read of it has none
            let answer = self.answers.lock().unwrap().remove(&*path);
            let answer = answer.map(|answer| {
                let deadline = std::time::Instant::now() + HANG_GUARD;
                loop {
                    match answer.recv_timeout(std::time::Duration::from_millis(50)) {
                        Ok(answer) => break Some(answer),
                        Err(RecvTimeoutError::Timeout) => {
                            assert!(std::time::Instant::now() < deadline, "no answer for {path}");
                        }
                        Err(RecvTimeoutError::Disconnected) => break None,
                    }
                }
            });
            match answer.flatten() {
                Some(Answer::Mesh(mesh)) => done(path, Ok(mesh)),
                Some(Answer::Failed(why)) => done(path, Err(why)),
                Some(Answer::Panic) | None => panic!("the model {path} breaks the reader"),
            }
        }
    }
}

/// A scene of `triangles` triangles that `surface` colours.
fn scene(triangles: usize, surface: Surface) -> Scene {
    let corners = (0..triangles).map(|i| {
        #[expect(clippy::cast_precision_loss, reason = "a few thousand triangles")]
        let x = i as f32;
        let points = [[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]];
        let uvs = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        Triangle::new(points, [[0.0, 1.0, 0.0]; 3], uvs, 0)
    });
    Scene::new(corners.collect(), vec![surface])
}

/// A model of `triangles` triangles in one colour.
fn mesh(triangles: usize) -> ModelMesh {
    let scene = scene(triangles, Surface::Colour([200, 100, 50, 255]));
    ModelMesh::from_scene(&scene, [0.0; 3]).unwrap()
}

/// A model of `triangles` triangles with a picture of `colour`, made apart from every other one.
fn picture(triangles: usize, colour: [u8; 4]) -> ModelMesh {
    let picture = RgbaImage::from_pixel(4, 4, Rgba(colour));
    let scene = scene(triangles, Surface::Texture(Arc::new(picture)));
    ModelMesh::from_scene(&scene, [0.0; 3]).unwrap()
}

fn path(name: &str) -> Arc<str> {
    Arc::from(name)
}

/// The bytes of `mesh` alone: its geometry and its pictures.
fn bytes(mesh: &ModelMesh) -> u64 {
    let pictures: u64 = mesh.textures().iter().map(|t| t.bytes()).sum();
    mesh.geometry_bytes().saturating_add(pictures)
}

/// A library over `fake` with `threads` threads and `memory` bytes for models.
fn library(fake: &Fake, threads: usize, memory: u64) -> ModelLibrary {
    let source: Arc<dyn ModelSource> = Arc::new(fake.clone());
    ModelLibrary::new(source, egui::Context::default(), threads, memory)
}

/// Waits until `done` holds; the guard of a test that crosses a thread.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::yield_now();
    }
}

/// Polls `library` until `done` holds.
fn until(library: &mut ModelLibrary, what: &str, mut done: impl FnMut(&ModelLibrary) -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !done(library) {
        assert!(Instant::now() < deadline, "timed out: {what}");
        library.poll();
        std::thread::yield_now();
    }
}

/// Counts the warnings of the library, which it tells on the thread that polls.
#[derive(Clone, Default)]
struct Told(Arc<AtomicUsize>);

impl tracing::Subscriber for Told {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() == tracing::Level::WARN {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn the_nearest_wanted_model_is_read_first() {
    let fake = Fake::default();
    let near = path("a\\near.p3d");
    let far = path("b\\far.p3d");
    let near_answer = fake.answer(&near);
    let far_answer = fake.answer(&far);
    let mut library = library(&fake, 1, MEMORY);
    library.want(&[Arc::clone(&near), Arc::clone(&far)]);
    wait_until("a model to be read", || fake.asked().len() == 1);
    assert_eq!(
        fake.asked(),
        [near.to_string()],
        "the nearest of the wanted is first"
    );
    near_answer.send(Answer::Mesh(mesh(2))).ok();
    until(&mut library, "the near model", |library| {
        library.triangles(&near).is_some()
    });
    wait_until("the far one to follow", || fake.asked().len() == 2);
    assert_eq!(fake.asked(), [near.to_string(), far.to_string()]);
    far_answer.send(Answer::Mesh(mesh(2))).ok();
    until(&mut library, "both models", |library| {
        library.triangles(&far).is_some()
    });
}

#[test]
fn a_model_is_read_once() {
    let fake = Fake::default();
    let house = path("dz\\structures\\residential\\house.p3d");
    let answer = fake.answer(&house);
    let mut library = library(&fake, 1, MEMORY);
    library.want(std::slice::from_ref(&house));
    wait_until("the model to be read", || fake.asked().len() == 1);
    answer.send(Answer::Mesh(mesh(3))).ok();
    until(&mut library, "the model", |library| {
        library.triangles(&house).is_some()
    });
    for _ in 0..5 {
        library.poll();
        library.want(std::slice::from_ref(&house));
    }
    assert_eq!(
        fake.reads(&house),
        1,
        "a model that is loaded is not read again"
    );
    assert_eq!(library.triangles(&house), Some(3));
    assert!(!library.is_reading());
}

#[test]
fn a_failed_model_is_not_read_again_and_told_once() {
    let fake = Fake::default();
    let broken = path("a\\broken.p3d");
    let answer = fake.answer(&broken);
    let told = Told::default();
    let count = Arc::clone(&told.0);
    let mut library = library(&fake, 1, MEMORY);
    tracing::subscriber::with_default(told, || {
        library.want(std::slice::from_ref(&broken));
        wait_until("the model to be read", || fake.asked().len() == 1);
        answer
            .send(Answer::Failed("the model is damaged".to_string()))
            .ok();
        until(&mut library, "the failure", |library| !library.is_reading());
        for _ in 0..5 {
            library.poll();
            library.want(std::slice::from_ref(&broken));
        }
    });
    assert_eq!(fake.reads(&broken), 1, "a failed model is not tried again");
    assert_eq!(library.triangles(&broken), None);
    assert_eq!(count.load(Ordering::SeqCst), 1, "the failure is told once");
}

#[test]
fn equal_textures_are_held_once() {
    let fake = Fake::default();
    let one = path("a\\one.p3d");
    let other = path("b\\two.p3d");
    let one_answer = fake.answer(&one);
    let other_answer = fake.answer(&other);
    let mut library = library(&fake, 1, MEMORY);
    library.want(&[Arc::clone(&one), Arc::clone(&other)]);
    wait_until("the first model", || fake.asked().len() == 1);
    // the same picture, made apart in each model
    one_answer
        .send(Answer::Mesh(picture(2, [10, 20, 30, 255])))
        .ok();
    wait_until("the second model", || fake.asked().len() == 2);
    other_answer
        .send(Answer::Mesh(picture(2, [10, 20, 30, 255])))
        .ok();
    until(&mut library, "both models", |library| {
        library.loaded().len() == 2
    });
    let loaded = library.loaded();
    let first = &loaded[&one].textures()[0];
    let second = &loaded[&other].textures()[0];
    assert!(
        Arc::ptr_eq(first, second),
        "one picture is held once: {} and {}",
        first.id(),
        second.id()
    );
}

#[test]
fn the_longest_unwanted_model_goes_first() {
    let fake = Fake::default();
    let (a, b, c) = (
        path("a\\wanted first.p3d"),
        path("b\\wanted after it.p3d"),
        path("c\\small.p3d"),
    );
    let (a_answer, b_answer, c_answer) = (fake.answer(&a), fake.answer(&b), fake.answer(&c));
    // two of the large ones and a small one: the memory takes 2.2 of the large ones
    let (a_mesh, b_mesh, c_mesh) = (mesh(1000), mesh(1000), mesh(400));
    let limit = bytes(&a_mesh).saturating_mul(22) / 10;
    let mut library = library(&fake, 1, limit);
    library.want(std::slice::from_ref(&a));
    wait_until("the first model", || fake.asked().len() == 1);
    a_answer.send(Answer::Mesh(a_mesh)).ok();
    until(&mut library, "the first model", |library| {
        library.loaded().len() == 1
    });
    library.want(std::slice::from_ref(&b));
    wait_until("the second model", || fake.asked().len() == 2);
    b_answer.send(Answer::Mesh(b_mesh)).ok();
    until(&mut library, "both models", |library| {
        library.loaded().len() == 2
    });
    // the small one is wanted now, and both of the others are not
    library.want(std::slice::from_ref(&c));
    wait_until("the small model", || fake.asked().len() == 3);
    c_answer.send(Answer::Mesh(c_mesh)).ok();
    until(&mut library, "the small model", |library| {
        library.triangles(&c).is_some()
    });
    // the room it takes is not there: the model that was wanted longest ago goes first
    for _ in 0..3 {
        library.poll();
        library.want(std::slice::from_ref(&c));
    }
    let loaded: Vec<&str> = library.loaded().keys().map(|path| &**path).collect();
    assert_eq!(loaded, [&*b, &*c], "the longest unwanted one went first");
    // and what went is read again only when there is room for it
    library.want(&[Arc::clone(&a)]);
    assert_eq!(
        fake.reads(&a),
        1,
        "a model over the memory is not read again"
    );
}

#[test]
fn models_beyond_the_memory_are_not_read_in_circles() {
    let fake = Fake::default();
    let wanted = [path("a\\one.p3d"), path("b\\two.p3d"), path("c\\three.p3d")];
    let answers = [
        fake.answer(&wanted[0]),
        fake.answer(&wanted[1]),
        fake.answer(&wanted[2]),
    ];
    let one = mesh(1000);
    // exactly two of the three fit
    let limit = bytes(&one).saturating_mul(2);
    let mut library = library(&fake, 1, limit);
    library.want(&wanted);
    wait_until("the first model", || fake.asked().len() == 1);
    answers[0].send(Answer::Mesh(one)).ok();
    wait_until("the second model", || fake.asked().len() == 2);
    answers[1].send(Answer::Mesh(mesh(1000))).ok();
    until(&mut library, "two models", |library| {
        library.loaded().len() == 2
    });
    for _ in 0..20 {
        library.poll();
        library.want(&wanted);
    }
    assert!(
        fake.reads(&wanted[2]) <= 1,
        "the model beyond the memory is read at most once: {}",
        fake.reads(&wanted[2])
    );
    assert!(library.triangles(&wanted[2]).is_none(), "it keeps its box");
    assert_eq!(library.loaded().len(), 2, "the memory holds two of them");
}

#[test]
fn a_panic_while_reading_costs_one_model() {
    let fake = Fake::default();
    let broken = path("a\\breaks the reader.p3d");
    let one = path("b\\one.p3d");
    let two = path("c\\two.p3d");
    let broken_answer = fake.answer(&broken);
    let one_answer = fake.answer(&one);
    let two_answer = fake.answer(&two);
    let mut library = library(&fake, 1, MEMORY);
    let wanted = [Arc::clone(&broken), Arc::clone(&one), Arc::clone(&two)];
    library.want(&wanted);
    wait_until("the broken model", || fake.asked().len() == 1);
    broken_answer.send(Answer::Panic).ok();
    wait_until("the second model", || fake.asked().len() == 2);
    one_answer.send(Answer::Mesh(mesh(3))).ok();
    until(&mut library, "the model after it", |library| {
        library.triangles(&one).is_some()
    });
    assert!(!library.is_reading(), "the thread goes on after the panic");
    library.want(&wanted);
    wait_until("the third model", || fake.asked().len() == 3);
    two_answer.send(Answer::Mesh(mesh(3))).ok();
    until(&mut library, "the last model", |library| {
        library.triangles(&two).is_some()
    });
    assert!(
        library.triangles(&broken).is_none(),
        "the broken one keeps its box"
    );
    assert_eq!(fake.reads(&broken), 1, "and is not read again");
}

#[test]
fn a_read_model_repaints_the_window() {
    let frames = Arc::new(AtomicUsize::new(0));
    let ctx = egui::Context::default();
    let waited = Arc::clone(&frames);
    ctx.set_repaint_observer(move |_| {
        waited.fetch_add(1, Ordering::SeqCst);
    });
    let fake = Fake::default();
    let house = path("a\\house.p3d");
    let answer = fake.answer(&house);
    let source: Arc<dyn ModelSource> = Arc::new(fake.clone());
    let mut library = ModelLibrary::new(source, ctx, 1, MEMORY);
    library.want(std::slice::from_ref(&house));
    wait_until("the model to be read", || fake.asked().len() == 1);
    let before = frames.load(Ordering::SeqCst);
    answer.send(Answer::Mesh(mesh(2))).ok();
    until(&mut library, "the model", |library| {
        library.triangles(&house).is_some()
    });
    wait_until("the frame that it asks for", || {
        frames.load(Ordering::SeqCst) > before
    });
}

#[test]
fn a_settled_library_asks_for_no_more_frames() {
    let frames = Arc::new(AtomicUsize::new(0));
    let ctx = egui::Context::default();
    let waited = Arc::clone(&frames);
    ctx.set_repaint_observer(move |_| {
        waited.fetch_add(1, Ordering::SeqCst);
    });
    let fake = Fake::default();
    let house = path("a\\house.p3d");
    let barn = path("b\\barn.p3d");
    let house_answer = fake.answer(&house);
    let barn_answer = fake.answer(&barn);
    let source: Arc<dyn ModelSource> = Arc::new(fake.clone());
    let mut library = ModelLibrary::new(source, ctx, 1, MEMORY);
    let models = [Arc::clone(&house), Arc::clone(&barn)];
    library.want(&models);
    wait_until("the first model", || fake.asked().len() == 1);
    house_answer.send(Answer::Mesh(mesh(2))).ok();
    wait_until("the second model", || fake.asked().len() == 2);
    let before = frames.load(Ordering::SeqCst);
    barn_answer.send(Answer::Mesh(mesh(2))).ok();
    until(&mut library, "both models", |library| {
        library.loaded().len() == 2
    });
    // the frame of the last model comes; nothing is left to read after it
    wait_until("the last frame that it asks for", || {
        frames.load(Ordering::SeqCst) > before
    });
    let settled = frames.load(Ordering::SeqCst);
    for _ in 0..20 {
        library.poll();
        library.want(&models);
    }
    assert_eq!(
        frames.load(Ordering::SeqCst),
        settled,
        "a view with all its models stands still"
    );
}

#[test]
fn a_new_catalogue_drops_what_the_old_one_reads() {
    let old = Fake::default();
    let new = Fake::default();
    let house = path("a\\house.p3d");
    let old_answer = old.answer(&house);
    let new_answer = new.answer(&house);
    let mut old_library = library(&old, 1, MEMORY);
    let mut new_library = library(&new, 1, MEMORY);
    old_library.want(std::slice::from_ref(&house));
    new_library.want(std::slice::from_ref(&house));
    wait_until("both catalogues to be read", || {
        old.asked().len() == 1 && new.asked().len() == 1
    });
    // the answer of the old catalogue comes last: only the one it belongs to may show it
    let new_mesh = picture(4, [0, 200, 0, 255]);
    let new_id = new_mesh.id();
    new_answer.send(Answer::Mesh(new_mesh)).ok();
    until(
        &mut new_library,
        "the model of the new catalogue",
        |library| library.loaded().len() == 1,
    );
    let old_mesh = picture(9, [200, 0, 0, 255]);
    let old_id = old_mesh.id();
    old_answer.send(Answer::Mesh(old_mesh)).ok();
    until(
        &mut old_library,
        "the model of the old catalogue",
        |library| library.loaded().len() == 1,
    );
    assert_eq!(new_library.loaded()[&house].id(), new_id);
    assert_eq!(old_library.loaded()[&house].id(), old_id);
    assert_ne!(
        new_library.triangles(&house),
        old_library.triangles(&house),
        "the models of the two catalogues are apart"
    );
}

// ---- the library in the window ----

/// The library of models of the 3D view.
fn model_library(app: &NavesApp) -> Option<&ModelLibrary> {
    app.views.active().model_library()
}

/// A rock of the test game, standing on the ground with the layer of the trees.
fn with_a_rock(s: &mut Setup) -> ObjectKey {
    let rock = PlacedObject {
        id: Some(format!("{ROCK_PRESET}/big:21:20/0").parse().unwrap()),
        model: BARREL.to_string(),
        x: 760.0,
        y: 640.0,
        yaw: 0.7,
        scale: 1.5,
    };
    let mut changed = (*generated(&s.h)).clone();
    changed.rocks.objects.push(rock.clone());
    changed.rocks.zeros_m.push(500.0);
    changed.rocks.tilts.push(Tilt::default());
    let app = s.h.state_mut();
    app.rock_index = TreeIndex::rocks(&changed.rocks.objects);
    app.roads = RoadsState::Ready(Arc::new(changed));
    s.h.run_steps(2);
    ObjectKey::Built(rock.id.clone().unwrap())
}

#[test]
fn houses_and_props_are_models_and_nothing_else() {
    let mut s = in_3d();
    let rock = with_a_rock(&mut s);
    let mut kinds: Vec<(ObjectKey, String, bool)> = Vec::new();
    for model in [HOUSE, TOWER, BARREL, TRACK, PIPE] {
        let key = place(&mut s.h, model, (700.0, 640.0), |_| {});
        kinds.push((key, model.to_string(), true));
    }
    for model in [OAK, NOBODY_HAS] {
        let key = place(&mut s.h, model, (700.0, 640.0), |_| {});
        kinds.push((key, model.to_string(), false));
    }
    let catalog = s.h.state().catalog.clone().unwrap();
    let (bridge, part) = (
        catalog.bridges()[0].model.clone(),
        catalog.junctions().next().unwrap().model.clone(),
    );
    for model in [bridge, part] {
        let key = place(&mut s.h, &model, (700.0, 640.0), |_| {});
        kinds.push((key, model, false));
    }
    kinds.push((rock, BARREL.to_string(), true));
    let now = boxes(&s.h);
    for (key, model, is_a_model) in kinds {
        let named = now[&key].model.clone();
        assert_eq!(named.is_some(), is_a_model, "{model}: {named:?}");
        if let Some(named) = named {
            assert!(
                named.as_ref().eq_ignore_ascii_case(&model),
                "{named} is not {model}"
            );
        }
    }
}

#[test]
fn a_placed_house_shows_its_model_without_a_build() {
    let mut s = in_3d();
    let focus = ViewFocus {
        center: WorldPoint { x: 700.0, y: 640.0 },
        span_m: 60.0,
    };
    s.h.state_mut().views.active_mut().set_focus(focus);
    s.h.run_steps(2);
    let roads = generated(&s.h);
    let key = place(&mut s.h, HOUSE, (700.0, 640.0), |_| {});
    let named = boxes(&s.h)[&key]
        .model
        .clone()
        .expect("the house is a model");
    run_until(&mut s.h, |app| {
        let scene = app.views.active().scene().expect("a scene");
        let scene = scene.read().unwrap();
        scene.models.contains_key(&*named)
    });
    let scene = s.h.state().views.active().scene().expect("a scene");
    let scene = scene.read().unwrap();
    let mesh = &scene.models[&*named];
    assert!(mesh.triangles() > 0, "the model has triangles");
    drop(scene);
    assert!(
        Arc::ptr_eq(&roads, &generated(&s.h)),
        "the roads were not built again"
    );
}

#[test]
fn the_model_at_the_pointer_is_read_first() {
    let mut s = in_3d();
    s.h.state_mut().tool = ToolId::SELECT;
    let focus = ViewFocus {
        center: WorldPoint { x: 700.0, y: 640.0 },
        span_m: 40.0,
    };
    s.h.state_mut().views.active_mut().set_focus(focus);
    s.h.run_steps(2);
    let near = place(&mut s.h, TOWER, (700.0, 640.0), |_| {});
    let far = place(&mut s.h, HOUSE, (712.0, 652.0), |_| {});
    let (near_path, far_path) = {
        let now = boxes(&s.h);
        (
            now[&near].model.clone().expect("the tower is a model"),
            now[&far].model.clone().expect("the house is a model"),
        )
    };
    // the pointer on the far one, which a camera would read last
    let before = {
        let scene = s.h.state().views.active().scene().expect("a scene");
        let scene = scene.read().unwrap();
        scene.models[&*far_path].id()
    };
    let on_the_house = |s: &Setup| {
        let corners = boxes(&s.h)[&far].corners().expect("a box");
        let roof = (corners[4] + corners[6]) / 2.0;
        screen_of(&camera(&s.h), s.h.state().seen_rect, roof)
    };
    // the catalogue is read again: the library of the new one starts empty and reads in the order of the pointer
    s.h.state_mut().reload_models();
    let deadline = Instant::now() + HANG_GUARD;
    loop {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the new models"
        );
        // the pointer stays on the house while the window changes under it
        if let Some(pos) = on_the_house(&s) {
            s.h.hover_at(pos);
        }
        s.h.run_steps(1);
        let read = {
            let scene = s.h.state().views.active().scene().expect("a scene");
            let scene = scene.read().unwrap();
            scene.models.get(&*far_path).map(|mesh| mesh.id())
        };
        if read.is_some_and(|id| id != before) {
            break;
        }
    }
    assert_eq!(
        marks(&s.h).hovered,
        Some(far.clone()),
        "the pointer is on the house"
    );
    let asked = model_library(s.h.state()).expect("a library").asked();
    assert_eq!(
        asked.first().map(|path| &**path),
        Some(&*far_path),
        "the model at the pointer is wanted first: {asked:?}"
    );
    assert!(
        asked.contains(&near_path),
        "the other one is read as well: {asked:?}"
    );
}
