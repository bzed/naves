// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Place in the 3D view: the model hangs at the pointer as a box and a click puts it exactly there, on the ground or
//! on the top of what is pointed at. The real 3D view is driven by the pointer; the scene is read, nothing is drawn.

use std::sync::Arc;

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use naves_core::edits::objects::{Earthwork, HeightMode, PlacedModel};
use naves_core::forestry::FOREST_PRESET;
use naves_core::objects::{Leaning, ObjectId, PlacedObject, Tilt};
use naves_core::rocks::ROCK_PRESET;
use naves_render::{DVec3, Hit, Instance, ObjectKey, StandInKind, ViewPreset};

use super::built::Setup;
use super::stand_ins::{
    BARREL, HOUSE, NOBODY_HAS, OAK, TOWER, boxes, generated, ground_at, in_3d, place, sets,
    with_trusses,
};
use super::viewport3d::{box_round, camera, press};
use super::*;
use crate::gui::edit::overlay::OverlayShape;
use crate::gui::levels::roads::model_name;
use crate::gui::shortcuts::ToolId;
use crate::gui::viewport::WorldPoint;
use crate::gui::viewport::stand_ins::GHOST;
use crate::gui::viewport::terrain::screen_of;
use crate::gui::worker::RoadsState;

/// Puts Place on the model `model`.
fn hang(h: &mut Harness<'_, NavesApp>, model: &str) {
    let app = h.state_mut();
    app.item = Some(format!("model.{model}"));
    app.tool = ToolId::ADD;
    h.run_steps(2);
}

pub(super) fn ghost(h: &Harness<'_, NavesApp>) -> Option<Instance> {
    boxes(h).remove(&GHOST)
}

pub(super) fn models(h: &Harness<'_, NavesApp>) -> Vec<PlacedModel> {
    h.state()
        .edit
        .session()
        .unwrap()
        .source
        .objects
        .models
        .clone()
}

pub(super) fn map_at(h: &Harness<'_, NavesApp>, model: &PlacedModel) -> WorldPoint {
    h.state().model_origin(model).expect("on the map")
}

pub(super) fn screen(h: &Harness<'_, NavesApp>, at: DVec3) -> egui::Pos2 {
    screen_of(&camera(h), h.state().seen_rect, at).expect("in front of the camera")
}

pub(super) fn hover(h: &mut Harness<'_, NavesApp>, pos: egui::Pos2) {
    h.hover_at(pos);
    h.run_steps(3);
}

pub(super) fn click(h: &mut Harness<'_, NavesApp>, pos: egui::Pos2) {
    hover(h, pos);
    press(h, egui::PointerButton::Primary, pos, Modifiers::NONE, true);
    h.run_steps(1);
    press(h, egui::PointerButton::Primary, pos, Modifiers::NONE, false);
    h.run_steps(3);
}

/// The centre of the ground under the camera's view, a free place of the test map.
pub(super) fn centre(h: &Harness<'_, NavesApp>) -> egui::Pos2 {
    h.state().seen_rect.center()
}

/// The middle of the top of `b`.
pub(super) fn top_of(b: &Instance) -> DVec3 {
    let corners = b.corners().unwrap();
    corners[4..].iter().sum::<DVec3>() / 4.0
}

/// The sets of boxes without the one of the ghost: their identities.
pub(super) fn others(h: &Harness<'_, NavesApp>) -> Vec<u64> {
    sets(h)
        .into_iter()
        .filter(|(_, _, boxes)| boxes.iter().all(|b| b.key != GHOST))
        .map(|(id, ..)| id)
        .collect()
}

fn footprint_ghosts(h: &Harness<'_, NavesApp>) -> usize {
    let shapes = h.state().model_shapes();
    shapes
        .iter()
        .filter(|s| matches!(s, OverlayShape::Footprint { ghost: true, .. }))
        .count()
}

#[test]
fn place_puts_the_model_at_the_terrain_hit() {
    let mut s: Setup = in_3d();
    let h = &mut s.h;
    hang(h, HOUSE);
    h.state_mut().place_yaw = 30.0;
    let pos = centre(h);
    hover(h, pos + egui::vec2(60.0, 0.0));
    let first = ghost(h).expect("the house hangs at the pointer");
    let before = others(h);
    hover(h, pos);
    let hanging = ghost(h).expect("it follows the pointer");
    assert_ne!(first.matrix, hanging.matrix);
    assert_eq!(others(h), before, "only the ghost is made again");
    assert_eq!(footprint_ghosts(h), 0, "no flat ghost beside the box");
    let at = h.state().hover.expect("the ground under the pointer");
    let pointed = h.state().pointed.clone().unwrap();
    assert_eq!(pointed.hit, Hit::Terrain, "the ghost is not picked");
    assert!(
        h.state()
            .place_status()
            .is_some_and(|t| !t.contains(" on ")),
        "{:?}",
        h.state().place_status()
    );

    click(h, pos);
    let placed = models(h);
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].height, HeightMode::Ground);
    assert!((placed[0].yaw_deg - 30.0).abs() < 1e-9);
    let stands = map_at(h, &placed[0]);
    assert!(
        (stands.x - at.x).hypot(stands.y - at.y) < 0.01,
        "{stands:?} {at:?}"
    );
    let key = ObjectKey::Placed(placed[0].id);
    assert_eq!(boxes(h).remove(&key).unwrap().matrix, hanging.matrix);
    assert_eq!(h.state().selected_model(), Some(placed[0].id));
    // one step
    h.key_press_modifiers(Modifiers::CTRL, Key::Z);
    h.run_steps(3);
    assert_eq!(models(h).len(), 0);
    // the pointer leaves the view: nothing hangs
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_steps(3);
    assert_eq!(ghost(h), None);
    hover(h, pos);
    assert!(ghost(h).is_some());
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(ghost(h), None, "Select hangs nothing");
}

#[test]
fn place_on_a_deck_uses_the_hit_height() {
    let mut s = in_3d();
    let h = &mut s.h;
    let bridge = h.state().catalog.as_ref().unwrap().bridges()[0]
        .model
        .clone();
    let under = h.state().views.active().focus().unwrap().center;
    let deck_key = place(h, &bridge, (under.x, under.y), |new| {
        new.height = HeightMode::Offset(3.0);
    });
    let deck = boxes(h).remove(&deck_key).expect("the bridge");
    assert_eq!(deck.kind, StandInKind::Bridge);
    let top = top_of(&deck);
    hang(h, BARREL);
    let pos = screen(h, top);
    hover(h, pos);
    let pointed = h.state().pointed.clone().unwrap();
    assert_eq!(pointed.hit, Hit::Object(deck_key.clone()));
    let z = pointed.z.unwrap();
    assert!((z - top.z).abs() < 0.01, "{z} {top}");
    let hanging = ghost(h).expect("on the deck");
    assert!((hanging.corners().unwrap()[0].z - z).abs() < 0.01);
    let status = h.state().place_status().unwrap();
    let on = format!(" on {}", model_name(&bridge));
    assert!(status.contains(&on), "{status}");

    click(h, pos);
    let placed = models(h);
    assert_eq!(placed.len(), 2);
    let barrel = &placed[1];
    let HeightMode::Offset(metres) = barrel.height else {
        panic!("on the ground: {:?}", barrel.height);
    };
    let at = map_at(h, barrel);
    // the project doubles heights
    let stands = ground_at(h, at.x, at.y) + metres * 2.0;
    assert!((stands - z).abs() < 0.005, "{stands} {z}");
    assert!((at.x - pointed.at.x).hypot(at.y - pointed.at.y) < 0.01);
    let key = ObjectKey::Placed(barrel.id);
    assert_eq!(boxes(h).remove(&key).unwrap().matrix, hanging.matrix);
}

#[test]
fn the_status_line_names_the_rock_or_the_forest_object_below() {
    let mut s = in_3d();
    let h = &mut s.h;
    let under = h.state().views.active().focus().unwrap().center;
    for preset in [FOREST_PRESET, ROCK_PRESET] {
        let id: ObjectId = format!("{preset}/big:1:1/0").parse().unwrap();
        #[expect(clippy::cast_possible_truncation, reason = "metres of a map")]
        let zero = ground_at(h, under.x, under.y) as f32;
        let leaning = Leaning {
            objects: vec![PlacedObject {
                id: Some(id.clone()),
                model: TOWER.to_string(),
                x: under.x,
                y: under.y,
                yaw: 0.0,
                scale: 4.0,
            }],
            zeros_m: vec![zero],
            tilts: vec![Tilt::default()],
        };
        let mut changed = (*generated(h)).clone();
        (changed.forestry, changed.rocks) = if preset == ROCK_PRESET {
            (Leaning::default(), leaning)
        } else {
            (leaning, Leaning::default())
        };
        h.state_mut().roads = RoadsState::Ready(Arc::new(changed));
        h.run_steps(2);
        let key = ObjectKey::Built(id);
        let top = top_of(&boxes(h)[&key]);
        hang(h, BARREL);
        let pos = screen(h, top);
        hover(h, pos);
        assert_eq!(h.state().pointed.clone().unwrap().hit, Hit::Object(key));
        let status = h.state().place_status().unwrap();
        let on = format!(" on {}", model_name(TOWER));
        assert!(status.contains(&on), "{preset}: {status}");
    }
}

#[test]
fn on_a_wall_or_a_plant_the_model_goes_on_the_ground_behind_it() {
    let mut s = in_3d();
    let h = &mut s.h;
    let under = h.state().views.active().focus().unwrap().center;
    for (model, kind) in [(HOUSE, StandInKind::Building), (OAK, StandInKind::Plant)] {
        let key = place(h, model, (under.x, under.y), |new| new.scale = 4.0);
        let b = boxes(h).remove(&key).unwrap();
        assert_eq!(b.kind, kind);
        // the camera looks north: the south side of the box faces it; a plant has no top to stand on either
        let corners = b.corners().unwrap();
        let south = corners.iter().map(|c| c.y).fold(f64::INFINITY, f64::min);
        let target = if kind == StandInKind::Plant {
            top_of(&b)
        } else {
            let middle = corners.iter().sum::<DVec3>() / 8.0;
            DVec3::new(middle.x, south, middle.z)
        };
        hang(h, BARREL);
        let pos = screen(h, target);
        hover(h, pos);
        let pointed = h.state().pointed.clone().unwrap();
        assert_eq!(pointed.hit, Hit::Object(key.clone()), "{kind:?}");
        let at = h.state().hover.unwrap();
        let hanging = ghost(h).expect("behind it");
        let floor = hanging.corners().unwrap()[0].z;
        assert!(
            (floor - ground_at(h, at.x, at.y)).abs() < 0.01,
            "{kind:?} {floor}"
        );
        click(h, pos);
        let barrel = models(h).pop().unwrap();
        assert_eq!(barrel.height, HeightMode::Ground, "{kind:?}");
        let stands = map_at(h, &barrel);
        assert!((stands.x - at.x).hypot(stands.y - at.y) < 0.01);
        h.state_mut()
            .edit_objects(|objects, _| {
                objects.models.clear();
                Ok(())
            })
            .unwrap();
        h.state_mut().tool = ToolId::SELECT;
        h.run_steps(2);
    }
}

#[test]
fn a_wall_against_the_sky_takes_nothing_and_says_so() {
    let mut s = in_3d();
    let h = &mut s.h;
    hang(h, BARREL);
    let rect = h.state().seen_rect;
    // near the top of the view the ray passes the north edge of the map
    let pos = egui::pos2(rect.center().x, rect.top() + 4.0);
    let camera = camera(h);
    let ndc = naves_render::DVec2::new(0.0, 1.0 - 8.0 / f64::from(rect.height()));
    let ray = camera.ray(ndc, f64::from(rect.width()) / f64::from(rect.height()));
    let mut tree = box_round(ray.origin + ray.dir * 300.0);
    tree.kind = StandInKind::Plant;
    h.state_mut().views.active_mut().set_objects(vec![tree]);
    hover(h, pos);
    assert!(matches!(
        h.state().pointed.as_ref().unwrap().hit,
        Hit::Object(_)
    ));
    assert_eq!(ghost(h), None);
    let status = h.state().place_status().unwrap();
    assert!(status.contains("no ground"), "{status}");
    click(h, pos);
    assert_eq!(models(h).len(), 0);
    let notice = h.state().notice.expect("it says why");
    assert!(notice.contains("no ground"), "{notice}");
}

#[test]
fn alt_wheel_turns_the_hanging_model() {
    let mut s = in_3d();
    let h = &mut s.h;
    hang(h, HOUSE);
    let pos = centre(h);
    hover(h, pos);
    let north = ghost(h).unwrap();
    let before = camera(h);
    h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 10.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::ALT,
    });
    // the very frame of the wheel
    h.step();
    assert!((h.state().place_yaw - 15.0).abs() < 1e-9);
    let turned = ghost(h).unwrap();
    assert_ne!(turned.matrix, north.matrix);
    h.run_steps(5);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    let after = camera(h);
    assert_eq!(
        (after.eye, after.yaw, after.pitch),
        (before.eye, before.yaw, before.pitch),
        "the camera stays"
    );
    click(h, pos);
    let placed = models(h);
    assert!((placed[0].yaw_deg - 15.0).abs() < 1e-9);
}

#[test]
fn a_model_nobody_has_hangs_as_the_cube() {
    let mut s = in_3d();
    let h = &mut s.h;
    hang(h, NOBODY_HAS);
    let pos = centre(h);
    hover(h, pos);
    let cube = ghost(h).unwrap();
    assert_eq!(cube.kind, StandInKind::Unknown);
    assert_eq!(
        (cube.bbox_min, cube.bbox_max),
        ([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5])
    );
    let marks = {
        let scene = h.state().views.active().scene().unwrap();
        let scene = scene.read().unwrap();
        scene.marks.clone()
    };
    assert_eq!(marks.hovered, Some(GHOST), "outlined");
    let strength = sets(h)
        .into_iter()
        .find(|(_, _, b)| b.iter().any(|b| b.key == GHOST))
        .map(|(_, opacity, _)| opacity);
    assert!(strength.is_some_and(|o| o > 0.0 && o < 1.0), "{strength:?}");
}

/// A bridge 3 m over the ground in the middle of the view; the middle of its deck.
fn a_deck(h: &mut Harness<'_, NavesApp>) -> (ObjectKey, DVec3) {
    let bridge = h.state().catalog.as_ref().unwrap().bridges()[0]
        .model
        .clone();
    let under = h.state().views.active().focus().unwrap().center;
    let key = place(h, &bridge, (under.x, under.y), |new| {
        new.height = HeightMode::Offset(3.0);
    });
    let top = top_of(&boxes(h).remove(&key).expect("the bridge"));
    (key, top)
}

/// Whether the status line of the window has `text` in it.
pub(super) fn says(h: &Harness<'_, NavesApp>, text: &str) -> bool {
    h.query_by_label_contains(text).is_some()
}

#[test]
fn a_road_piece_over_a_deck_goes_on_the_ground_below() {
    let mut s = in_3d();
    let h = &mut s.h;
    let (deck, top) = a_deck(h);
    let road = h.state().catalog.as_ref().unwrap();
    let road = road.pieces(naves_core::catalog::Family::Asf1)[0]
        .model
        .clone();
    hang(h, &road);
    let pos = screen(h, top);
    hover(h, pos);
    let pointed = h.state().pointed.clone().unwrap();
    assert_eq!(pointed.hit, Hit::Object(deck));
    let hanging = ghost(h).expect("under the deck");
    assert_eq!(hanging.kind, StandInKind::Road);
    let status = h.state().place_status().unwrap();
    assert!(status.contains("on the ground below"), "{status}");
    click(h, pos);
    let placed = models(h).pop().unwrap();
    assert_eq!(placed.model, road);
    assert_eq!(
        (placed.height, placed.earthwork),
        (HeightMode::Ground, None)
    );
    let at = map_at(h, &placed);
    assert!((at.x - pointed.at.x).hypot(at.y - pointed.at.y) < 0.01);
    let key = ObjectKey::Placed(placed.id);
    assert_eq!(boxes(h).remove(&key).unwrap().matrix, hanging.matrix);
    // on the ground it is the ground
    hover(h, centre(h) + egui::vec2(0.0, 200.0));
    let status = h.state().place_status().unwrap();
    assert!(!status.contains("below"), "{status}");
}

#[test]
fn what_stands_on_a_top_shapes_no_ground() {
    let mut s = in_3d();
    let h = &mut s.h;
    let (_, top) = a_deck(h);
    let panel = h.state().catalog.as_ref().unwrap().panels()[0]
        .model
        .clone();
    hang(h, &panel);
    let pos = screen(h, top);
    click(h, pos);
    let on_deck = models(h).pop().unwrap();
    assert_eq!(on_deck.model, panel);
    assert!(matches!(on_deck.height, HeightMode::Offset(_)));
    assert_eq!(on_deck.earthwork, Some(Earthwork::None));
    let ground = centre(h) + egui::vec2(0.0, 200.0);
    click(h, ground);
    let on_ground = models(h).pop().unwrap();
    assert_eq!(
        (on_ground.height, on_ground.earthwork),
        (HeightMode::Ground, None)
    );
}

#[test]
fn a_model_on_a_truss_bridge_stands_on_the_deck() {
    let (mut s, [truss, ..]) = with_trusses();
    let h = &mut s.h;
    let under = h.state().views.active().focus().unwrap().center;
    let bridge = place(h, &truss.model, (under.x, under.y), |new| {
        new.height = HeightMode::Offset(2.0);
    });
    let ground = ground_at(h, under.x, under.y);
    // the project doubles heights
    let deck = DVec3::new(under.x, under.y, ground + 4.0 + truss.deck_height);
    hang(h, BARREL);
    let pos = screen(h, deck);
    hover(h, pos);
    let pointed = h.state().pointed.clone().unwrap();
    assert_eq!(pointed.hit, Hit::Object(bridge));
    assert!((pointed.z.unwrap() - deck.z).abs() < 0.01, "{pointed:?}");
    click(h, pos);
    let placed = models(h).pop().unwrap();
    assert_eq!(placed.model, BARREL);
    let HeightMode::Offset(metres) = placed.height else {
        panic!("{placed:?}")
    };
    let here = map_at(h, &placed);
    let zero = ground_at(h, here.x, here.y) + 2.0 * metres;
    assert!((zero - deck.z).abs() < 0.02, "{zero} is not {deck}");
}

#[test]
fn the_status_line_follows_the_pointer() {
    let mut s = in_3d();
    let h = &mut s.h;
    hang(h, BARREL);
    let rect = h.state().seen_rect;
    let sky = egui::pos2(rect.center().x, rect.top() + 4.0);
    // the sky: nothing to click on
    hover(h, sky);
    assert_eq!(h.state().hover, None);
    assert!(!says(h, "click to place"), "in the sky");
    assert!(says(h, "point at the ground"));
    let ground = centre(h);
    hover(h, ground);
    assert!(says(h, "click to place"));
    // a tree against the sky refuses, and what it said goes when the pointer moves on
    let camera = camera(h);
    let ndc = naves_render::DVec2::new(0.0, 1.0 - 8.0 / f64::from(rect.height()));
    let ray = camera.ray(ndc, f64::from(rect.width()) / f64::from(rect.height()));
    let mut tree = box_round(ray.origin + ray.dir * 300.0);
    tree.kind = StandInKind::Plant;
    h.state_mut().views.active_mut().set_objects(vec![tree]);
    click(h, sky);
    assert!(says(h, "there is no ground here"));
    hover(h, ground);
    assert!(says(h, "click to place"));
    assert!(!says(h, "there is no ground here"));
}

#[test]
fn a_top_beyond_the_edge_of_the_map_takes_nothing() {
    let mut s = in_3d();
    let h = &mut s.h;
    // a house on the edge reaches over it to the east
    let size = h.state().edit.session().unwrap().source.map_size_m;
    let key = place(h, HOUSE, (size - 2.0, 700.0), |new| new.scale = 8.0);
    let b = boxes(h).remove(&key).unwrap();
    let top = top_of(&b);
    assert!(top.x > size + 10.0, "{top}");
    // from above, over the hills between
    let views = &mut h.state_mut().views;
    assert!(views.active_mut().show_preset(ViewPreset::Above));
    h.run_steps(2);
    hang(h, BARREL);
    let pos = screen(h, top);
    hover(h, pos);
    assert_eq!(h.state().pointed.as_ref().unwrap().hit, Hit::Object(key));
    assert_eq!(ghost(h), None);
    let status = h.state().place_status().unwrap();
    assert!(status.contains("edge of the map"), "{status}");
    click(h, pos);
    assert_eq!(models(h).len(), 1);
    assert!(says(h, "edge of the map"));
}

#[test]
fn the_rest_of_a_wheel_notch_does_not_move_the_camera_when_alt_goes_up() {
    let mut s = in_3d();
    let h = &mut s.h;
    hang(h, HOUSE);
    let pos = centre(h);
    hover(h, pos);
    let before = camera(h);
    // egui spreads a notch of a mouse over the next 0.1 s; the pictures come 60 times a second
    let mut time = h.ctx.input(|i| i.time);
    let mut steps = |h: &mut Harness<'_, NavesApp>, count: usize| {
        for _ in 0..count {
            time += 1.0 / 60.0;
            h.input_mut().time = Some(time);
            h.step();
        }
    };
    let notch = |h: &mut Harness<'_, NavesApp>, modifiers| {
        // into the very next picture, whose time is set (a queued event gets one of its own)
        let events = &mut h.input_mut().events;
        events.push(egui::Event::ModifiersChanged(modifiers));
        events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers,
        });
    };
    notch(h, Modifiers::ALT);
    steps(h, 1);
    let up = egui::Event::ModifiersChanged(Modifiers::NONE);
    h.input_mut().events.push(up);
    steps(h, 1);
    let left = h.ctx.input(|i| i.smooth_scroll_delta.y);
    assert!(left > 0.0, "the notch still runs");
    steps(h, 20);
    assert_eq!(camera(h), before, "the camera stays");
    notch(h, Modifiers::NONE);
    steps(h, 20);
    assert_ne!(camera(h), before, "the next notch moves it again");
}
