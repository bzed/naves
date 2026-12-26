// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The boxes of the 3D view: every object stands where the world file puts it, is shown and picked with its layer,
//! and is made again only when something about it changed. The scene is read, nothing is drawn.

use std::collections::BTreeMap;
use std::sync::Arc;

use egui::Key;
use egui_kittest::Harness;
use naves_core::catalog::{BridgeModel, PieceCatalog};
use naves_core::culvert::PIPE_PRESET;
use naves_core::edits::By;
use naves_core::edits::objects::{HeightMode, NewModel, NewObjectEdit, ObjectAction};
use naves_core::forestry::FOREST_PRESET;
use naves_core::objects::{ObjectId, PlacedObject};
use naves_core::power::POWER_PRESET;
use naves_core::power::models::WOOD5;
use naves_core::render::MapLayer;
use naves_core::rocks::ROCK_PRESET;
use naves_core::vegetation::TREE_PRESET;
use naves_export::build::has_own_origin;
use naves_export::generate::Generated;
use naves_export::model_catalog::ModelCatalog;
use naves_export::plant_library::LIBRARY;
use naves_export::transform::{Orientation, object_matrix, object_transform, orientation_of};
use naves_export::vegetation_stage::Tilt;
use naves_render::{DVec3, Hit, Instance, Marks, ObjectKey, StandInKind};

use super::built::{Setup, replaced_span, setup_of};
use super::models::{model, pack, write_game};
use super::viewport3d::{camera, click_at, finish_stroke, gpu, run_until, start_stroke};
use super::*;
use crate::gui::edit::hit::Target;
use crate::gui::levels::Level;
use crate::gui::shortcuts::ToolId;
use crate::gui::theme::map_objects;
use crate::gui::trees::TreeIndex;
use crate::gui::viewport::stand_ins::is_laid_on_the_ground;
use crate::gui::viewport::terrain::screen_of;
use crate::gui::viewport::{Pointed, ViewFocus, ViewportSet, WorldPoint, default_views};
use crate::gui::worker::{ModelsError, RoadsState};

pub(super) const HOUSE: &str = "dz\\structures\\residential\\house.p3d";
/// As large as the house, and no house: it can be pitched and rolled.
pub(super) const STACK: &str = "dz\\structures\\industrial\\timber\\misc_stack.p3d";
pub(super) const OAK: &str = "dz\\plants\\tree\\t_oak.p3d";
pub(super) const TOWER: &str = "dz\\structures\\military\\tower.p3d";
pub(super) const BARREL: &str = "dz\\gear\\camping\\barrel.p3d";
const TRACK: &str = "dz\\structures\\rail\\tracks\\rail_tracke_25.p3d";
const STREAM: &str = "dz\\water\\streams\\stream_14_24.p3d";
const PIPE: &str = "dz\\structures\\industrial\\misc\\misc_concretepipe.p3d";
const STAGE_SIZE: [f32; 3] = [2.0, 3.0, 8.0];
pub(super) const NOBODY_HAS: &str = "some_mod\\houses\\unknown.p3d";

/// The game of the tests: a house of 9 by 5 by 12 m whose zero is a corner of its floor, a stack as large, an
/// oak, a military tower and a barrel.
fn write_models(game: &Path) {
    write_game(game);
    let small = |name: &str| vec![(name.to_string(), model([-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]))];
    // what the stages of the build place, with its zero at a corner of its floor
    for (pbo, path) in [
        ("rail", TRACK),
        ("water", STREAM),
        ("power", WOOD5.path),
        ("pipe", PIPE),
    ] {
        let (folder, name) = path.rsplit_once('\\').unwrap();
        pack(
            game,
            &format!("Addons/{pbo}.pbo"),
            folder,
            &[(name, model([0.0; 3], STAGE_SIZE))],
        );
    }
    let (folder, name) = STACK.rsplit_once('\\').unwrap();
    let stack = model([0.0; 3], [9.0, 5.0, 12.0]);
    pack(game, "Addons/stack.pbo", folder, &[(name, stack)]);
    for (pbo, prefix, name) in [
        ("tower", "DZ\\structures\\military", "tower.p3d"),
        ("gear", "DZ\\gear\\camping", "barrel.p3d"),
    ] {
        let files = small(name);
        let files: Vec<(&str, Vec<u8>)> =
            files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        pack(game, &format!("Addons/{pbo}.pbo"), prefix, &files);
    }
}

/// The project with its roads built and the models of [`write_models`] read, in the 3D view on the Objects level,
/// with both layers of it on.
pub(super) fn in_3d() -> Setup {
    in_3d_with(|_, _| {})
}

/// The same, with what `write` adds to the game: it is given its folder and the road catalogue.
fn in_3d_with(write: impl FnOnce(&Path, &PieceCatalog)) -> Setup {
    let game = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    write_models(game.path());
    let s = setup_of(false, 1.0, |app| {
        write(game.path(), app.catalog.as_ref().unwrap());
        app.with_model_loader(Arc::new(move |_, _| {
            ModelCatalog::open(game.path(), &[], "english", cache.path())
                .map_err(|e| ModelsError::other(e.to_string()))
        }))
    });
    to_3d(s)
}

fn to_3d(mut s: Setup) -> Setup {
    s.h.state_mut().views = ViewportSet::new(default_views(Some(gpu())));
    s.h.run_steps(2);
    s.h.key_press_modifiers(egui::Modifiers::CTRL, Key::Tab);
    s.h.run_steps(2);
    s.h.key_press(Key::Num7);
    let on = &mut s.h.state_mut().panel.on;
    on.extend([MapLayer::Objects, MapLayer::Trees]);
    s.h.run_steps(3);
    assert_eq!(s.h.state().views.active().name(), "3D view");
    assert_eq!(s.h.state().panel.active, Level::Objects);
    s
}

/// The boxes the scene shows, set by set, with the identity and the opacity of each set.
pub(super) fn sets(h: &Harness<'_, NavesApp>) -> Vec<(u64, f32, Vec<Instance>)> {
    let scene = h.state().views.active().scene().expect("a scene");
    let scene = scene.read().unwrap();
    scene
        .objects
        .iter()
        .map(|set| {
            (
                set.objects.id(),
                set.opacity,
                set.objects
                    .instances()
                    .iter()
                    .filter(|b| !set.gone.contains(&b.key))
                    .cloned()
                    .collect(),
            )
        })
        .collect()
}

pub(super) fn boxes(h: &Harness<'_, NavesApp>) -> BTreeMap<ObjectKey, Instance> {
    sets(h)
        .into_iter()
        .flat_map(|(_, _, boxes)| boxes)
        .map(|b| (b.key.clone(), b))
        .collect()
}

/// The set the box of `key` is in.
fn set_of(h: &Harness<'_, NavesApp>, key: &ObjectKey) -> u64 {
    sets(h)
        .into_iter()
        .find(|(_, _, boxes)| boxes.iter().any(|b| &b.key == key))
        .map_or_else(|| panic!("no box for {key:?}"), |(id, ..)| id)
}

pub(super) fn marks(h: &Harness<'_, NavesApp>) -> Marks {
    let scene = h.state().views.active().scene().expect("a scene");
    let scene = scene.read().unwrap();
    scene.marks.clone()
}

pub(super) fn generated(h: &Harness<'_, NavesApp>) -> Arc<Generated> {
    h.state().generated_roads().expect("the roads are built")
}

/// Places `model` at the map position (`x`, `y`) with `change` made to it; its key.
pub(super) fn place(
    h: &mut Harness<'_, NavesApp>,
    model: &str,
    (x, y): (f64, f64),
    change: impl FnOnce(&mut NewModel),
) -> ObjectKey {
    let frame = h.state().edit.session().unwrap().source.frame.clone();
    let mut new = NewModel {
        model: model.to_string(),
        at: frame.to_geo(x, y).unwrap(),
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        scale: 1.0,
        height: HeightMode::default(),
        earthwork: None,
        by: By::User,
    };
    change(&mut new);
    let id = h
        .state_mut()
        .edit_objects(|objects, _| objects.add_model(new))
        .unwrap();
    h.run_steps(2);
    ObjectKey::Placed(id)
}

/// The height the game reads from the terrain the view shows.
pub(super) fn ground_at(h: &Harness<'_, NavesApp>, x: f64, y: f64) -> f64 {
    h.state()
        .views
        .active()
        .terrain_height(WorldPoint { x, y })
        .unwrap()
}

pub(super) fn assert_near(got: DVec3, want: DVec3) {
    assert!((got - want).length() < 0.02, "{got} is not {want}");
}

#[test]
fn a_placed_house_stands_turned_and_scaled_on_the_ground() {
    let mut s = in_3d();
    let (x, y) = (700.0, 640.0);
    let key = place(&mut s.h, HOUSE, (x, y), |new| {
        new.yaw_deg = 90.0;
        new.scale = 2.0;
        new.height = HeightMode::Offset(1.5);
    });
    let b = boxes(&s.h).remove(&key).expect("a box");
    assert_eq!(b.kind, StandInKind::Building);
    // the author's zero, a corner of the floor, is at the place; the length of 12 m goes east, the width of 9 m
    // to the south, both doubled. The project doubles heights, so an offset of 1.5 m is 3 m on the map
    let floor = ground_at(&s.h, x, y) + 3.0;
    let corners = b.corners().unwrap();
    assert_near(corners[0], DVec3::new(x, y, floor));
    assert_near(corners[1], DVec3::new(x, y - 18.0, floor));
    assert_near(corners[2], DVec3::new(x + 24.0, y - 18.0, floor));
    assert_near(corners[7], DVec3::new(x + 24.0, y, floor + 10.0));
}

#[test]
fn a_placed_model_is_pitched_and_rolled() {
    let mut s = in_3d();
    let (x, y) = (700.0, 640.0);
    let key = place(&mut s.h, STACK, (x, y), |new| {
        new.pitch_deg = 90.0;
    });
    let b = boxes(&s.h).remove(&key).unwrap();
    let floor = ground_at(&s.h, x, y);
    // nose up: its length of 12 m goes up, its height of 5 m to the south
    assert_near(
        b.corners().unwrap()[6],
        DVec3::new(x + 9.0, y - 5.0, floor + 12.0),
    );
}

#[test]
fn every_built_object_has_a_box_where_it_was_built() {
    let s = in_3d();
    let generated = generated(&s.h);
    let boxes = boxes(&s.h);
    assert_eq!(boxes.len(), generated.objects.len());
    for (object, height) in generated.objects.iter().zip(&generated.heights) {
        let id = object.id.clone().unwrap();
        let b = &boxes[&ObjectKey::Built(id.clone())];
        let [right, up, forward, at] = b.matrix;
        // these are all road parts: upright, and positioned by their middle
        assert_eq!(b.kind, StandInKind::Road, "{id} {}", object.model);
        let (sin, cos) = object.yaw.sin_cos();
        let near = |got: f32, want: f64| (f64::from(got) - want).abs() < 1e-3;
        assert!(
            near(at[0], object.x) && near(at[1], object.y) && near(at[2], f64::from(*height)),
            "{id}: {at:?}"
        );
        assert!(near(forward[0], sin * object.scale) && near(forward[1], cos * object.scale));
        assert!(near(right[0], cos * object.scale) && near(right[2], 0.0));
        assert!(near(up[2], object.scale) && near(up[0], 0.0));
        // each corner lies on the ground below it
        for corner in &b.corners().unwrap()[..4] {
            let ground = ground_at(&s.h, corner.x, corner.y);
            assert!(
                (corner.z - ground).abs() < 0.06,
                "{id}: {corner} over {ground}"
            );
        }
        // it is as long and as wide as its outline on the map
        let outline = s.h.state().footprint(Some("road"), &object.model).unwrap();
        let length = outline
            .iter()
            .map(|p| p.0)
            .fold(f64::NEG_INFINITY, f64::max)
            * 2.0;
        let width = outline
            .iter()
            .map(|p| p.1)
            .fold(f64::NEG_INFINITY, f64::max)
            * 2.0;
        assert!(
            near(b.bbox_max[2] - b.bbox_min[2], length),
            "{b:?} {length}"
        );
        assert!(near(b.bbox_max[0] - b.bbox_min[0], width), "{b:?} {width}");
    }
}

/// What the build writes into the world for `object`: its centre and its turn as `world_objects` in
/// `naves_export::build` finds them, for a model of [`STAGE_SIZE`].
fn as_built(
    catalog: &PieceCatalog,
    preset: Option<&str>,
    object: &PlacedObject,
    height: f32,
    (pitch, roll): (f64, f64),
) -> [[f32; 4]; 4] {
    let model = object.model.as_str();
    let centre =
        (!has_own_origin(Some(catalog), preset, model)).then(|| STAGE_SIZE.map(|v| v / 2.0));
    let orientation = orientation_of(preset, model, Some(catalog), pitch, roll);
    object_matrix(&object_transform(object, height, orientation, centre))
}

#[test]
fn the_objects_of_every_stage_stand_as_the_world_file_has_them() {
    let mut s = in_3d();
    let catalog = s.h.state().catalog.clone().unwrap();
    assert_eq!(catalog.pipe().map(|pipe| pipe.model.as_str()), Some(PIPE));
    let bridge = catalog.bridges()[0].model.clone();
    let mut changed = (*generated(&s.h)).clone();
    let mut want = Vec::new();
    // the turns differ in every row: a list that is mixed up or taken for the other one shows
    for (i, preset, model, turn, own_origin, upright) in [
        (0_u32, Some("rail"), TRACK, (0.11, 0.02), true, false),
        // the rail stage follows its profile also with a part of a road
        (1, Some("rail"), bridge.as_str(), (0.12, 0.03), true, false),
        (2, Some("water"), STREAM, (-0.13, 0.04), true, false),
        (
            3,
            Some(POWER_PRESET),
            WOOD5.path,
            (0.14, -0.05),
            true,
            false,
        ),
        (4, Some(PIPE_PRESET), PIPE, (0.15, 0.06), true, false),
        // the same models of another stage are models like any other
        (5, Some("lamps"), WOOD5.path, (0.16, 0.07), false, false),
        (6, None, bridge.as_str(), (0.17, 0.08), true, true),
    ] {
        let id = preset.map(|preset| ObjectId {
            feature: "stages".to_string(),
            preset: preset.to_string(),
            slot: i,
        });
        let object = PlacedObject {
            id: id.clone(),
            model: model.to_string(),
            x: 700.0 + f64::from(i),
            y: 640.0,
            yaw: 0.3 * f64::from(i + 1),
            scale: 1.0 + 0.1 * f64::from(i),
        };
        let height = 400.0 + f32::from(u8::try_from(i).unwrap());
        let row = format!("{preset:?} {model}");
        assert_eq!(
            has_own_origin(Some(&catalog), preset, model),
            own_origin,
            "{row}"
        );
        let turned = orientation_of(preset, model, Some(&catalog), turn.0, turn.1);
        assert_eq!(matches!(turned, Orientation::Upright), upright, "{row}");
        let matrix = as_built(&catalog, preset, &object, height, turn);
        let key = id.map_or(ObjectKey::Bridge(5), ObjectKey::Built);
        want.push((key, matrix, row));
        if preset.is_none() {
            changed.bridge_entries = vec![(changed.objects.len(), 5)];
        }
        changed.objects.push(object);
        changed.heights.push(height);
        changed.pitches.push(turn.0);
        changed.rolls.push(turn.1);
    }
    s.h.state_mut().roads = RoadsState::Ready(Arc::new(changed));
    s.h.run_steps(2);
    // and one that the user placed: a track of theirs has no rules of its own
    let (x, y) = (720.0, 660.0);
    let placed = place(&mut s.h, TRACK, (x, y), |new| {
        new.yaw_deg = 20.0;
        new.pitch_deg = 9.0;
        new.roll_deg = -4.0;
        new.scale = 1.5;
        new.height = HeightMode::Offset(2.0);
    });
    let boxes = boxes(&s.h);
    let object = PlacedObject {
        id: None,
        model: TRACK.to_string(),
        x,
        y,
        yaw: 20.0_f64.to_radians(),
        scale: 1.5,
    };
    let turn = (9.0_f64.to_radians(), (-4.0_f64).to_radians());
    // the project doubles heights
    #[expect(clippy::cast_possible_truncation, reason = "metres of a map")]
    let floor = (ground_at(&s.h, x, y) + 4.0) as f32;
    want.push((
        placed,
        as_built(&catalog, None, &object, floor, turn),
        "placed by the user".to_string(),
    ));
    for (key, matrix, row) in want {
        let got = boxes[&key].matrix;
        for (got, want) in got.iter().flatten().zip(matrix.iter().flatten()) {
            assert!((got - want).abs() < 1e-3, "{row}: {got} {want}");
        }
    }
}

#[test]
fn an_edit_of_a_placed_model_leaves_the_built_ones_alone() {
    let mut s = in_3d();
    let built = ObjectKey::Built(generated(&s.h).objects[0].id.clone().unwrap());
    let before = set_of(&s.h, &built);
    let first = place(&mut s.h, HOUSE, (700.0, 640.0), |_| {});
    let placed = set_of(&s.h, &first);
    assert_eq!(set_of(&s.h, &built), before, "a new model");
    let second = place(&mut s.h, BARREL, (720.0, 640.0), |_| {});
    assert_ne!(
        set_of(&s.h, &second),
        placed,
        "the placed ones are made again"
    );
    assert_eq!(set_of(&s.h, &built), before, "a second one");
    // and a frame without a change makes nothing
    let ids = |h: &Harness<'_, NavesApp>| -> Vec<u64> { sets(h).iter().map(|s| s.0).collect() };
    let now = ids(&s.h);
    s.h.hover_at(egui::pos2(600.0, 300.0));
    s.h.run_steps(5);
    assert_eq!(ids(&s.h), now);
}

#[test]
fn a_deleted_object_goes_at_once_and_comes_back() {
    let mut s = in_3d();
    let object = generated(&s.h).objects[3].clone();
    let id = object.id.clone().unwrap();
    let key = ObjectKey::Built(id.clone());
    let all = boxes(&s.h).len();
    let new = deletion(&s.h, &object);
    let app = s.h.state_mut();
    app.edit_objects(|objects, _| objects.set_object_edit(new))
        .unwrap();
    s.h.run_steps(2);
    let left = boxes(&s.h);
    assert!(!left.contains_key(&key), "{key:?} is still there");
    assert_eq!(left.len(), all - 1);
    let app = s.h.state_mut();
    app.edit_objects(|objects, _| Ok(objects.reset_object(&id)))
        .unwrap();
    s.h.run_steps(2);
    assert!(boxes(&s.h).contains_key(&key));
}

#[test]
fn the_kind_of_a_box_is_that_of_its_model() {
    let mut s = in_3d();
    for (model, kind) in [
        (HOUSE, StandInKind::Building),
        (TOWER, StandInKind::Building),
        (OAK, StandInKind::Plant),
        (BARREL, StandInKind::Prop),
        (NOBODY_HAS, StandInKind::Unknown),
    ] {
        let key = place(&mut s.h, model, (700.0, 640.0), |_| {});
        assert_eq!(boxes(&s.h)[&key].kind, kind, "{model}");
    }
    let catalog = s.h.state().catalog.clone().unwrap();
    let bridge = catalog.bridges()[0].model.clone();
    let panel = catalog.panels()[0].model.clone();
    let part = catalog.junctions().next().unwrap().model.clone();
    // where a road goes the ground is not as flat as the lake is
    let slope = generated(&s.h).objects.first().map(|o| (o.x, o.y)).unwrap();
    for (model, kind) in [
        (bridge, StandInKind::Bridge),
        (panel, StandInKind::Bridge),
        (part, StandInKind::Road),
    ] {
        // with an entry that turns it: a road piece stands upright all the same, and only a part of a road lies down
        let key = place(&mut s.h, &model, slope, |new| new.pitch_deg = 30.0);
        let b = &boxes(&s.h)[&key];
        assert_eq!(b.kind, kind, "{model}");
        assert!(
            b.matrix[1][2] > 0.999,
            "{model} is not upright: {:?}",
            b.matrix
        );
        let lifted = b.lift.iter().any(|l| l.abs() > 0.0);
        assert_eq!(lifted, kind == StandInKind::Road, "{model}: {:?}", b.lift);
    }
}

#[test]
fn a_house_stands_upright_whatever_its_entry_says() {
    let mut s = in_3d();
    let turn = |new: &mut NewModel| (new.pitch_deg, new.roll_deg) = (30.0, -20.0);
    let key = place(&mut s.h, HOUSE, (700.0, 640.0), turn);
    let of = |s: &Setup| boxes(&s.h)[&key].clone();
    assert_eq!(of(&s).kind, StandInKind::Building);
    assert!(of(&s).matrix[1][2] > 0.999, "{:?}", of(&s).matrix);
    // it needs no catalogue for that
    s.h.state_mut().catalog = None;
    s.h.run_steps(2);
    assert!(of(&s).matrix[1][2] > 0.999, "{:?}", of(&s).matrix);
}

#[test]
fn an_unknown_model_is_a_cube_of_a_metre_on_the_ground() {
    let mut s = in_3d();
    let (x, y) = (700.0, 640.0);
    let key = place(&mut s.h, NOBODY_HAS, (x, y), |new| {
        new.scale = 3.0;
        new.pitch_deg = 40.0;
    });
    let corners = boxes(&s.h)[&key].corners().unwrap();
    let ground = ground_at(&s.h, x, y);
    assert_near(corners[0], DVec3::new(x - 0.5, y - 0.5, ground));
    assert_near(corners[6], DVec3::new(x + 0.5, y + 0.5, ground + 1.0));
}

#[test]
fn without_the_catalogues_the_road_pieces_keep_a_size_and_stand_upright() {
    let mut s = in_3d();
    let id = generated(&s.h).objects[0].id.clone().unwrap();
    let built = ObjectKey::Built(id);
    let catalog = s.h.state().catalog.clone().unwrap();
    let bridge = catalog.bridges()[0].clone();
    let key = place(&mut s.h, &bridge.model, (700.0, 640.0), |new| {
        new.pitch_deg = 30.0;
    });
    let house = place(&mut s.h, HOUSE, (720.0, 640.0), |_| {});
    let with_both = boxes(&s.h);
    // the general catalogue is not there: the road catalogue has the sizes of its models, nobody has the house's
    s.h.state_mut().browser.fail("no game");
    s.h.run_steps(2);
    let now = boxes(&s.h);
    assert_eq!(now[&house].kind, StandInKind::Unknown);
    let size = |b: &Instance, axis: usize| b.bbox_max[axis] - b.bbox_min[axis];
    for axis in [0, 2] {
        let (a, b) = (size(&now[&built], axis), size(&with_both[&built], axis));
        assert!((a - b).abs() < 1e-3, "{a} {b}");
    }
    assert_eq!(now[&built].kind, StandInKind::Road);
    let of_the_bridge = &now[&key];
    #[expect(clippy::cast_possible_truncation, reason = "a few metres")]
    let deck = bridge.deck_height as f32;
    assert!((of_the_bridge.bbox_max[1] - deck).abs() < 1e-3);
    assert!((f64::from(size(of_the_bridge, 2)) - bridge.length).abs() < 1e-3);
    // and with none at all, the folder tells what is a piece of a road
    s.h.state_mut().catalog = None;
    s.h.run_steps(2);
    let none = &boxes(&s.h)[&key];
    assert_eq!(none.kind, StandInKind::Unknown);
    assert!(none.matrix[1][2] > 0.999, "{:?}", none.matrix);
}

#[test]
fn without_the_road_catalogue_a_grey_piece_stands_like_its_brown_twin() {
    let mut twins = Vec::new();
    let mut s = in_3d_with(|game, catalog| {
        let grey = catalog
            .grey()
            .iter()
            .find(|p| p.model.ends_with("_30 25.p3d"))
            .unwrap();
        let brown = catalog.brown_twin(grey).unwrap();
        for (pbo, piece) in [("grey", grey), ("brown", brown)] {
            let (folder, name) = piece.model.rsplit_once('\\').unwrap();
            // the zero of a piece is at its start
            let files = [(name, model([-3.5, 0.0, 0.0], [3.5, 0.1, 14.0]))];
            pack(game, &format!("Addons/{pbo}.pbo"), folder, &files);
            twins.push(piece.model.clone());
        }
    });
    let [grey, brown] = [&twins[0], &twins[1]]
        .map(|model| place(&mut s.h, model, (700.0, 640.0), |new| new.yaw_deg = 30.0));
    s.h.state_mut().catalog = None;
    s.h.run_steps(2);
    let now = boxes(&s.h);
    assert_eq!(now[&brown].kind, StandInKind::Road);
    assert_eq!(now[&grey].kind, StandInKind::Road);
    assert_eq!(now[&grey].matrix, now[&brown].matrix);
    assert_eq!(now[&grey].bbox_min, now[&brown].bbox_min);
    assert_eq!(now[&grey].bbox_max, now[&brown].bbox_max);
    // no height handle, and no place on top of a deck
    assert!(twins.iter().all(|model| is_laid_on_the_ground(None, model)));
}

/// The 3D view with models for two bridges of the road catalogue, 6 m wide and 20 m long: a truss 3 m higher than its deck,
/// and one that ends 0.5 m below the deck the catalogue has for it. Both are as deep as they are high.
pub(super) fn with_trusses() -> (Setup, [BridgeModel; 2]) {
    let mut bridges = Vec::new();
    let s = in_3d_with(|game, catalog| {
        let with_a_deck = catalog.bridges().iter().filter(|b| b.deck_height > 2.0);
        // one archive for each folder: two with the same prefix hide each other
        let mut folders: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (bridge, over) in with_a_deck.zip([3.0, -0.5]) {
            #[expect(clippy::cast_possible_truncation, reason = "a few metres")]
            let top = bridge.deck_height as f32 + over;
            let (folder, name) = bridge.model.rsplit_once('\\').unwrap();
            let file = (name, model([-3.0, -top, -10.0], [3.0, top, 10.0]));
            folders.entry(folder).or_default().push(file);
            bridges.push(bridge.clone());
        }
        for (i, (folder, files)) in folders.iter().enumerate() {
            pack(game, &format!("Addons/bridges{i}.pbo"), folder, files);
        }
    });
    (s, bridges.try_into().unwrap())
}

#[test]
fn the_box_of_a_bridge_ends_at_its_deck() {
    let (mut s, [truss, low]) = with_trusses();
    let (x, y) = (700.0, 640.0);
    // placed by the user, scaled and turned; the project doubles heights
    let placed = place(&mut s.h, &truss.model, (x, y), |new| {
        new.scale = 1.5;
        new.yaw_deg = 40.0;
        new.height = HeightMode::Offset(3.0);
    });
    let zero = ground_at(&s.h, x, y) + 6.0;
    // built by the roads, and a replacement of a span
    let mut changed = (*generated(&s.h)).clone();
    let id: ObjectId = "road/way:1:1/7".parse().unwrap();
    changed.bridge_entries = vec![(changed.objects.len() + 1, 5)];
    for id in [Some(id.clone()), None] {
        changed.objects.push(PlacedObject {
            id,
            model: truss.model.clone(),
            x,
            y,
            yaw: 0.7,
            scale: 1.25,
        });
        changed.heights.push(500.0);
        changed.pitches.push(0.0);
        changed.rolls.push(0.0);
    }
    s.h.state_mut().roads = RoadsState::Ready(Arc::new(changed));
    s.h.run_steps(2);
    let now = boxes(&s.h);
    for (key, zero, scale) in [
        (placed, zero, 1.5),
        (ObjectKey::Built(id), 500.0, 1.25),
        (ObjectKey::Bridge(5), 500.0, 1.25),
    ] {
        let b = &now[&key];
        assert_eq!(b.kind, StandInKind::Bridge);
        let corners = b.corners().unwrap();
        for corner in &corners[4..] {
            let deck = zero + truss.deck_height * scale;
            assert!((corner.z - deck).abs() < 0.01, "{key:?}: {corner} {deck}");
        }
        // below the deck it is as deep as its model
        let floor = zero - (truss.deck_height + 3.0) * scale;
        assert!((corners[0].z - floor).abs() < 0.01, "{key:?}: {corners:?}");
    }
    // a deck over the top of the model cannot be right: the box stays whole
    let key = place(&mut s.h, &low.model, (x, y), |_| {});
    let got = boxes(&s.h)[&key].corners().unwrap()[4].z;
    let top = ground_at(&s.h, x, y) + low.deck_height - 0.5;
    assert!((got - top).abs() < 0.01, "{got} is not {top}");
}

#[test]
fn a_bridge_replacement_has_the_key_of_its_entry_and_is_marked_with_its_span() {
    let (mut s, span) = replaced_span();
    s.h.state_mut().tool = ToolId::SELECT;
    // the build that shows the replacement
    s.h.state_mut().reload_roads();
    run_until(
        &mut s.h,
        |app| matches!(&app.roads, RoadsState::Ready(g) if !g.bridge_entries.is_empty()),
    );
    let entry = s.h.state().edit.session().unwrap().source.objects.bridges[0].clone();
    let mut s = to_3d(s);
    let key = ObjectKey::Bridge(entry.id);
    let b = boxes(&s.h).remove(&key).expect("a box for the replacement");
    assert_eq!(b.kind, StandInKind::Bridge);
    assert!((f64::from(b.matrix[3][0]) - span.at.0).abs() < 1e-3);
    let selection = s.h.state().selection.clone();
    assert_eq!(
        selection.and_then(|s| s.target),
        Some(Target::Span(span.id)),
        "the span is still selected"
    );
    assert!(marks(&s.h).selected.contains(&key), "{:?}", marks(&s.h));
    s.h.state_mut().selection = None;
    s.h.run_steps(1);
    assert_eq!(marks(&s.h).selected, []);
}

#[test]
fn a_hidden_layer_is_neither_drawn_nor_picked() {
    let mut s = in_3d();
    let (x, y) = (700.0, 640.0);
    let key = place(&mut s.h, HOUSE, (x, y), |_| {});
    let focus = ViewFocus {
        center: WorldPoint { x, y },
        span_m: 60.0,
    };
    s.h.state_mut().views.active_mut().set_focus(focus);
    s.h.run_steps(2);
    // a point on the roof
    let corners = boxes(&s.h)[&key].corners().unwrap();
    let roof = (corners[4] + corners[6]) / 2.0;
    let rect = s.h.state().seen_rect;
    let pos = screen_of(&camera(&s.h), rect, roof).unwrap();
    let (_, on) = click_at(&mut s.h, pos);
    assert_eq!(on.hit, Hit::Object(key.clone()));
    assert_eq!(
        marks(&s.h).selected,
        std::slice::from_ref(&key),
        "the click selected it"
    );
    assert_eq!(marks(&s.h).hovered, Some(key.clone()));
    s.h.state_mut().panel.on.remove(&MapLayer::Objects);
    s.h.run_steps(2);
    assert_eq!(boxes(&s.h).len(), 0);
    let (_, on) = click_at(&mut s.h, pos);
    assert_eq!(on.hit, Hit::Terrain);
}

#[test]
fn the_picture_of_the_objects_does_not_lie_under_their_boxes() {
    let mut s = in_3d();
    let pictures = |s: &Setup| {
        let scene = s.h.state().views.active().scene().unwrap();
        let scene = scene.read().unwrap();
        assert_eq!(scene.layers.len(), scene.opacities.len());
        scene.layers.len()
    };
    let with = pictures(&s);
    s.h.state_mut().panel.on.remove(&MapLayer::Objects);
    s.h.run_steps(2);
    assert_eq!(pictures(&s), with);
    // the ones of the other layers do
    s.h.state_mut().panel.on.insert(MapLayer::Roads);
    s.h.run_steps(2);
    assert_eq!(pictures(&s), with + 1);
}

#[test]
fn the_boxes_fade_with_their_level_and_are_hovered_only_where_a_click_picks_them() {
    let mut s = in_3d();
    let (x, y) = (700.0, 640.0);
    let key = place(&mut s.h, HOUSE, (x, y), |_| {});
    s.h.state_mut().selection = None;
    s.h.state_mut().pointed = Some(crate::gui::viewport::Pointed {
        at: WorldPoint { x, y },
        z: Some(0.0),
        hit: Hit::Object(key.clone()),
        footing: crate::gui::viewport::Footing::Here,
        has_ground: true,
    });
    let marks = |s: &Setup| s.h.state().shown_objects(None).marks;
    assert_eq!(marks(&s).hovered, Some(key));
    s.h.key_press(Key::Num2);
    s.h.run_steps(2);
    assert_ne!(s.h.state().panel.active, Level::Objects);
    let fade = f32::from(s.h.state().prefs.map.fade_percent) / 100.0;
    let opacities: Vec<f32> = sets(&s.h).iter().map(|set| set.1).collect();
    assert_ne!(opacities.len(), 0);
    assert!(
        opacities.iter().all(|o| (o - fade).abs() < 1e-6),
        "{opacities:?}"
    );
    assert_eq!(marks(&s).hovered, None);
}

#[test]
fn a_plant_leans_and_belongs_to_the_layer_of_the_trees() {
    let mut s = in_3d();
    let id: ObjectId = format!("{TREE_PRESET}/forest:1:1/4").parse().unwrap();
    let mut with_a_tree = (*generated(&s.h)).clone();
    with_a_tree.vegetation = vec![PlacedObject {
        id: Some(id.clone()),
        model: OAK.to_string(),
        x: 700.0,
        y: 640.0,
        yaw: 0.0,
        scale: 1.0,
    }];
    with_a_tree.vegetation_heights = vec![500.0];
    with_a_tree.vegetation_tilts = vec![Tilt {
        angle: std::f64::consts::FRAC_PI_2,
        azimuth: std::f64::consts::FRAC_PI_2,
    }];
    s.h.state_mut().roads = RoadsState::Ready(Arc::new(with_a_tree));
    s.h.run_steps(2);
    let key = ObjectKey::Built(id);
    let b = boxes(&s.h).remove(&key).expect("a box for the tree");
    assert_eq!(b.kind, StandInKind::Plant);
    // it has fallen over to the east: its 8 m lie there, from its foot at the place
    let xs = b.corners().unwrap().map(|c| c.x);
    let (lo, hi) = (
        xs.iter().copied().fold(f64::MAX, f64::min),
        xs.iter().copied().fold(0.0, f64::max),
    );
    assert!(
        (lo - 700.0).abs() < 0.01 && (hi - 708.0).abs() < 0.01,
        "{lo} to {hi}"
    );
    let rest = boxes(&s.h).len();
    s.h.state_mut().panel.on.remove(&MapLayer::Trees);
    s.h.run_steps(2);
    assert!(!boxes(&s.h).contains_key(&key));
    assert_eq!(boxes(&s.h).len(), rest - 1, "the objects stay");
    s.h.state_mut().panel.on.insert(MapLayer::Trees);
    s.h.state_mut().panel.on.remove(&MapLayer::Objects);
    s.h.run_steps(2);
    assert_eq!(boxes(&s.h).into_keys().collect::<Vec<_>>(), [key]);
}

/// The heights of the plants are those of their author's zero, not of the middle of the model: the build adds the
/// centre once, and so does the view.
#[test]
fn a_plant_stands_with_the_zero_of_its_author_on_its_height() {
    let mut s = in_3d();
    let mut changed = (*generated(&s.h)).clone();
    // an oak grown to double size and another model, both with their zero at a corner of their floor
    for (slot, model, scale) in [(4, OAK, 2.0), (5, HOUSE, 1.0)] {
        changed.vegetation.push(PlacedObject {
            id: Some(format!("{TREE_PRESET}/forest:1:1/{slot}").parse().unwrap()),
            model: model.to_string(),
            x: 700.0,
            y: 640.0,
            yaw: 0.0,
            scale,
        });
        changed.vegetation_heights.push(500.0);
        changed.vegetation_tilts.push(Tilt::default());
    }
    let keys: Vec<ObjectKey> = (changed.vegetation.iter())
        .map(|o| ObjectKey::Built(o.id.clone().unwrap()))
        .collect();
    s.h.state_mut().roads = RoadsState::Ready(Arc::new(changed));
    s.h.run_steps(2);
    let boxes = boxes(&s.h);
    let oak = boxes[&keys[0]].corners().unwrap();
    assert_near(oak[0], DVec3::new(700.0, 640.0, 500.0));
    assert!((oak[4].z - 516.0).abs() < 0.02, "8 m doubled: {}", oak[4]);
    let house = boxes[&keys[1]].corners().unwrap();
    assert_near(house[0], DVec3::new(700.0, 640.0, 500.0));
}

#[test]
fn a_plant_of_the_library_has_its_size_and_the_colour_of_plants() {
    let mut s = in_3d();
    let mut changed = (*generated(&s.h)).clone();
    let id: ObjectId = format!("{TREE_PRESET}/forest:1:1/4").parse().unwrap();
    changed.vegetation = vec![PlacedObject {
        id: Some(id.clone()),
        model: LIBRARY[1].path.to_string(),
        x: 700.0,
        y: 640.0,
        yaw: 0.0,
        scale: 1.0,
    }];
    changed.vegetation_heights = vec![500.0];
    changed.vegetation_tilts = vec![Tilt::default()];
    s.h.state_mut().roads = RoadsState::Ready(Arc::new(changed));
    let mut plants = vec![(ObjectKey::Built(id), &LIBRARY[1], 500.0)];
    // as a project file may write it
    for (plant, x) in LIBRARY.iter().zip([700.0, 720.0]) {
        let key = place(&mut s.h, &plant.path.to_uppercase(), (x, 640.0), |_| {});
        plants.push((key, plant, ground_at(&s.h, x, 640.0)));
    }
    let boxes = boxes(&s.h);
    for (key, plant, ground) in plants {
        let b = &boxes[&key];
        assert_eq!(b.kind, StandInKind::Plant, "{key:?}");
        for axis in 0..3 {
            let size = b.bbox_max[axis] - b.bbox_min[axis];
            let want = plant.bbox_max[axis] - plant.bbox_min[axis];
            assert!((size - want).abs() < 0.02, "{key:?}: {size} is not {want}");
        }
        // its zero is on the ground: 1 m of the flat one and 2.5 m of the full-grown one are over it
        let height = if plant == &LIBRARY[0] { 1.0 } else { 2.5 };
        let top = b.corners().unwrap()[4].z - ground;
        assert!((top - height).abs() < 0.05, "{key:?}: {top} m");
    }
}

#[test]
fn a_plant_of_the_library_needs_no_catalogue() {
    let mut s = in_3d();
    let places: Vec<ObjectKey> = (LIBRARY.iter().zip([700.0, 720.0]))
        .map(|(plant, x)| place(&mut s.h, &plant.path.to_uppercase(), (x, 640.0), |_| {}))
        .collect();
    let read = boxes(&s.h);
    // no install of the game, and then no road catalogue either
    s.h.state_mut().browser.fail("no game");
    for _ in 0..2 {
        s.h.run_steps(2);
        let now = boxes(&s.h);
        for key in &places {
            assert_eq!(now[key].kind, StandInKind::Plant, "{key:?}");
            let corners = |b: &Instance| b.corners().unwrap();
            for (got, want) in corners(&now[key]).into_iter().zip(corners(&read[key])) {
                assert_near(got, want);
            }
        }
        s.h.state_mut().catalog = None;
    }
}

/// The editors of these tests run without the stages of the forest objects and the rocks, so the test puts one of each
/// into the build the editor holds: a hunting stand (the house of the tests) and a rock (its barrel), both leaning.
fn with_a_stand_and_a_rock(s: &mut Setup) -> [PlacedObject; 2] {
    let object = |id: String, model: &str, x: f64| PlacedObject {
        id: Some(id.parse().unwrap()),
        model: model.to_string(),
        x,
        y: 640.0,
        yaw: 0.7,
        scale: 1.5,
    };
    let stand = object(format!("{FOREST_PRESET}/way/70/0"), HOUSE, 700.0);
    let rock = object(format!("{ROCK_PRESET}/big:21:20/0"), BARREL, 760.0);
    let mut changed = (*generated(&s.h)).clone();
    for (leaning, object) in [(&mut changed.forestry, &stand), (&mut changed.rocks, &rock)] {
        leaning.objects.push(object.clone());
        leaning.zeros_m.push(500.0);
        leaning.tilts.push(LEAN);
    }
    let app = s.h.state_mut();
    app.rock_index = TreeIndex::rocks(&changed.rocks.objects);
    app.roads = RoadsState::Ready(Arc::new(changed));
    s.h.run_steps(2);
    [stand, rock]
}

const LEAN: Tilt = Tilt {
    angle: 0.3,
    azimuth: 2.0,
};

fn built_key(object: &PlacedObject) -> ObjectKey {
    ObjectKey::Built(object.id.clone().unwrap())
}

#[test]
fn forest_objects_and_rocks_stand_as_the_world_file_has_them() {
    let mut s = in_3d();
    let objects = with_a_stand_and_a_rock(&mut s);
    let kinds = [StandInKind::Building, StandInKind::Prop];
    for (object, kind) in objects.iter().zip(kinds) {
        let b = boxes(&s.h).remove(&built_key(object)).expect("a box");
        assert_eq!(b.kind, kind);
        let centre = {
            let read = s.h.state().browser.shared().unwrap();
            read.catalog.model(&object.model).unwrap().centre
        };
        assert!(centre.iter().any(|c| c.abs() > 0.5), "{centre:?}");
        let turned = Orientation::Leaning(LEAN);
        let want = object_matrix(&object_transform(object, 500.0, turned, Some(centre)));
        for (got, want) in b.matrix.iter().flatten().zip(want.iter().flatten()) {
            assert!((got - want).abs() < 1e-3, "{}: {got} {want}", object.model);
        }
    }
}

#[test]
fn forest_objects_go_with_the_objects_and_rocks_with_the_trees() {
    let mut s = in_3d();
    let [stand, rock] = with_a_stand_and_a_rock(&mut s).map(|o| built_key(&o));
    let there = |s: &Setup| {
        let boxes = boxes(&s.h);
        (boxes.contains_key(&stand), boxes.contains_key(&rock))
    };
    assert_eq!(there(&s), (true, true));
    s.h.state_mut().panel.on.remove(&MapLayer::Trees);
    s.h.run_steps(2);
    assert_eq!(there(&s), (true, false));
    s.h.state_mut().panel.on.insert(MapLayer::Trees);
    s.h.state_mut().panel.on.remove(&MapLayer::Objects);
    s.h.run_steps(2);
    assert_eq!(there(&s), (false, true));
}

#[test]
fn a_forest_object_and_a_rock_are_selected_and_taken_away_in_3d() {
    let mut s = in_3d();
    let objects = with_a_stand_and_a_rock(&mut s);
    for object in objects {
        let key = built_key(&object);
        let hit = Hit::Object(key.clone());
        let picked =
            crate::gui::selection::pick_hit(s.h.state(), &hit, egui::Modifiers::NONE).unwrap();
        assert_eq!(
            picked.target,
            Some(Target::Built(object.id.clone().unwrap()))
        );
        s.h.state_mut().selection = Some(picked);
        s.h.run_steps(2);
        assert_eq!(marks(&s.h).selected, std::slice::from_ref(&key));
        assert!(boxes(&s.h).contains_key(&key), "{key:?}");
        s.h.key_press(Key::X);
        s.h.run_steps(2);
        assert!(!boxes(&s.h).contains_key(&key), "{key:?}");
    }
}

#[test]
fn a_large_list_is_made_off_the_ui_thread() {
    let mut s = in_3d();
    let id = generated(&s.h).objects[0].id.clone().unwrap();
    let key = ObjectKey::Built(id);
    let count = boxes(&s.h).len();
    let before = set_of(&s.h, &key);
    s.h.state_mut().views.active_mut().set_inline_objects(0);
    let again = (*generated(&s.h)).clone();
    s.h.state_mut().roads = RoadsState::Ready(Arc::new(again));
    s.h.run_steps(1);
    // the old boxes stay until the new ones are there
    assert_eq!(boxes(&s.h).len(), count);
    let set = |app: &NavesApp| {
        let scene = app.views.active().scene().unwrap();
        let scene = scene.read().unwrap();
        scene.objects.first().map(|set| set.objects.id())
    };
    run_until(&mut s.h, |app| set(app) != Some(before));
    assert_eq!(boxes(&s.h).len(), count);
}

/// The edit that takes away `object` of the build.
fn deletion(h: &Harness<'_, NavesApp>, object: &PlacedObject) -> NewObjectEdit {
    let frame = &h.state().edit.session().unwrap().source.frame;
    NewObjectEdit {
        object: object.id.clone().unwrap(),
        generated_model: object.model.clone(),
        generated_at: frame.to_geo(object.x, object.y).unwrap(),
        generated_yaw_deg: object.yaw.to_degrees(),
        edit: ObjectAction::Deleted,
        by: By::User,
    }
}

#[test]
fn a_deleted_object_goes_at_once_from_a_large_list_too() {
    let mut s = in_3d();
    let mut with_a_tree = (*generated(&s.h)).clone();
    let tree = PlacedObject {
        id: Some(format!("{TREE_PRESET}/forest:1:1/4").parse().unwrap()),
        model: OAK.to_string(),
        x: 700.0,
        y: 640.0,
        yaw: 0.0,
        scale: 1.0,
    };
    with_a_tree.vegetation = vec![tree.clone()];
    with_a_tree.vegetation_heights = vec![500.0];
    with_a_tree.vegetation_tilts = vec![Tilt {
        angle: 0.0,
        azimuth: 0.0,
    }];
    let with_a_tree = Arc::new(with_a_tree);
    s.h.state_mut().roads = RoadsState::Ready(Arc::clone(&with_a_tree));
    s.h.run_steps(2);
    let piece = with_a_tree.objects[3].clone();
    let key_of = |object: &PlacedObject| ObjectKey::Built(object.id.clone().unwrap());
    let model = place(&mut s.h, HOUSE, (720.0, 640.0), |_| {});
    let ObjectKey::Placed(model_id) = model else {
        panic!("{model:?}")
    };
    let all = boxes(&s.h).len();
    s.h.state_mut().views.active_mut().set_inline_objects(0);
    let is_settled = |h: &Harness<'_, NavesApp>| {
        let scene = h.state().views.active().scene().unwrap();
        let scene = scene.read().unwrap();
        scene.objects.iter().all(|set| set.gone.is_empty())
    };
    // `older`: a list with the object is being made when it is deleted
    for older in [false, true] {
        for key in [key_of(&piece), key_of(&tree), model.clone()] {
            let what = format!("{key:?}, older: {older}");
            assert!(boxes(&s.h).contains_key(&key), "{what}");
            if older {
                let again = Arc::new((*with_a_tree).clone());
                s.h.state_mut().roads = RoadsState::Ready(again);
                s.h.run_steps(1);
            }
            if key == model {
                s.h.state_mut().delete_object(model_id).unwrap();
            } else {
                let object = if key == key_of(&tree) { &tree } else { &piece };
                let new = deletion(&s.h, object);
                let app = s.h.state_mut();
                app.edit_objects(|objects, _| objects.set_object_edit(new))
                    .unwrap();
            }
            let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
            let mut frames = 0;
            while frames == 0 || !is_settled(&s.h) {
                assert!(Instant::now() < deadline, "{what}");
                s.h.run_steps(1);
                frames += 1;
                let left = boxes(&s.h);
                assert!(!left.contains_key(&key), "{what}, frame {frames}");
                assert_eq!(left.len(), all - 1, "the others stay: {what}");
            }
            s.h.key_press_modifiers(egui::Modifiers::CTRL, Key::Z);
            s.h.run_steps(1);
            run_until(&mut s.h, |app| {
                let scene = app.views.active().scene().unwrap();
                let scene = scene.read().unwrap();
                scene
                    .objects
                    .iter()
                    .any(|set| set.objects.find(&key).count() > 0)
            });
        }
    }
}

#[test]
fn the_old_boxes_stay_while_the_roads_are_built_again_and_select_nothing() {
    let mut s = in_3d();
    s.h.state_mut().tool = ToolId::SELECT;
    let object = generated(&s.h).objects[0].clone();
    let key = ObjectKey::Built(object.id.clone().unwrap());
    let at = (object.x, object.y);
    // a placed model at the same place, behind the box
    let placed = place(&mut s.h, BARREL, at, |_| {});
    let focus = ViewFocus {
        center: WorldPoint { x: at.0, y: at.1 },
        span_m: 60.0,
    };
    s.h.state_mut().views.active_mut().set_focus(focus);
    s.h.run_steps(2);
    let before = (set_of(&s.h, &key), boxes(&s.h).len());
    // a build that never ends
    let start = |s: &mut Setup| {
        s.h.state_mut().regenerate();
        s.h.state_mut().roads_job = None;
        s.h.state_mut().selection = None;
        s.h.run_steps(3);
        assert!(matches!(s.h.state().roads, RoadsState::Generating));
    };
    start(&mut s);
    assert_eq!((set_of(&s.h, &key), boxes(&s.h).len()), before);
    // twice in a row is the same
    start(&mut s);
    assert_eq!((set_of(&s.h, &key), boxes(&s.h).len()), before);
    let click = |s: &mut Setup, key: &ObjectKey| {
        let app = s.h.state_mut();
        let on = Pointed {
            at: WorldPoint { x: at.0, y: at.1 },
            z: Some(500.0),
            hit: Hit::Object(key.clone()),
            footing: crate::gui::viewport::Footing::Here,
            has_ground: true,
        };
        app.select(on.at, &on, egui::Modifiers::NONE);
        app.pointed = Some(on);
        app.shown_objects(None).marks.hovered
    };
    for level in [Key::Num7, Key::Num4] {
        s.h.key_press(level);
        s.h.run_steps(2);
        assert_eq!(click(&mut s, &key), None, "it is not marked");
        assert_eq!(s.h.state().selection, None);
    }
    s.h.key_press(Key::Num7);
    s.h.run_steps(2);
    assert_eq!(click(&mut s, &placed), Some(placed.clone()));
    assert!(s.h.state().selection.is_some(), "a placed model is there");
    // a build that fails takes the boxes away
    s.h.state_mut().roads = RoadsState::Failed("a test".to_string());
    s.h.run_steps(2);
    assert_eq!(boxes(&s.h).into_keys().collect::<Vec<_>>(), [placed]);
}

#[test]
fn a_placed_model_follows_a_stroke_while_it_is_dragged_and_the_built_ones_after_it() {
    let mut s = in_3d();
    s.h.key_press(Key::Num1);
    s.h.run_steps(2);
    let focus = ViewFocus {
        center: WorldPoint { x: 700.0, y: 640.0 },
        span_m: 200.0,
    };
    s.h.state_mut().views.active_mut().set_focus(focus);
    s.h.run_steps(2);
    let pos = s.h.state().seen_rect.center();
    let at = click_at(&mut s.h, pos).0;
    let key = place(&mut s.h, BARREL, (at.x, at.y), |_| {});
    let built = ObjectKey::Built(generated(&s.h).objects[0].id.clone().unwrap());
    let before = (boxes(&s.h)[&key].matrix[3][2], set_of(&s.h, &built));
    s.h.state_mut().tool = ToolId::BRUSH;
    s.h.run_steps(1);
    let end = start_stroke(&mut s.h, egui::vec2(30.0, 0.0));
    let raised = boxes(&s.h)[&key].matrix[3][2];
    assert!(raised > before.0 + 0.1, "{raised} from {}", before.0);
    assert_eq!(set_of(&s.h, &built), before.1, "not while it is dragged");
    finish_stroke(&mut s.h, end);
    s.h.run_steps(2);
    assert_ne!(
        set_of(&s.h, &built),
        before.1,
        "the roads lie on the new ground"
    );
}

/// How light a colour looks, 0 to 100 (CIE L*).
pub(super) fn lightness(c: egui::Color32) -> f64 {
    let linear = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let y = 0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b());
    if y > 0.008_856 {
        116.0 * y.cbrt() - 16.0
    } else {
        903.3 * y
    }
}

#[test]
fn the_kinds_differ_in_lightness() {
    let kinds = [
        ("road", map_objects::ROAD),
        ("plant", map_objects::PLANT),
        ("prop", map_objects::PROP),
        ("bridge", map_objects::BRIDGE),
        ("building", map_objects::BUILDING),
    ];
    for (i, (a, first)) in kinds.iter().enumerate() {
        for (b, second) in &kinds[i + 1..] {
            let apart = (lightness(*first) - lightness(*second)).abs();
            assert!(apart >= 10.0, "{a} and {b} are {apart:.1} apart");
        }
    }
}
