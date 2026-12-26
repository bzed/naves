// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The edit session holds the object edits as its third file: one gesture is one undo step across the three files, a
//! failed save leaves the others as they were, and the first object edit moves `edits/overrides.toml` over.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use naves_core::catalog::testing::synthetic_catalog;
use naves_core::catalog::{Family, PieceKind};
use naves_core::edits::objects::ObjectAction;
use naves_core::edits::{
    Attached, By, Height, HeightMode, NewModel, NewShape, ObjectEdits, ShapeKind, Stage,
};
use naves_core::forestry::FOREST_PRESET;
use naves_core::heightmap::MapGeo;
use naves_core::objects::Tilt;
use naves_core::objects::{ObjectId, Override, Overrides, PinnedEdit, PlacedObject};
use naves_core::power::POWER_PRESET;
use naves_core::power::models::{HV_TOWER, WOOD5};
use naves_export::generate::generate;
use naves_export::testing::FakeEnv;

use super::edit::wait_for_the_session;
use super::*;
use crate::gui::edit::hit::Target;
use crate::gui::edit::{EditSession, EditState};
use crate::gui::testing::FakeViewport;
use crate::gui::viewport::{Pointed, ViewEvent, Viewport, WorldPoint};
use crate::gui::worker::{HeightmapState, RoadsState};

/// A straight road piece of the synthetic catalog, so that the build can place the model.
fn straight_piece() -> String {
    synthetic_catalog()
        .pieces(Family::Asf3)
        .iter()
        .filter(|piece| piece.kind == PieceKind::Straight)
        .map(|piece| piece.model.clone())
        .find(|model| model.contains("_25"))
        .unwrap()
}

/// A placed model of the fixture project at the map point `(x, y)`.
fn model_at(frame: &MapGeo, x: f64, y: f64) -> NewModel {
    NewModel {
        model: straight_piece(),
        at: frame.to_geo(x, y).unwrap(),
        yaw_deg: 30.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        scale: 1.0,
        height: HeightMode::Ground,
        earthwork: None,
        by: By::User,
    }
}

/// A flat pad of 100 m by 100 m around `(750, 750)`, to be attached to something.
fn pad(frame: &MapGeo) -> NewShape {
    let ring = [
        (700.0, 700.0),
        (800.0, 700.0),
        (800.0, 800.0),
        (700.0, 800.0),
    ]
    .iter()
    .map(|&(x, y)| frame.to_geo(x, y).unwrap())
    .collect();
    NewShape {
        kind: ShapeKind::Pad,
        ring,
        line: Vec::new(),
        width_m: None,
        target: Some(Height::Offset(3.0)),
        from: None,
        to: None,
        height_m: None,
        blend_m: 10.0,
        stage: Stage::Ground,
        attached: None,
        by: By::User,
    }
}

/// A session on the roads of the Königssee fixture, watching its edit files.
fn session(root: &Path) -> (EditSession, PathBuf) {
    let dir = with_roads(root);
    let project = Project::load(&dir).unwrap();
    let source = naves_export::generate::read_source(&dir, &project).unwrap();
    let mut session = EditSession::new(source);
    session.watch(&dir);
    (session, dir)
}

/// One gesture that writes all three edit files: a drawn way with a pad, and a placed model.
fn write_all_three(session: &mut EditSession, dir: &Path) -> Result<(), String> {
    session.apply(dir, |snap, source| {
        let a = snap.ways.new_node(47.55, 12.97, By::User)?;
        let b = snap.ways.new_node(47.551, 12.97, By::User)?;
        let tags = [("highway".to_string(), "track".to_string())].into();
        let way = snap.ways.add_way(tags, vec![a, b], By::User)?;
        let mut shape = pad(&source.frame);
        shape.attached = Some(Attached::Way(way));
        snap.terrain.add_shape(shape)?;
        snap.objects
            .add_model(model_at(&source.frame, 750.0, 750.0))?;
        Ok(())
    })
}

/// The `overrides.toml` entry of `object`, in map metres.
fn pinned_edit(object: &PlacedObject, what: Override) -> PinnedEdit {
    PinnedEdit {
        id: object.id.clone().unwrap(),
        generated_model: object.model.clone(),
        generated_at: (object.x, object.y),
        generated_yaw: object.yaw,
        edit: what,
    }
}

#[test]
fn undo_restores_three_files() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    super::edit::wait_for_the_session(&mut app);
    let frame = app.edit.session().unwrap().source.frame.clone();
    let model = model_at(&frame, 750.0, 750.0);
    let id = app
        .edit_objects(|objects, _| objects.add_model(model))
        .unwrap();
    // a shape under the model, drawn by hand: the same session
    app.edit_snapshot(|snapshot, _| {
        let mut shape = pad(&frame);
        shape.attached = Some(Attached::Model(id));
        snapshot.terrain.add_shape(shape).map(|_| ())
    })
    .unwrap();
    let objects = std::fs::read(dir.join("edits/objects.toml")).unwrap();
    let terrain = std::fs::read(dir.join("edits/terrain.toml")).unwrap();
    app.delete_object(id).unwrap();
    {
        let session = app.edit.session().unwrap();
        assert!(
            session.source.objects.models.is_empty(),
            "the model is gone"
        );
        assert!(
            session.source.terrain.shapes.is_empty(),
            "its shape went with it"
        );
    }
    app.undo();
    assert_eq!(
        std::fs::read(dir.join("edits/objects.toml")).unwrap(),
        objects
    );
    assert_eq!(
        std::fs::read(dir.join("edits/terrain.toml")).unwrap(),
        terrain
    );
    let session = app.edit.session().unwrap();
    assert_eq!(session.source.objects.models.len(), 1);
    assert_eq!(session.source.terrain.shapes.len(), 1);
}

#[test]
fn a_failed_third_save_restores_the_others() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    write_all_three(&mut session, &dir).unwrap();
    let ways = std::fs::read(dir.join("edits/ways.toml")).unwrap();
    let terrain = std::fs::read(dir.join("edits/terrain.toml")).unwrap();
    // the objects file cannot be replaced: it is a directory now
    std::fs::remove_file(dir.join("edits/objects.toml")).unwrap();
    std::fs::create_dir(dir.join("edits/objects.toml")).unwrap();
    session.watch(&dir);
    let before = session.source.objects.clone();
    let error = write_all_three(&mut session, &dir).unwrap_err();
    assert!(error.starts_with("Could not save the edit: "), "{error}");
    assert_eq!(std::fs::read(dir.join("edits/ways.toml")).unwrap(), ways);
    assert_eq!(
        std::fs::read(dir.join("edits/terrain.toml")).unwrap(),
        terrain
    );
    assert_eq!(session.source.objects, before);
    assert_eq!(session.source.terrain.shapes.len(), 1, "the session too");
}

#[test]
fn the_first_object_edit_migrates_overrides() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let project = Project::load(&dir).unwrap();
    let tools = FakeEnv::new(&root.path().join("fake")).unwrap().tools();
    let quiet = |_: &str| {};
    // the objects the build makes: two of them take an edit of the old file
    let plain = generate(&dir, &project, &tools, &quiet).unwrap();
    let mut generated = plain.objects.iter().filter(|o| o.id.is_some());
    let moved = generated.next().unwrap().clone();
    let deleted = generated.next().unwrap().clone();
    let overrides = Overrides {
        edits: vec![
            pinned_edit(
                &moved,
                Override::Moved {
                    x: moved.x + 5.0,
                    y: moved.y,
                    yaw: 1.0,
                },
            ),
            pinned_edit(&deleted, Override::Deleted),
        ],
    };
    overrides.save(&dir).unwrap();
    // the build as the old file has it
    let before = generate(&dir, &project, &tools, &quiet).unwrap();
    let mut app = app(root.path(), &dir);
    super::edit::wait_for_the_session(&mut app);
    let frame = app.edit.session().unwrap().source.frame.clone();
    let model = model_at(&frame, 750.0, 750.0);
    app.edit_objects(|objects, _| objects.add_model(model.clone()))
        .unwrap();
    // the entries of the old file are in the new one, and the old file is kept
    let saved = ObjectEdits::load(&dir).unwrap();
    assert_eq!(saved.objects.len(), 2, "the two edits moved over");
    assert_eq!(saved.models.len(), 1);
    assert_eq!(saved.models.first().unwrap().model, model.model);
    assert!(
        dir.join("edits/overrides.toml.migrated").is_file(),
        "the old file is kept, renamed"
    );
    assert!(!dir.join("edits/overrides.toml").exists());
    // the next edit does not rename over the file that is already there
    let other = model_at(&frame, 800.0, 800.0);
    app.edit_objects(|objects, _| objects.add_model(other).map(|_| ()))
        .unwrap();
    assert!(dir.join("edits/overrides.toml.migrated").is_file());
    assert!(!dir.join("edits/overrides.toml.migrated.1").exists());
    // and the build makes the objects it made before, plus the two models
    let after = generate(&dir, &project, &tools, &quiet).unwrap();
    assert_eq!(after.objects.len(), before.objects.len() + 2);
    for object in &before.objects {
        // the position of an edit comes back through degrees, so it is compared as a distance
        let now = after
            .objects
            .iter()
            .find(|o| o.id == object.id && o.model == object.model)
            .unwrap_or_else(|| panic!("{object:?} is not in the build any more"));
        let moved = (now.x - object.x).hypot(now.y - object.y);
        assert!(moved < 1e-3, "{object:?} moved by {moved} m");
        assert!(
            (now.yaw - object.yaw).abs() < 1e-6,
            "{object:?} was turned to {}",
            now.yaw
        );
        assert!((now.scale - object.scale).abs() < 1e-9, "{object:?} scaled");
    }
    assert_eq!(after.objects_report.placed, 2, "the placed models");
}

#[test]
fn undo_after_the_migration_keeps_the_old_edits() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let project = Project::load(&dir).unwrap();
    let tools = FakeEnv::new(&root.path().join("fake")).unwrap().tools();
    let quiet = |_: &str| {};
    // two objects of the build take an edit of the old file
    let plain = generate(&dir, &project, &tools, &quiet).unwrap();
    let mut generated = plain.objects.iter().filter(|o| o.id.is_some());
    let moved = generated.next().unwrap().clone();
    let deleted = generated.next().unwrap().clone();
    let overrides = Overrides {
        edits: vec![
            pinned_edit(
                &moved,
                Override::Moved {
                    x: moved.x + 5.0,
                    y: moved.y,
                    yaw: 1.0,
                },
            ),
            pinned_edit(&deleted, Override::Deleted),
        ],
    };
    overrides.save(&dir).unwrap();
    let source = naves_export::generate::read_source(&dir, &project).unwrap();
    let mut session = EditSession::new(source);
    session.watch(&dir);
    let frame = session.source.frame.clone();
    // the first object edit moves the old file over in the same step
    session
        .apply(&dir, |snapshot, _| {
            snapshot.objects.add_model(model_at(&frame, 750.0, 750.0))
        })
        .unwrap();
    let saved = ObjectEdits::load(&dir).unwrap();
    assert_eq!(saved.objects.len(), 2, "the old file was migrated");
    assert_eq!(saved.models.len(), 1);
    // undo takes back the model, not the entries the migration moved over
    assert!(session.undo(&dir).unwrap());
    let undone = ObjectEdits::load(&dir).unwrap();
    assert_eq!(undone.objects, saved.objects, "the migrated entries stay");
    assert!(undone.models.is_empty(), "the placed model is gone");
    assert_eq!(
        session.source.objects.objects, saved.objects,
        "the session kept them too"
    );
    assert!(dir.join("edits/overrides.toml.migrated").is_file());
    assert!(
        !dir.join("edits/overrides.toml").exists(),
        "the old file does not come back"
    );
    // redo gives the model back, with the id it had
    assert!(session.redo(&dir).unwrap());
    assert_eq!(ObjectEdits::load(&dir).unwrap(), saved);
}

#[test]
fn an_outside_change_to_objects_is_not_overwritten() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    super::edit::wait_for_the_session(&mut app);
    let frame = app.edit.session().unwrap().source.frame.clone();
    let model = model_at(&frame, 750.0, 750.0);
    let id = app
        .edit_objects(|objects, _| objects.add_model(model))
        .unwrap();
    // somebody else writes the file
    let written = "format = 1\nnext_id = 1\n";
    std::fs::write(dir.join("edits/objects.toml"), written).unwrap();
    let error = app
        .edit_objects(|objects, _| objects.delete(id))
        .unwrap_err();
    assert!(
        error.contains("edits/objects.toml was changed outside Náves; it is read again"),
        "{error}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("edits/objects.toml")).unwrap(),
        written
    );
    assert!(matches!(app.edit, EditState::Loading));
    super::edit::wait_for_the_session(&mut app);
    assert_eq!(
        app.edit.session().unwrap().source.objects.models.len(),
        0,
        "the file the session read again has no model"
    );
    app.refresh_problems();
    assert!(
        app.problems
            .rows
            .iter()
            .any(|p| p.message.contains("edits/objects.toml was changed outside"))
    );
}

#[test]
fn the_objects_level_has_a_layer_of_the_generated_objects() {
    let def = crate::gui::levels::BUILT
        .iter()
        .find(|d| d.level == crate::gui::levels::Level::Objects)
        .unwrap();
    let names: Vec<&str> = def.layers.iter().map(|l| l.name).collect();
    assert_eq!(names, ["Objects", "Trees"]);
    assert_eq!(def.layers[0].layer, MapLayer::Objects);
}

#[test]
fn the_generated_objects_are_drawn_with_the_default_settings() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir).with_preferences(root.path().join("settings.toml"));
    wait_for_the_roads(&mut app);
    let RoadsState::Ready(generated) = &app.roads else {
        panic!("the roads are not there");
    };
    assert_ne!(generated.objects.len(), 0);
    // an outline for every object and the deck of every bridge
    assert_eq!(
        generated.footprints.len(),
        generated.objects.len() + generated.spans.len()
    );
    let drawn: Vec<MapLayer> = app.drawn_layers().iter().map(|l| l.layer).collect();
    assert!(drawn.contains(&MapLayer::Objects), "{drawn:?}");
}

/// A pole of the power lines is an object like any other: it is picked, says where it comes from, is moved and reset.
/// The stage is off in a real build, so the test puts a pole into the build the editor holds.
#[test]
fn a_pole_can_be_moved_and_reset() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
            && !matches!(h.state().roads, RoadsState::Generating)
    });
    let generated = h.state().generated_roads().expect("the roads are built");
    // a place 60 m from every object of the build
    let size = h.state().form.project.map_size_m();
    let (x, y) = (1..20)
        .flat_map(|i| {
            (1..20).map(move |j| (f64::from(i) * size / 20.0, f64::from(j) * size / 20.0))
        })
        .find(|&(x, y)| {
            generated
                .objects
                .iter()
                .all(|o| (o.x - x).hypot(o.y - y) > 60.0)
        })
        .expect("a place without objects");
    let id = ObjectId {
        preset: POWER_PRESET.to_string(),
        feature: "way/10/after/5".to_string(),
        slot: 1,
    };
    inject_pole(h.state_mut(), &id, (x, y), 0.0);
    h.run_steps(2);
    // the level of the objects
    h.key_press(Key::Num7);
    h.run_steps(3);
    let send = |h: &mut egui_kittest::Harness<'static, NavesApp>, events: &[ViewEvent]| {
        handle.borrow_mut().queued.extend_from_slice(events);
        h.run_steps(3);
    };
    let at = WorldPoint { x, y };
    let modifiers = Modifiers::NONE;
    send(
        &mut h,
        &[ViewEvent::Click {
            at,
            modifiers,
            on: Pointed::flat(at),
        }],
    );
    let selection = h.state().selection.clone().expect("the pole is picked");
    assert_eq!(selection.target, Some(Target::Built(id.clone())));
    assert_eq!(
        selection.origin.as_deref(),
        Some("Pole of the power line way/10.")
    );
    h.key_press(Key::G);
    h.run_steps(3);
    let to = WorldPoint {
        x: x + 6.0,
        y: y + 6.0,
    };
    send(
        &mut h,
        &[
            ViewEvent::Press {
                at,
                modifiers,
                on: Pointed::flat(at),
            },
            ViewEvent::Drag {
                at: to,
                modifiers,
                on: Pointed::flat(to),
            },
            ViewEvent::Release {
                at: to,
                modifiers,
                on: Pointed::flat(to),
            },
        ],
    );
    let saved = ObjectEdits::load(&dir).unwrap();
    assert_eq!(saved.objects.len(), 1, "{:?}", saved.objects);
    assert_eq!(saved.objects[0].object, id);
    assert!(matches!(saved.objects[0].edit, ObjectAction::Moved { .. }));
    h.get_by_role_and_label(Role::Button, "Reset")
        .scroll_to_me();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Reset").click();
    h.run_steps(3);
    assert_eq!(ObjectEdits::load(&dir).unwrap().objects.len(), 0);
}

/// A tower of a high voltage line is called a tower where its origin is told.
#[test]
fn a_tower_says_that_it_is_a_tower() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let app = app(root.path(), &dir);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
            && !matches!(h.state().roads, RoadsState::Generating)
    });
    let id = ObjectId {
        preset: POWER_PRESET.to_string(),
        feature: "node/7".to_string(),
        slot: 0,
    };
    inject(h.state_mut(), &id, HV_TOWER.path, (750.0, 750.0), 0.0);
    h.key_press(Key::Num7);
    h.run_steps(3);
    handle.borrow_mut().queued.push(ViewEvent::Click {
        at: WorldPoint { x: 750.0, y: 750.0 },
        modifiers: Modifiers::NONE,
        on: Pointed::flat(WorldPoint { x: 750.0, y: 750.0 }),
    });
    h.run_steps(3);
    let selection = h.state().selection.clone().expect("the tower is picked");
    assert_eq!(
        selection.origin.as_deref(),
        Some("Tower of the power line node/7.")
    );
}

/// Puts a forest object into the build the editor holds.
pub(super) fn inject_forest(app: &mut NavesApp, id: &ObjectId, (x, y): (f64, f64)) {
    let mut changed = (*app.generated_roads().expect("the roads are built")).clone();
    changed.forestry.objects.push(PlacedObject {
        id: Some(id.clone()),
        model: STAND.to_string(),
        x,
        y,
        yaw: 0.0,
        scale: 1.0,
    });
    changed.forestry.zeros_m.push(0.0);
    changed.forestry.tilts.push(Tilt::default());
    app.roads = RoadsState::Ready(std::sync::Arc::new(changed));
}

pub(super) const STAND: &str = "dz\\structures\\residential\\misc\\misc_deerstand1.p3d";

/// The hunting stands and the other forest objects are objects like the poles: picked, told where they come from,
/// moved, taken away and reset. The editors of these tests run without that stage, so the test puts them into the build
/// the editor holds.
#[test]
fn a_forest_object_can_be_selected_and_moved() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let app = app(root.path(), &dir);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
            && !matches!(h.state().roads, RoadsState::Generating)
    });
    let id_of = |feature: &str, slot: u32| ObjectId {
        preset: FOREST_PRESET.to_string(),
        feature: feature.to_string(),
        slot,
    };
    let mapped = id_of("way/70", 0);
    let random = id_of("beetle_trap:1:2", 3);
    inject_forest(h.state_mut(), &mapped, (750.0, 750.0));
    inject_forest(h.state_mut(), &random, (850.0, 750.0));
    h.key_press(Key::Num7);
    h.run_steps(3);
    let send = |h: &mut egui_kittest::Harness<'static, NavesApp>, events: &[ViewEvent]| {
        handle.borrow_mut().queued.extend_from_slice(events);
        h.run_steps(3);
    };
    let modifiers = Modifiers::NONE;
    let click = |x: f64| ViewEvent::Click {
        at: WorldPoint { x, y: 750.0 },
        modifiers,
        on: Pointed::flat(WorldPoint { x, y: 750.0 }),
    };
    send(&mut h, &[click(850.0)]);
    let selection = h.state().selection.clone().expect("the trap is picked");
    assert_eq!(selection.target, Some(Target::Built(random.clone())));
    assert_eq!(selection.origin.as_deref(), Some("Placed in the forest."));
    send(&mut h, &[click(750.0)]);
    let selection = h.state().selection.clone().expect("the stand is picked");
    assert_eq!(selection.target, Some(Target::Built(mapped.clone())));
    assert_eq!(
        selection.origin.as_deref(),
        Some("From OpenStreetMap way/70.")
    );
    h.key_press(Key::G);
    h.run_steps(3);
    let at = WorldPoint { x: 750.0, y: 750.0 };
    let to = WorldPoint { x: 756.0, y: 756.0 };
    send(
        &mut h,
        &[
            ViewEvent::Press {
                at,
                modifiers,
                on: Pointed::flat(at),
            },
            ViewEvent::Drag {
                at: to,
                modifiers,
                on: Pointed::flat(to),
            },
            ViewEvent::Release {
                at: to,
                modifiers,
                on: Pointed::flat(to),
            },
        ],
    );
    let saved = ObjectEdits::load(&dir).unwrap();
    assert_eq!(saved.objects.len(), 1, "{:?}", saved.objects);
    assert_eq!(saved.objects[0].object, mapped);
    assert_eq!(saved.objects[0].generated_model, STAND);
    assert!(matches!(saved.objects[0].edit, ObjectAction::Moved { .. }));
    // the edited object is outlined
    assert_ne!(h.state().built_shapes().len(), 0);
    h.key_press(Key::X);
    h.run_steps(3);
    let saved = ObjectEdits::load(&dir).unwrap();
    assert!(matches!(saved.objects[0].edit, ObjectAction::Deleted));
    h.get_by_role_and_label(Role::Button, "Reset")
        .scroll_to_me();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Reset").click();
    h.run_steps(3);
    assert_eq!(ObjectEdits::load(&dir).unwrap().objects.len(), 0);
}

/// A forest object is hit by its box also when no catalogue gives its footprint, as the build takes it.
#[test]
fn a_forest_object_is_hit_by_its_box_without_a_catalogue() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let app = app(root.path(), &dir);
    let origin = WorldPoint { x: 500.0, y: 500.0 };
    // so many map metres per model metre that the stand, under 3 m wide, is far larger than the hit tolerance
    let far = app.hit_tolerance_m();
    let hit = |x: f64| {
        let at = WorldPoint {
            x: origin.x + x,
            y: origin.y,
        };
        app.piece_hit(STAND, origin, 0.0, 10.0 * far, at)
    };
    // the author's zero is east of the middle: the box reaches 2.3 m west of it and 0.27 m east
    assert!(hit(-5.0 * far));
    assert!(!hit(5.0 * far));
}

/// The next build has a moved pole where it was put, turned to face its lines; a second drag turns nothing.
#[test]
fn a_second_drag_of_a_pole_turns_nothing() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let app = app(root.path(), &dir);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
            && !matches!(h.state().roads, RoadsState::Generating)
    });
    let id = ObjectId {
        preset: POWER_PRESET.to_string(),
        feature: "way/10/after/5".to_string(),
        slot: 1,
    };
    h.key_press(Key::Num7);
    h.run_steps(3);
    let modifiers = Modifiers::NONE;
    let drag = |h: &mut egui_kittest::Harness<'static, NavesApp>, from: (f64, f64), yaw: f64| {
        step_until(h, |h| !matches!(h.state().roads, RoadsState::Generating));
        inject_pole(h.state_mut(), &id, from, yaw);
        h.run_steps(3);
        let at = WorldPoint {
            x: from.0,
            y: from.1,
        };
        let to = WorldPoint {
            x: from.0 + 6.0,
            y: from.1,
        };
        for events in [
            vec![ViewEvent::Click {
                at,
                modifiers,
                on: Pointed::flat(at),
            }],
            vec![
                ViewEvent::Press {
                    at,
                    modifiers,
                    on: Pointed::flat(at),
                },
                ViewEvent::Drag {
                    at: to,
                    modifiers,
                    on: Pointed::flat(to),
                },
                ViewEvent::Release {
                    at: to,
                    modifiers,
                    on: Pointed::flat(to),
                },
            ],
        ] {
            handle.borrow_mut().queued.extend(events);
            h.run_steps(3);
            h.key_press(Key::G);
            h.run_steps(3);
        }
        let saved = ObjectEdits::load(&dir).unwrap();
        assert_eq!(saved.objects.len(), 1, "{:?}", saved.objects);
        saved.objects[0].clone()
    };
    let first = drag(&mut h, (750.0, 750.0), 0.0);
    let second = drag(&mut h, (756.0, 750.0), 1.36);
    assert_eq!(second.generated_at, first.generated_at);
    assert_eq!(second.generated_yaw_deg, first.generated_yaw_deg);
    let (ObjectAction::Moved { at: before, .. }, ObjectAction::Moved { at: after, yaw_deg }) =
        (&first.edit, &second.edit)
    else {
        panic!("two moves: {first:?} {second:?}");
    };
    assert_ne!(before, after);
    assert_eq!(*yaw_deg, first.generated_yaw_deg);
}

/// Puts a pole of the last build at `at`, turned by `yaw`, in place of any of the same id: what a build of the power
/// lines would hold.
pub(super) fn inject_pole(app: &mut NavesApp, id: &ObjectId, at: (f64, f64), yaw: f64) {
    inject(app, id, WOOD5.path, at, yaw);
}

/// [`inject_pole`] with a model of its own.
pub(super) fn inject(app: &mut NavesApp, id: &ObjectId, model: &str, (x, y): (f64, f64), yaw: f64) {
    let mut changed = (*app.generated_roads().expect("the roads are built")).clone();
    changed.objects.retain(|o| o.id.as_ref() != Some(id));
    changed.objects.push(PlacedObject {
        id: Some(id.clone()),
        model: model.to_string(),
        x,
        y,
        yaw,
        scale: 1.0,
    });
    app.roads = RoadsState::Ready(std::sync::Arc::new(changed));
}
