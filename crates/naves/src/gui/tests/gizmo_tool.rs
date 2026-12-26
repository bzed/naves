// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The gizmo in the 3D view: the pointer takes hold of a handle or of the object, the box follows, and the release is
//! one edit. The real 3D view is driven by the pointer; the scene is read, nothing is drawn.

use std::sync::Arc;

use egui::{Key, Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use naves_core::edits::ObjectEdits;
use naves_core::edits::objects::{HeightMode, NewObjectEdit, ObjectAction, PlacedModel};
use naves_core::forestry::FOREST_PRESET;
use naves_core::heightmap::Heightmap;
use naves_core::objects::{ObjectId, PlacedObject};
use naves_core::power::POWER_PRESET;
use naves_core::power::models::WOOD5;
use naves_core::render::MapLayer;
use naves_core::rocks::ROCK_PRESET;
use naves_core::vegetation::TREE_PRESET;
use naves_export::transform::{Orientation, object_matrix, object_transform};
use naves_export::vegetation_stage::Tilt;
use naves_render::{DVec2, DVec3, Hit, ObjectKey};

use super::built::Setup;
use super::place3d::{ghost, hover, map_at, models, others, says, screen, top_of};
use super::stand_ins::{
    BARREL, HOUSE, OAK, STACK, TOWER, boxes, generated, ground_at, in_3d, marks, place,
};
use super::viewport3d::{camera, finish_stroke, press, run_until, start_stroke};
use super::*;
use crate::gui::edit::gizmo::{Axis, Eye, Gizmo, Handle, Pull, SIZE_PT};
use crate::gui::edit::hit::Target;
use crate::gui::levels::Level;
use crate::gui::shortcuts::ToolId;
use crate::gui::viewport::stand_ins::{GHOST, Site, zero_of};
use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, ViewKind, WorldPoint};
use crate::gui::worker::RoadsState;

const PRIMARY: egui::PointerButton = egui::PointerButton::Primary;
const NONE: Modifiers = Modifiers::NONE;
/// Where the tests put their models: in the middle of the view of [`near`].
const AT: (f64, f64) = (700.0, 640.0);

/// The 3D view 120 m wide around [`AT`].
fn near() -> Setup {
    let mut s = in_3d();
    s.h.state_mut().views.active_mut().set_focus(ViewFocus {
        center: WorldPoint { x: AT.0, y: AT.1 },
        span_m: 120.0,
    });
    s.h.run_steps(2);
    s
}

/// Selects `target` and takes `tool`.
pub(super) fn take(h: &mut Harness<'_, NavesApp>, target: Target, tool: ToolId) {
    let app = h.state_mut();
    app.selection = Some(crate::gui::selection::Selection {
        level: crate::gui::levels::Level::Objects,
        title: String::new(),
        rows: Vec::new(),
        origin: None,
        at: WorldPoint { x: AT.0, y: AT.1 },
        span_m: None,
        target: Some(target),
    });
    app.tool = tool;
    h.run_steps(2);
}

/// Places `model` at [`AT`], selects it and takes `tool`; its key.
fn with_model(
    h: &mut Harness<'_, NavesApp>,
    model: &str,
    tool: ToolId,
    change: impl FnOnce(&mut naves_core::edits::objects::NewModel),
) -> ObjectKey {
    let key = place(h, model, AT, change);
    let ObjectKey::Placed(id) = key else {
        panic!("{key:?}")
    };
    take(h, Target::Model(id), tool);
    key
}

/// The gizmo as the view shows it, and the eye that sees it.
pub(super) fn gizmo(h: &Harness<'_, NavesApp>) -> (Gizmo, Eye) {
    let app = h.state();
    let offer = app.gizmo_offer().expect("a gizmo");
    let source = &app.edit.session().unwrap().source;
    let site = Site {
        frame: &source.frame,
        map_size_m: source.map_size_m,
        height_scale: app.form.project.scale.height,
    };
    let heights = app.shown_heights().unwrap();
    let gizmo = Gizmo {
        anchor: zero_of(&offer.subject, &site, &heights).expect("on the map"),
        axes: offer.axes,
        handles: offer.handles,
    };
    let eye = Eye {
        camera: camera(h),
        rect: app.seen_rect,
    };
    (gizmo, eye)
}

fn handles(h: &Harness<'_, NavesApp>) -> Vec<Handle> {
    h.state()
        .gizmo_offer()
        .map(|offer| offer.handles)
        .unwrap_or_default()
}

/// A point of `handle` that is on no other one.
fn grab_point(h: &Harness<'_, NavesApp>, handle: Handle) -> Pos2 {
    let (gizmo, eye) = gizmo(h);
    let line = gizmo.line(&eye, handle).expect("a handle");
    let between = line.windows(2).flat_map(|ends| {
        let (a, b) = (ends[0], ends[1]);
        [0.3, 0.6, 0.9].map(|share| a + (b - a) * share)
    });
    between
        .filter(|pos| gizmo.pick(&eye, *pos) == Some(handle))
        .max_by(|a, b| {
            let off = |pos: &Pos2| (*pos - eye.screen(gizmo.anchor).unwrap()).length();
            off(a).total_cmp(&off(b))
        })
        .expect("it can be grabbed")
}

fn down(h: &mut Harness<'_, NavesApp>, pos: Pos2, modifiers: Modifiers) {
    h.event(egui::Event::ModifiersChanged(modifiers));
    hover(h, pos);
    press(h, PRIMARY, pos, modifiers, true);
    h.run_steps(1);
}

fn up(h: &mut Harness<'_, NavesApp>, pos: Pos2, modifiers: Modifiers) {
    press(h, PRIMARY, pos, modifiers, false);
    h.run_steps(2);
    h.event(egui::Event::ModifiersChanged(NONE));
    h.run_steps(2);
}

/// Presses at `from` and moves to `to` without letting go.
fn hold(h: &mut Harness<'_, NavesApp>, from: Pos2, to: Pos2) {
    down(h, from, NONE);
    hover(h, from + (to - from) * 0.5);
    hover(h, to);
}

fn drag(h: &mut Harness<'_, NavesApp>, from: Pos2, to: Pos2) {
    hold(h, from, to);
    up(h, to, NONE);
}

fn only(h: &Harness<'_, NavesApp>) -> PlacedModel {
    let all = models(h);
    assert_eq!(all.len(), 1);
    all[0].clone()
}

/// Where to press on the arrow of `axis`, and where to let go to pull it `metres` along itself.
fn along(h: &Harness<'_, NavesApp>, axis: Axis, metres: f64) -> (Pos2, Pos2) {
    let (gizmo, eye) = gizmo(h);
    let way = gizmo.axis(axis);
    let length = eye.metres_per_point(gizmo.anchor).unwrap() * f64::from(SIZE_PT);
    let grabbed = gizmo.anchor + way * (0.8 * length);
    let from = eye.screen(grabbed).unwrap();
    assert_eq!(gizmo.pick(&eye, from), Some(Handle::Move(axis)));
    (from, eye.screen(grabbed + way * metres).unwrap())
}

/// A point of the box of `key` that is on no handle.
fn body_point(h: &mut Harness<'_, NavesApp>, key: &ObjectKey) -> Pos2 {
    let corners = boxes(h)[key].corners().unwrap();
    let middle = corners.iter().sum::<DVec3>() / 8.0;
    let (gizmo, eye) = gizmo(h);
    let free = |share: f64| {
        let points = corners.iter().map(move |c| middle + (*c - middle) * share);
        points
            .filter_map(|p| eye.screen(p))
            .find(|p| gizmo.pick(&eye, *p).is_none())
    };
    let pos = [0.8, 0.6, 0.4].into_iter().find_map(free);
    let pos = pos.expect("a free place of the box");
    hover(h, pos);
    let pointed = h.state().pointed.clone().unwrap();
    assert_eq!(pointed.hit, Hit::Object(key.clone()));
    pos
}

fn undo(h: &mut Harness<'_, NavesApp>) {
    h.key_press_modifiers(Modifiers::CTRL, Key::Z);
    h.run_steps(3);
}

fn event_count(h: &Harness<'_, NavesApp>, is: impl Fn(&ViewEvent) -> bool) -> usize {
    h.state().seen_events.iter().filter(|e| is(e)).count()
}

#[test]
fn dragging_the_x_arrow_moves_along_x_only() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |new| {
        new.height = HeightMode::Offset(1.5);
    });
    let before = only(h);
    let (from, to) = along(h, Axis::X, 8.0);
    // the way of the pointer is not only along the arrow, which lies across the view
    drag(h, from, to + vec2(0.0, 25.0));
    let after = only(h);
    let (a, b) = (map_at(h, &before), map_at(h, &after));
    assert!((b.x - a.x - 8.0).abs() < 0.05, "{a:?} {b:?}");
    assert!((b.y - a.y).abs() < 1e-6, "{a:?} {b:?}");
    let expected = PlacedModel {
        at: after.at,
        ..before.clone()
    };
    assert_eq!(after, expected, "only the place changes");
    undo(h);
    assert_eq!(only(h), before, "one drag is one step");
}

#[test]
fn the_vertical_arrow_sets_the_height_offset() {
    let mut s = near();
    let h = &mut s.h;
    let key = with_model(h, HOUSE, ToolId::MOVE, |_| {});
    let before = only(h);
    // the project doubles heights: 6 m on the map are 3 real ones
    let (from, to) = along(h, Axis::Z, 6.0);
    drag(h, from, to);
    let after = only(h);
    let HeightMode::Offset(metres) = after.height else {
        panic!("{:?}", after.height)
    };
    assert!((metres - 3.0).abs() < 0.02, "{metres}");
    assert!((metres * 100.0 - (metres * 100.0).round()).abs() < 1e-9);
    assert_eq!(
        after,
        PlacedModel {
            height: after.height,
            ..before.clone()
        }
    );
    let floor = boxes(h)[&key].corners().unwrap()[0].z;
    assert!((floor - ground_at(h, AT.0, AT.1) - 2.0 * metres).abs() < 0.01);
    // back down: near the ground it is on the ground
    let by = |h: &mut Harness<'_, NavesApp>, map_metres: f64| {
        h.state_mut().route(&ViewEvent::Grab);
        h.state_mut()
            .route(&ViewEvent::Pull(Pull::Lift(map_metres)));
        h.state_mut().route(&ViewEvent::LetGo);
        only(h).height
    };
    assert_eq!(by(h, -2.0 * metres + 0.08), HeightMode::Ground);
    assert_eq!(by(h, 0.12), HeightMode::Offset(0.06));
    assert_eq!(by(h, 5000.0), HeightMode::Offset(100.0));
    assert_eq!(by(h, -5000.0), HeightMode::Offset(-100.0));
}

#[test]
fn without_a_height_scale_there_is_no_vertical_arrow() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    assert_eq!(handles(h).len(), 3);
    h.state_mut().form.project.scale.height = 0.0;
    h.run_steps(1);
    assert_eq!(handles(h), [Handle::Move(Axis::X), Handle::Move(Axis::Y)]);
    assert!(says(h, "height scale of the project is 0"));
}

#[test]
fn the_pitch_ring_is_absent_for_road_pieces() {
    let mut s = near();
    let h = &mut s.h;
    let catalog = h.state().catalog.clone().unwrap();
    let road = generated(h)
        .objects
        .iter()
        .map(|o| o.model.clone())
        .find(|m| crate::gui::viewport::stand_ins::is_laid_on_the_ground(Some(&catalog), m))
        .expect("a road piece");
    let panel = catalog.panels()[0].model.clone();
    let bridge = catalog.bridges()[0].model.clone();
    let flat = [Handle::Move(Axis::X), Handle::Move(Axis::Y)];
    let all = [flat[0], flat[1], Handle::Move(Axis::Z)];
    let rings = [Axis::X, Axis::Y, Axis::Z].map(Handle::Turn);
    for (model, moves, turns) in [
        (road.as_str(), &flat[..], &rings[2..]),
        (panel.as_str(), &all[..], &rings[2..]),
        (bridge.as_str(), &all[..], &rings[2..]),
        (HOUSE, &all[..], &rings[2..]),
        (STACK, &all[..], &rings[..]),
    ] {
        let key = with_model(h, model, ToolId::MOVE, |new| new.yaw_deg = 40.0);
        // the axes of the object change nothing about it
        h.state_mut().gizmo.local = true;
        assert_eq!(handles(h), moves, "{model}");
        assert_eq!(
            says(h, "has no height"),
            moves.len() < 3,
            "{model}: the status line says why"
        );
        h.state_mut().tool = ToolId::ROTATE;
        h.run_steps(1);
        assert_eq!(handles(h), turns, "{model}");
        assert_eq!(says(h, "only around the vertical"), turns.len() < 3);
        h.state_mut().tool = ToolId::SCALE;
        h.run_steps(1);
        assert_eq!(handles(h), [Handle::Scale], "{model}");
        let ObjectKey::Placed(id) = key else {
            panic!("{key:?}")
        };
        h.state_mut().delete_object(id).unwrap();
        h.run_steps(1);
    }
}

#[test]
fn an_object_of_the_build_moves_and_turns_only() {
    let mut s = near();
    let h = &mut s.h;
    let id = generated(h).objects[0].id.clone().unwrap();
    take(h, Target::Built(id), ToolId::MOVE);
    assert_eq!(handles(h), [Handle::Move(Axis::X), Handle::Move(Axis::Y)]);
    h.state_mut().tool = ToolId::ROTATE;
    h.run_steps(1);
    assert_eq!(handles(h), [Handle::Turn(Axis::Z)]);
    assert!(says(h, "only around the vertical"));
    h.state_mut().tool = ToolId::SCALE;
    h.run_steps(1);
    assert_eq!(handles(h), []);
    assert!(says(h, "keeps its size"));
}

#[test]
fn the_gizmo_is_there_only_in_3d_with_its_tools_and_one_object() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    for (tool, shown) in [
        (ToolId::MOVE, true),
        (ToolId::ROTATE, true),
        (ToolId::SCALE, true),
        (ToolId::SELECT, false),
        (ToolId::ADD, false),
    ] {
        h.state_mut().tool = tool;
        h.run_steps(1);
        assert_eq!(h.state().gizmo_offer().is_some(), shown, "{tool:?}");
    }
    h.state_mut().tool = ToolId::ROTATE;
    let selection = h.state_mut().selection.take();
    h.run_steps(1);
    assert!(h.state().gizmo_offer().is_none());
    assert!(says(h, "select an object first"));
    h.state_mut().selection = selection;
    h.key_press_modifiers(Modifiers::CTRL, Key::Tab);
    h.run_steps(2);
    assert_eq!(h.state().views.active().kind(), ViewKind::Map);
    assert!(h.state().gizmo_offer().is_none());
}

#[test]
fn a_ring_turns_the_model_about_its_axis() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, STACK, ToolId::ROTATE, |_| {});
    // from the south-west, where the ring around X is not seen from its edge
    let zero = gizmo(h).0.anchor;
    look(h, zero + DVec3::new(-60.0, -30.0, 25.0), zero);
    let (g, eye) = gizmo(h);
    // an eighth of the way around X, from north to up: the nose goes up by the same angle
    let ring = g.ring(&eye, Axis::X).unwrap();
    let north = ring
        .iter()
        .position(|p| (p.y - g.anchor.y) > 0.9 * (ring[0] - g.anchor).length())
        .expect("the point to the north");
    let on = |i: usize| eye.screen(ring[(north + i) % 64]).unwrap();
    let (from, to) = (on(6), on(14));
    assert_eq!(g.pick(&eye, from), Some(Handle::Turn(Axis::X)));
    drag(h, from, to);
    let after = only(h);
    // eight parts of 64
    assert!((after.pitch_deg - 45.0).abs() <= 1.0, "{after:?}");
    assert!(after.yaw_deg.abs() < 1e-9 && after.roll_deg.abs() < 1e-9);
    assert!((after.pitch_deg - after.pitch_deg.round()).abs() < 1e-9);
}

#[test]
fn the_ring_around_z_gives_the_yaw_of_the_map() {
    // the same quarter and a bit, on the map by the pointer around the model, in 3D by the ring
    let yaws = [(true, 0), (false, 0)].map(|(in_the_view, _)| {
        let mut s = near();
        let h = &mut s.h;
        with_model(h, STACK, ToolId::ROTATE, |new| {
            new.yaw_deg = 12.3;
            new.pitch_deg = 20.0;
            new.roll_deg = -7.0;
        });
        let turned = 47.6_f64;
        let app = h.state_mut();
        if in_the_view {
            app.route(&ViewEvent::Grab);
            app.route(&ViewEvent::Pull(Pull::Around {
                axis: DVec3::Z,
                deg: turned,
            }));
            app.route(&ViewEvent::LetGo);
        } else {
            app.views.switch();
            let on = |deg: f64| {
                let (sin, cos) = deg.to_radians().sin_cos();
                WorldPoint {
                    x: AT.0 + 3.0 * cos,
                    y: AT.1 + 3.0 * sin,
                }
            };
            two_d_drag(app, on(10.0), on(10.0 + turned));
        }
        let after = only(h);
        assert!((after.pitch_deg - 20.0).abs() < 1e-12 && (after.roll_deg + 7.0).abs() < 1e-12);
        after.yaw_deg
    });
    assert!((yaws[0] - 325.0).abs() < 1e-9, "{yaws:?}");
    assert_eq!(yaws[0].to_bits(), yaws[1].to_bits());
}

/// The events the map sends for a drag from `from` to `to`.
fn two_d_drag(app: &mut NavesApp, from: WorldPoint, to: WorldPoint) {
    let modifiers = NONE;
    for event in [
        ViewEvent::Press {
            at: from,
            modifiers,
            on: Pointed::flat(from),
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
    ] {
        app.route(&event);
    }
}

#[test]
fn edits_from_3d_equal_edits_from_2d() {
    let saved = [true, false].map(|in_the_view| {
        let mut s = near();
        let h = &mut s.h;
        with_model(h, HOUSE, ToolId::MOVE, |new| new.yaw_deg = 33.0);
        let (dx, dy) = (12.25, -7.5);
        let app = h.state_mut();
        if in_the_view {
            app.route(&ViewEvent::Grab);
            app.route(&ViewEvent::Pull(Pull::Level(DVec2::new(dx, dy))));
            app.route(&ViewEvent::LetGo);
        } else {
            app.views.switch();
            let at = |x: f64, y: f64| WorldPoint { x, y };
            two_d_drag(app, at(AT.0, AT.1), at(AT.0 + dx, AT.1 + dy));
        }
        let file = std::fs::read_to_string(s.dir.join("edits/objects.toml")).unwrap();
        assert_ne!(ObjectEdits::load(&s.dir).unwrap().models, []);
        file
    });
    assert_eq!(saved[0], saved[1]);
}

/// Four gestures: the tool, where to press and where to let go.
fn gestures(h: &mut Harness<'_, NavesApp>, key: &ObjectKey) -> Vec<(ToolId, Pos2, Pos2)> {
    let mut all = Vec::new();
    for (tool, handle) in [
        (ToolId::MOVE, Some(Handle::Move(Axis::Y))),
        (ToolId::ROTATE, Some(Handle::Turn(Axis::Y))),
        (ToolId::SCALE, Some(Handle::Scale)),
        (ToolId::MOVE, None),
    ] {
        h.state_mut().tool = tool;
        h.run_steps(1);
        let from = match handle {
            Some(handle) => grab_point(h, handle),
            None => body_point(h, key),
        };
        all.push((tool, from, from + vec2(-31.0, -23.0)));
    }
    all
}

#[test]
fn what_is_shown_during_a_drag_is_what_is_saved() {
    let mut s = near();
    let h = &mut s.h;
    let key = with_model(h, TOWER, ToolId::MOVE, |new| {
        new.yaw_deg = 25.0;
        new.pitch_deg = 10.0;
        new.scale = 9.0;
    });
    for (tool, from, to) in gestures(h, &key) {
        h.state_mut().tool = tool;
        h.run_steps(1);
        let (before, sets) = (only(h), others(h));
        let there = boxes(h)[&key].matrix;
        hold(h, from, to);
        let shown = ghost(h).expect("the box that is dragged");
        assert_ne!(shown.matrix, there, "{tool:?} at {from:?}");
        let solid =
            |set: &(u64, f32, Vec<naves_render::Instance>)| (set.1 - 1.0).abs() < f32::EPSILON;
        assert!(super::stand_ins::sets(h).iter().all(solid));
        assert_eq!(others(h), sets, "the other boxes are not made again");
        let marks = marks(h);
        assert_eq!(marks.hidden, Some(key.clone()), "the box at the old place");
        assert_eq!(marks.selected, [GHOST]);
        assert_eq!(only(h), before, "nothing is saved yet");
        up(h, to, NONE);
        assert_eq!(boxes(h)[&key].matrix, shown.matrix, "{tool:?}");
        assert!(ghost(h).is_none());
        assert_eq!(super::stand_ins::marks(h).hidden, None);
        assert_ne!(only(h), before);
        undo(h);
        assert_eq!(only(h), before, "one step");
    }
}

#[test]
fn a_dragged_box_is_drawn_as_strongly_as_its_layer() {
    let mut s = near();
    let tree = with_built(&mut s.h, TREE_PRESET, OAK);
    let stand = with_built(&mut s.h, FOREST_PRESET, TOWER);
    let rock = with_built(&mut s.h, ROCK_PRESET, BARREL);
    let h = &mut s.h;
    let key = with_model(h, TOWER, ToolId::MOVE, |new| new.scale = 9.0);
    let ObjectKey::Placed(id) = key else {
        panic!("{key:?}")
    };
    let opacity_of = |h: &Harness<'_, NavesApp>, key: &ObjectKey| {
        let mut sets = super::stand_ins::sets(h).into_iter();
        let set = sets.find(|(_, _, boxes)| boxes.iter().any(|b| b.key == *key));
        set.map(|(_, opacity, _)| opacity)
    };
    for (target, key, layer) in [
        (Target::Model(id), ObjectKey::Placed(id), MapLayer::Objects),
        (
            Target::Built(tree.clone()),
            ObjectKey::Built(tree),
            MapLayer::Trees,
        ),
        (
            Target::Built(stand.clone()),
            ObjectKey::Built(stand),
            MapLayer::Objects,
        ),
        (
            Target::Built(rock.clone()),
            ObjectKey::Built(rock),
            MapLayer::Trees,
        ),
    ] {
        // the layers of another level are faded
        h.state_mut().panel.active = Level::Roads;
        take(h, target.clone(), ToolId::MOVE);
        let before = opacity_of(h, &key).expect("its box");
        assert!(before < 1.0, "{before}");
        h.state_mut().route(&ViewEvent::Grab);
        h.run_steps(1);
        assert_eq!(opacity_of(h, &GHOST), Some(before), "{key:?}");
        h.state_mut().gizmo.cancel();
        // a hidden one cannot be moved without being seen
        h.state_mut().panel.on.remove(&layer);
        h.run_steps(1);
        h.state_mut().route(&ViewEvent::Grab);
        h.run_steps(1);
        assert_eq!(opacity_of(h, &GHOST), Some(1.0), "{key:?}");
        h.state_mut().gizmo.cancel();
        h.state_mut().panel.on.insert(layer);
        h.run_steps(1);
    }
}

#[test]
fn a_model_stays_where_it_was_let_go_while_the_list_is_made() {
    let mut s = near();
    let h = &mut s.h;
    let key = with_model(h, HOUSE, ToolId::MOVE, |_| {});
    place(h, BARREL, (AT.0 + 20.0, AT.1), |_| {});
    // every list is made on a thread from now on
    h.state_mut().views.active_mut().set_inline_objects(0);
    // where the house is seen, and whether it is the one of the list
    let seen = |h: &Harness<'_, NavesApp>| {
        let marks = marks(h);
        let mut seen: Vec<_> = boxes(h).into_values().collect();
        seen.retain(|b| (b.key == key || b.key == GHOST) && marks.hidden != Some(b.key.clone()));
        assert_eq!(seen.len(), 1, "one house: {seen:?}");
        assert_eq!(marks.selected, [seen[0].key.clone()]);
        (seen[0].matrix, seen[0].key == key)
    };
    let before = seen(h);
    let (from, to) = along(h, Axis::X, 8.0);
    hold(h, from, to);
    let (there, _) = seen(h);
    assert_ne!(there, before.0);
    press(h, PRIMARY, to, NONE, false);
    let deadline = std::time::Instant::now() + crate::gui::testing::HANG_GUARD;
    let mut is_of_the_list = false;
    while !is_of_the_list {
        h.run_steps(1);
        let now = seen(h);
        assert_eq!(now.0, there, "in every picture");
        is_of_the_list = now.1 && h.state().gizmo.dragged().is_none();
        assert!(
            std::time::Instant::now() < deadline,
            "the list is never made"
        );
        std::thread::yield_now();
    }
    // a drag that is given up goes back at once, also while a list is being made
    let (from, to) = along(h, Axis::X, 8.0);
    hold(h, from, to);
    assert_ne!(seen(h).0, there);
    h.state_mut().gizmo.cancel();
    place_later(h);
    h.run_steps(1);
    assert_eq!(seen(h), (there, true));
    up(h, to, NONE);
}

/// Places a barrel without a picture after it.
fn place_later(h: &mut Harness<'_, NavesApp>) {
    let barrel = models(h).pop().unwrap();
    let new = naves_core::edits::objects::NewModel {
        model: barrel.model,
        at: barrel.at,
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        scale: 2.0,
        height: HeightMode::Ground,
        earthwork: None,
        by: naves_core::edits::By::User,
    };
    let app = h.state_mut();
    app.edit_objects(|objects, _| objects.add_model(new))
        .unwrap();
}

#[test]
fn the_right_button_during_a_drag_neither_ends_nor_saves_it() {
    const SECONDARY: egui::PointerButton = egui::PointerButton::Secondary;
    let mut s = near();
    let h = &mut s.h;
    let key = with_model(h, TOWER, ToolId::MOVE, |new| new.scale = 9.0);
    let before = only(h);
    let looks = camera(h);
    let grabs = [
        grab_point(h, Handle::Move(Axis::X)),
        body_point(h, &key), // the object itself
    ];
    for from in grabs {
        for moves in [false, true] {
            let there = from + vec2(30.0, 0.0);
            hold(h, from, there);
            h.state_mut().seen_events.clear();
            let on = there
                + if moves {
                    vec2(15.0, 0.0)
                } else {
                    vec2(0.0, 0.0)
                };
            press(h, SECONDARY, there, NONE, true);
            h.run_steps(1);
            hover(h, on);
            press(h, SECONDARY, on, NONE, false);
            h.run_steps(2);
            assert!(h.state().gizmo.dragged().is_some(), "the drag goes on");
            assert_eq!(only(h), before, "nothing is saved yet");
            let to = from + vec2(60.0, 0.0);
            hover(h, to);
            up(h, to, NONE);
            let is_a_click = |e: &ViewEvent| {
                matches!(
                    e,
                    ViewEvent::Click { .. }
                        | ViewEvent::SecondaryClick { .. }
                        | ViewEvent::DoubleClick { .. }
                )
            };
            assert_eq!(event_count(h, is_a_click), 0, "for nothing else");
            assert_eq!(event_count(h, |e| *e == ViewEvent::LetGo), 1);
            assert_eq!(camera(h), looks);
            let after = only(h);
            undo(h);
            // the same as without the right button
            drag(h, from, to);
            let same = only(h);
            assert_ne!(same, before);
            let (a, b) = (map_at(h, &after), map_at(h, &same));
            assert!((a.x - b.x).hypot(a.y - b.y) < 1e-6, "{a:?} {b:?}");
            undo(h);
            assert_eq!(only(h), before);
        }
    }
}

/// Replaces the entry of the placed model `id` as the agent does.
fn agents_edit(h: &mut Harness<'_, NavesApp>, id: u64, change: impl FnOnce(&mut PlacedModel)) {
    let mut model = models(h).into_iter().find(|m| m.id == id).unwrap();
    change(&mut model);
    let new = naves_core::edits::objects::NewModel {
        model: model.model,
        at: model.at,
        yaw_deg: model.yaw_deg,
        pitch_deg: model.pitch_deg,
        roll_deg: model.roll_deg,
        scale: model.scale,
        height: model.height,
        earthwork: model.earthwork,
        by: naves_core::edits::By::Ai,
    };
    h.state_mut()
        .edit_objects(|objects, _| objects.replace_model(id, new))
        .unwrap();
    h.run_steps(1);
}

#[test]
fn an_edit_of_the_agent_to_the_dragged_object_drops_the_drag() {
    let mut s = near();
    let h = &mut s.h;
    let ObjectKey::Placed(other) = place(h, BARREL, (AT.0 + 20.0, AT.1), |_| {}) else {
        panic!("a placed model")
    };
    let ObjectKey::Placed(id) = with_model(h, HOUSE, ToolId::MOVE, |_| {}) else {
        panic!("a placed model")
    };
    let (from, to) = along(h, Axis::X, 8.0);
    // another object: the drag goes on
    hold(h, from, to);
    agents_edit(h, other, |model| model.scale = 3.0);
    assert!(h.state().gizmo.dragged().is_some());
    up(h, to, NONE);
    let house = |h: &Harness<'_, NavesApp>| models(h).into_iter().find(|m| m.id == id).unwrap();
    let moved = house(h);
    assert!((map_at(h, &moved).x - AT.0 - 8.0).abs() < 0.05);
    // the same: what the agent did stays, and the rest of the drag is nothing
    let (from, to) = along(h, Axis::X, 8.0);
    hold(h, from, to);
    agents_edit(h, id, |model| model.yaw_deg = 70.0);
    assert!(h.state().gizmo.dragged().is_none());
    hover(h, to + vec2(10.0, 0.0));
    up(h, to, NONE);
    let expected = PlacedModel {
        yaw_deg: 70.0,
        by: naves_core::edits::By::Ai,
        ..moved
    };
    assert_eq!(house(h), expected);
}

/// The action on the object `id` of the build in the file.
fn saved_action(s: &Setup, id: &ObjectId) -> Option<ObjectAction> {
    let edits = ObjectEdits::load(&s.dir).unwrap().objects;
    let edit = edits.into_iter().find(|edit| edit.object == *id)?;
    Some(edit.edit)
}

#[test]
fn an_edit_of_the_agent_to_the_dragged_object_of_the_build_drops_the_drag() {
    let mut s = near();
    let id = with_built(&mut s.h, POWER_PRESET, WOOD5.path);
    let other = generated(&s.h).objects[3].id.clone().unwrap();
    let frame = s.h.state().edit.session().unwrap().source.frame.clone();
    let geo = |x: f64| frame.to_geo(AT.0 + x, AT.1).unwrap();
    let agents = |h: &mut Harness<'_, NavesApp>, object: &ObjectId, edit: Option<ObjectAction>| {
        let changed = h.state_mut().edit_objects(|objects, _| match edit {
            Some(edit) => objects.set_object_edit(NewObjectEdit {
                object: object.clone(),
                generated_model: WOOD5.path.to_string(),
                generated_at: geo(0.0),
                generated_yaw_deg: 0.0,
                edit,
                by: naves_core::edits::By::Ai,
            }),
            None => Ok(u64::from(objects.reset_object(object))),
        });
        changed.unwrap();
        h.run_steps(1);
    };
    let moved = |x: f64| ObjectAction::Moved {
        at: geo(x),
        yaw_deg: 70.0,
    };
    let replaced = ObjectAction::Replaced {
        model: WOOD5.path.to_string(),
    };
    take(&mut s.h, Target::Built(id.clone()), ToolId::MOVE);
    // each comes while the object is being dragged: the first edit, another one, none any more and another action
    for edit in [Some(moved(20.0)), Some(moved(-9.0)), None, Some(replaced)] {
        let (from, to) = along(&s.h, Axis::X, 6.0);
        hold(&mut s.h, from, to);
        // another object: the drag goes on
        agents(&mut s.h, &other, Some(moved(30.0)));
        agents(&mut s.h, &other, None);
        assert!(s.h.state().gizmo.dragged().is_some(), "{edit:?}");
        agents(&mut s.h, &id, edit.clone());
        assert!(s.h.state().gizmo.dragged().is_none(), "{edit:?}");
        hover(&mut s.h, to + vec2(10.0, 0.0));
        up(&mut s.h, to, NONE);
        assert_eq!(saved_action(&s, &id), edit);
    }
    // the next drag is one again
    agents(&mut s.h, &id, None);
    let (from, to) = along(&s.h, Axis::X, 6.0);
    drag(&mut s.h, from, to);
    assert!(matches!(
        saved_action(&s, &id),
        Some(ObjectAction::Moved { .. })
    ));
}

#[test]
fn a_build_during_a_drag_ends_only_the_one_of_its_objects() {
    let mut s = near();
    with_model(&mut s.h, HOUSE, ToolId::MOVE, |_| {});
    let id = with_built(&mut s.h, POWER_PRESET, WOOD5.path);
    let ready = generated(&s.h);
    let mut moved = (*ready).clone();
    moved.objects.last_mut().unwrap().x += 5.0;
    let same = RoadsState::Ready(Arc::new((*ready).clone()));
    let other = RoadsState::Ready(Arc::new(moved));
    // a placed model does not care
    let before = only(&s.h);
    let (from, to) = along(&s.h, Axis::X, 8.0);
    hold(&mut s.h, from, to);
    s.h.state_mut().roads = RoadsState::Generating;
    s.h.run_steps(2);
    assert!(s.h.state().gizmo.dragged().is_some());
    s.h.state_mut().roads = RoadsState::Ready(Arc::clone(&ready));
    s.h.run_steps(2);
    up(&mut s.h, to, NONE);
    assert_ne!(only(&s.h), before);
    // an object of the build is gone while it is built again, and may be another one after it
    for (roads, goes_on) in [
        (RoadsState::Generating, false),
        (other, false),
        (same, true),
    ] {
        s.h.state_mut().roads = RoadsState::Ready(Arc::clone(&ready));
        take(&mut s.h, Target::Built(id.clone()), ToolId::MOVE);
        let (from, to) = along(&s.h, Axis::X, 8.0);
        hold(&mut s.h, from, to);
        s.h.state_mut().roads = roads;
        s.h.run_steps(2);
        assert_eq!(s.h.state().gizmo.dragged().is_some(), goes_on);
        up(&mut s.h, to, NONE);
        assert_eq!(built_edit(&s).is_some(), goes_on);
    }
}

#[test]
fn a_change_of_the_view_drops_the_drag() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    let before = only(h);
    let from = grab_point(h, Handle::Move(Axis::X));
    let to = from + vec2(50.0, 0.0);
    let switch = |h: &mut Harness<'_, NavesApp>| {
        h.key_press_modifiers(Modifiers::CTRL, Key::Tab);
        h.run_steps(2);
    };
    // let go over the map, or in 3D again
    for back_first in [false, true] {
        hold(h, from, to);
        switch(h);
        assert_eq!(h.state().views.active().kind(), ViewKind::Map);
        assert!(h.state().gizmo.dragged().is_none());
        if back_first {
            switch(h);
            hover(h, to + vec2(20.0, 0.0));
            up(h, to, NONE);
        } else {
            up(h, to, NONE);
            switch(h);
        }
        assert_eq!(h.state().views.active().kind(), ViewKind::ThreeD);
        assert_eq!(only(h), before);
        // the view holds nothing any more
        hover(h, from + vec2(0.0, 40.0));
        hover(h, from);
        assert!(h.state().gizmo.dragged().is_none());
        assert_eq!(only(h), before);
    }
    drag(h, from, to);
    assert_ne!(only(h), before, "and the next drag is one");
}

#[test]
fn the_gizmo_goes_with_the_object_and_the_marker_with_the_edit() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    let zero = gizmo(h).0.anchor;
    let (from, to) = along(h, Axis::Y, 10.0);
    hold(h, from, to);
    let moved = gizmo(h).0.anchor;
    assert!((moved.y - zero.y - 10.0).abs() < 0.1, "{zero} {moved}");
    assert!((moved.z - ground_at(h, moved.x, moved.y)).abs() < 1e-3);
    up(h, to, NONE);
    let at = h.state().selection.as_ref().unwrap().at;
    assert!((at.y - moved.y).abs() < 1e-6, "{at:?} {moved}");
}

#[test]
fn a_move_drag_across_the_horizon_keeps_the_last_hit() {
    let mut s = near();
    let h = &mut s.h;
    // a tall tower: it is grabbed high over the ground
    let key = with_model(h, TOWER, ToolId::MOVE, |new| new.scale = 10.0);
    let top = top_of(&boxes(h)[&key]);
    // from beside it, a little higher than its top
    look(h, top + DVec3::new(-10.0, -60.0, 14.0), top);
    let from = screen(h, top);
    let aim = top + DVec3::new(4.0, 9.0, 0.0);
    let to = screen(h, aim);
    down(h, from, NONE);
    hover(h, to);
    let sky = egui::pos2(to.x, h.state().seen_rect.top() + 3.0);
    let ray = Eye {
        camera: camera(h),
        rect: h.state().seen_rect,
    };
    assert!(ray.screen(top + DVec3::Y * 1e6).unwrap().y > sky.y);
    hover(h, sky);
    up(h, sky, NONE);
    let after = map_at(h, &only(h));
    assert!(
        (after.x - AT.0 - 4.0).abs() < 0.1 && (after.y - AT.1 - 9.0).abs() < 0.1,
        "in the plane of the top, not on the ground far behind: {after:?}"
    );
}

/// Puts the camera at `eye` and turns it to `target`.
fn look(h: &mut Harness<'_, NavesApp>, eye: DVec3, target: DVec3) {
    let d = (target - eye).normalize();
    let camera = naves_render::Camera {
        eye,
        yaw: d.x.atan2(d.y),
        pitch: d.z.asin(),
        ..camera(h)
    };
    h.state_mut().views.active_mut().set_camera(camera);
    h.run_steps(2);
}

#[test]
fn an_object_against_the_sky_is_moved_by_itself() {
    let mut s = near();
    let h = &mut s.h;
    let key = with_model(h, TOWER, ToolId::MOVE, |new| {
        new.scale = 5.0;
        new.height = HeightMode::Offset(60.0);
    });
    let b = boxes(h)[&key].clone();
    let middle = b.corners().unwrap().iter().sum::<DVec3>() / 8.0;
    // from below, with nothing but the sky behind it
    look(h, middle + DVec3::new(0.0, -40.0, -35.0), middle);
    let from = body_point(h, &key);
    drag(h, from, from + vec2(40.0, 0.0));
    let after = map_at(h, &only(h));
    assert!(after.x > AT.0 + 1.0, "{after:?}");
}

#[test]
fn a_wall_at_eye_level_is_moved_by_decimetres() {
    let mut s = near();
    let h = &mut s.h;
    let key = with_model(h, TOWER, ToolId::MOVE, |new| new.scale = 5.0);
    let b = boxes(h)[&key].clone();
    let middle = b.corners().unwrap().iter().sum::<DVec3>() / 8.0;
    look(h, middle + DVec3::new(-1.0, -12.0, 0.2), middle);
    // beside the arrows, as high as the eye
    let from = screen(h, middle) + vec2(-14.0, 0.0);
    hover(h, from);
    let pointed = h.state().pointed.clone().unwrap();
    assert_eq!(pointed.hit, Hit::Object(key));
    assert_eq!(gizmo(h).0.pick(&gizmo(h).1, from), None);
    let before = map_at(h, &only(h));
    drag(h, from, from + vec2(0.0, -3.0));
    let after = map_at(h, &only(h));
    let moved = (after.x - before.x).hypot(after.y - before.y);
    assert!((0.02..1.0).contains(&moved), "{moved} m by 3 points");
}

#[test]
fn a_press_beside_the_object_or_with_alt_is_not_its() {
    let mut s = near();
    let h = &mut s.h;
    let key = with_model(h, TOWER, ToolId::MOVE, |new| new.scale = 5.0);
    let other = place(h, TOWER, (AT.0 + 25.0, AT.1), |new| new.scale = 5.0);
    let before = models(h);
    // the ground, another object, and the object itself while Alt asks for an orbit
    let beside = screen(h, DVec3::new(AT.0 - 25.0, AT.1, ground_at(h, AT.0, AT.1)));
    let another = body_point(h, &other);
    let itself = body_point(h, &key);
    for (from, modifiers) in [(beside, NONE), (another, NONE), (itself, Modifiers::ALT)] {
        h.state_mut().seen_events.clear();
        let camera_before = camera(h);
        down(h, from, modifiers);
        hover(h, from + vec2(30.0, 10.0));
        up(h, from + vec2(30.0, 10.0), modifiers);
        assert_eq!(event_count(h, |e| *e == ViewEvent::Grab), 0, "{from:?}");
        assert_eq!(models(h), before);
        assert_eq!(camera(h) != camera_before, modifiers.alt, "Alt orbits");
    }
}

/// Whether the view draws a line or an area in exactly this colour.
fn is_drawn(h: &Harness<'_, NavesApp>, colour: egui::Color32) -> bool {
    fn has(shape: &egui::Shape, colour: egui::Color32) -> bool {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| has(shape, colour)),
            egui::Shape::Path(path) => {
                path.fill == colour || path.stroke.color == egui::epaint::ColorMode::Solid(colour)
            }
            _ => false,
        }
    }
    let shapes = &h.output().shapes;
    shapes.iter().any(|clipped| has(&clipped.shape, colour))
}

#[test]
fn the_other_handles_step_back_while_one_is_held() {
    use crate::gui::theme::gizmo::{X, Y};
    let mut s = near();
    let h = &mut s.h;
    with_model(h, STACK, ToolId::MOVE, |_| {});
    assert!(is_drawn(h, X) && is_drawn(h, Y));
    let from = grab_point(h, Handle::Move(Axis::X));
    hold(h, from, from + vec2(30.0, 0.0));
    assert!(is_drawn(h, X) && !is_drawn(h, Y));
    // once the drag is given up all are there again, also while the button is still down
    h.state_mut().tool = ToolId::ROTATE;
    h.run_steps(2);
    assert!(is_drawn(h, X) && is_drawn(h, Y));
    up(h, from, NONE);
    h.state_mut().tool = ToolId::SELECT;
    h.run_steps(2);
    assert!(!is_drawn(h, X) && !is_drawn(h, Y));
}

#[test]
fn rotate_and_scale_take_only_the_gizmo_in_3d() {
    let mut s = near();
    let h = &mut s.h;
    let key = with_model(h, TOWER, ToolId::ROTATE, |new| new.scale = 10.0);
    let before = only(h);
    for tool in [ToolId::ROTATE, ToolId::SCALE] {
        h.state_mut().tool = tool;
        h.run_steps(1);
        let from = body_point(h, &key);
        drag(h, from, from + vec2(-60.0, 10.0));
        assert_eq!(only(h), before, "{tool:?}");
    }
}

#[test]
fn a_handle_wins_over_what_is_behind_it() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    // another object right behind the arrow
    let from = grab_point(h, Handle::Move(Axis::X));
    hover(h, from);
    let under = h.state().hover.unwrap();
    place(h, BARREL, (under.x, under.y), |new| new.scale = 10.0);
    let selected = h.state().selection.as_ref().unwrap().target.clone();
    let before = (camera(h), models(h));
    // a click on it is for nothing else
    h.state_mut().seen_events.clear();
    down(h, from, NONE);
    up(h, from, NONE);
    assert_eq!(
        event_count(h, |e| matches!(
            e,
            ViewEvent::Click { .. } | ViewEvent::DoubleClick { .. } | ViewEvent::Press { .. }
        )),
        0
    );
    assert_eq!(h.state().selection.as_ref().unwrap().target, selected);
    assert_eq!((camera(h), models(h)), before);
    // Alt would turn the camera, and the wheel would move it
    h.state_mut().seen_events.clear();
    down(h, from, Modifiers::ALT);
    hover(h, from + vec2(30.0, 0.0));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 3.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: NONE,
    });
    hover(h, from + vec2(60.0, 0.0));
    up(h, from + vec2(60.0, 0.0), Modifiers::ALT);
    assert_eq!(camera(h), before.0, "the camera stays");
    assert_eq!(event_count(h, |e| matches!(e, ViewEvent::Press { .. })), 0);
    assert_eq!(event_count(h, |e| *e == ViewEvent::Grab), 1);
    let after = models(h);
    assert_ne!(after[0], before.1[0], "the drag moved the house");
    assert_eq!(after[1], before.1[1]);
}

#[test]
fn the_rest_of_a_wheel_notch_during_a_drag_does_not_move_the_camera() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    let from = grab_point(h, Handle::Move(Axis::X));
    hold(h, from, from + vec2(20.0, 0.0));
    let before = camera(h);
    // egui spreads a notch over the next 0.1 s; the button goes up 1/60 s after it
    let mut time = h.ctx.input(|i| i.time);
    let mut step = |h: &mut Harness<'_, NavesApp>, event: Option<egui::Event>| {
        h.input_mut().events.extend(event);
        time += 1.0 / 60.0;
        h.input_mut().time = Some(time);
        h.step();
    };
    let notch = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: NONE,
    };
    step(h, Some(notch));
    let up = egui::Event::PointerButton {
        pos: from + vec2(20.0, 0.0),
        button: PRIMARY,
        pressed: false,
        modifiers: NONE,
    };
    step(h, Some(up));
    assert!(h.ctx.input(|i| i.smooth_scroll_delta.y) > 0.0, "it runs on");
    for _ in 0..20 {
        step(h, None);
    }
    assert_eq!(camera(h), before);
}

#[test]
fn a_drag_goes_on_from_the_press_when_the_camera_moves() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    let (from, _) = along(h, Axis::X, 0.0);
    let (g, eye) = gizmo(h);
    let length = eye.metres_per_point(g.anchor).unwrap() * f64::from(SIZE_PT);
    let grabbed = g.anchor + DVec3::X * (0.8 * length);
    down(h, from, NONE);
    hover(h, from + vec2(20.0, 0.0));
    let mut camera = camera(h);
    camera.eye += DVec3::new(10.0, 0.0, 0.0);
    h.state_mut().views.active_mut().set_camera(camera);
    h.run_steps(1);
    let (_, eye) = gizmo(h);
    // the point that was grabbed, 5 m further east, seen from the new place
    let to = eye.screen(grabbed + DVec3::X * 5.0).unwrap();
    hover(h, to);
    up(h, to, NONE);
    let after = map_at(h, &only(h));
    assert!((after.x - AT.0 - 5.0).abs() < 0.05, "{after:?}");
}

#[test]
fn a_window_over_the_view_keeps_the_pointer() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    let from = grab_point(h, Handle::Move(Axis::X));
    h.state_mut().help_open = true;
    h.run_steps(3);
    let sheet = h.ctx.layer_id_at(from).expect("something is at the arrow");
    assert_ne!(sheet.order, egui::Order::Background, "a window covers it");
    let before = only(h);
    h.state_mut().seen_events.clear();
    drag(h, from, from + vec2(40.0, 0.0));
    assert_eq!(event_count(h, |e| *e == ViewEvent::Grab), 0);
    assert_eq!(only(h), before);
}

#[test]
fn a_drag_that_changes_nothing_is_no_edit() {
    let mut s = near();
    let h = &mut s.h;
    let key = with_model(h, TOWER, ToolId::MOVE, |new| {
        new.scale = 9.0;
        new.height = HeightMode::Offset(1.234);
        // a turn that is no whole degree stays, too
        new.yaw_deg = 12.3;
    });
    let edits = |h: &Harness<'_, NavesApp>| h.state().edit.session().unwrap().revision();
    let (before, revision) = (only(h), edits(h));
    for (tool, from, to) in gestures(h, &key) {
        h.state_mut().tool = tool;
        h.run_steps(1);
        down(h, from, NONE);
        hover(h, to);
        hover(h, from);
        up(h, from, NONE);
        assert_eq!(only(h), before, "{tool:?}");
    }
    // the ring around Z rounds the turn as soon as it turns, not before
    h.state_mut().tool = ToolId::ROTATE;
    h.run_steps(1);
    let from = grab_point(h, Handle::Turn(Axis::Z));
    down(h, from, NONE);
    hover(h, from + vec2(40.0, 0.0));
    hover(h, from);
    up(h, from, NONE);
    assert_eq!(only(h), before);
    assert_eq!(edits(h), revision);
}

#[test]
fn escape_and_a_change_of_tool_or_object_drop_the_drag() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    let before = only(h);
    let from = grab_point(h, Handle::Move(Axis::X));
    let to = from + vec2(50.0, 0.0);
    // Esc drops the drag and keeps the tool
    hold(h, from, to);
    assert!(h.state().gizmo.dragged().is_some());
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state().gizmo.dragged().is_none());
    assert!(ghost(h).is_none());
    assert_eq!(h.state().tool, ToolId::MOVE);
    hover(h, to + vec2(20.0, 0.0));
    up(h, to, NONE);
    assert_eq!(only(h), before);
    // another tool, or no selection
    for change in [
        (|app: &mut NavesApp| app.tool = ToolId::ROTATE) as fn(&mut NavesApp),
        |app| app.selection = None,
        |app| app.undo(),
    ] {
        let selection = h.state().selection.clone();
        hold(h, from, to);
        assert!(h.state().gizmo.dragged().is_some());
        change(h.state_mut());
        h.run_steps(1);
        assert!(h.state().gizmo.dragged().is_none());
        up(h, to, NONE);
        if !models(h).is_empty() {
            assert_eq!(only(h), before);
        }
        h.state_mut().tool = ToolId::MOVE;
        h.state_mut().selection = selection;
        h.run_steps(1);
    }
}

#[test]
fn shift_x_switches_between_the_axes_of_the_world_and_the_object() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, STACK, ToolId::MOVE, |new| {
        new.yaw_deg = 90.0;
        new.roll_deg = 90.0;
    });
    let axes = |h: &Harness<'_, NavesApp>| h.state().gizmo_offer().unwrap().axes;
    let is = |got: [DVec3; 3], want: [DVec3; 3]| {
        for (got, want) in got.into_iter().zip(want) {
            assert!((got - want).length() < 1e-6, "{got} is not {want}");
        }
    };
    let world = [DVec3::X, DVec3::Y, DVec3::Z];
    is(axes(h), world);
    assert!(says(h, "axes are the world's"));
    h.key_press_modifiers(Modifiers::SHIFT, Key::X);
    h.run_steps(2);
    assert!(says(h, "axes are the object's"));
    assert!((only(h).yaw_deg - 90.0).abs() < 1e-9, "nothing is edited");
    // it looks east: its right is south, and Move stays level
    is(axes(h), [-DVec3::Y, DVec3::X, DVec3::Z]);
    let (from, to) = along(h, Axis::X, 9.0);
    drag(h, from, to);
    let after = map_at(h, &only(h));
    assert!((after.y - AT.1 + 9.0).abs() < 0.1 && (after.x - AT.0).abs() < 1e-6);
    // Rotate has its own axes: it lies on its right side
    h.state_mut().tool = ToolId::ROTATE;
    h.run_steps(1);
    is(axes(h), [-DVec3::Z, DVec3::X, -DVec3::Y]);
    h.key_press_modifiers(Modifiers::SHIFT, Key::X);
    h.run_steps(2);
    is(axes(h), world);
}

/// The terrain of the project, evenly sloped: `east` and `north` metres up per metre.
fn slope(h: &mut Harness<'_, NavesApp>, (east, north): (f32, f32)) {
    let heights = h.state().shown_heights().unwrap();
    let side = usize::try_from(heights.size).unwrap();
    #[expect(clippy::cast_precision_loss, reason = "a small grid")]
    let sloped = (0..side * side)
        .map(|i| {
            let (x, y) = ((i % side) as f32, (i / side) as f32);
            200.0 + (x * east + y * north) * heights.cell_m
        })
        .collect();
    let sloped = Heightmap {
        h: sloped,
        ..(*heights).clone()
    };
    h.state_mut().shaped = Some((Arc::new(sloped), 0));
    h.run_steps(2);
}

/// Where the axes of `model` point: right, up, forward.
fn axes_of(model: &PlacedModel) -> [DVec3; 3] {
    let object = PlacedObject {
        id: None,
        model: model.model.clone(),
        x: 0.0,
        y: 0.0,
        yaw: model.yaw_deg.to_radians(),
        scale: 1.0,
    };
    let turned = Orientation::Free {
        pitch_rad: model.pitch_deg.to_radians(),
        roll_rad: model.roll_deg.to_radians(),
    };
    let [x, y, z, _] = object_matrix(&object_transform(&object, 0.0, turned, None));
    [x, y, z].map(|[x, y, z, _]| DVec3::new(f64::from(x), f64::from(y), f64::from(z)))
}

#[test]
fn shift_g_takes_pitch_and_roll_from_the_ground() {
    let mut s = near();
    let h = &mut s.h;
    // the rows of the map run from the south
    slope(h, (0.3, -0.45));
    let rise = |x: f64, y: f64| ground_at(h, x, y);
    let (east, north) = (
        rise(AT.0 + 10.0, AT.1) - rise(AT.0, AT.1),
        rise(AT.0, AT.1 + 10.0) - rise(AT.0, AT.1),
    );
    assert!((east.abs() - 3.0).abs() < 0.01 && (north.abs() - 4.5).abs() < 0.01);
    let normal = DVec3::new(-east, -north, 10.0).normalize();
    for yaw in [0.0, 37.123_4, 90.0, 200.0, 341.25] {
        let key = with_model(h, STACK, ToolId::SELECT, |new| {
            new.yaw_deg = yaw;
            new.pitch_deg = 77.0;
            new.scale = 1.5;
        });
        let before = only(h);
        h.key_press_modifiers(Modifiers::SHIFT, Key::G);
        h.run_steps(2);
        let after = only(h);
        let [_, up, _] = axes_of(&after);
        assert!((up - normal).length() < 3e-4, "yaw {yaw}: {up} {normal}");
        assert_eq!(
            after,
            PlacedModel {
                pitch_deg: after.pitch_deg,
                roll_deg: after.roll_deg,
                ..before.clone()
            },
            "nothing else"
        );
        undo(h);
        assert_eq!(only(h), before, "one step");
        let ObjectKey::Placed(id) = key else {
            panic!("{key:?}")
        };
        h.state_mut().delete_object(id).unwrap();
    }
}

#[test]
fn at_the_edge_of_the_map_a_model_follows_the_same_ground() {
    let mut s = near();
    let h = &mut s.h;
    let size = h.state().form.project.map_size_m();
    // the ground is level beyond the last vertices, which are a cell before the edge in the east and in the north
    let (east, north) = (0.3, -0.45);
    for (at, ground) in [
        ((0.1, 640.0), (east, north)),
        ((0.0, 640.0), (east, north)),
        ((700.0, 0.1), (east, north)),
        ((0.2, 0.1), (east, north)),
        ((size - 0.1, 640.0), (0.0, north)),
        ((700.0, size - 0.1), (east, 0.0)),
        ((0.1, size - 0.2), (east, 0.0)),
    ] {
        slope(h, ground);
        let normal = DVec3::new(-f64::from(ground.0), -f64::from(ground.1), 1.0).normalize();
        for yaw in [0.0, 45.0, 180.0, 290.0] {
            let ObjectKey::Placed(id) = place(h, STACK, at, |new| new.yaw_deg = yaw) else {
                panic!("a placed model")
            };
            take(h, Target::Model(id), ToolId::SELECT);
            h.key_press_modifiers(Modifiers::SHIFT, Key::G);
            h.run_steps(2);
            let [_, up, _] = axes_of(&only(h));
            assert!((up - normal).length() < 3e-3, "{at:?}, yaw {yaw}: {up}");
            h.state_mut().delete_object(id).unwrap();
        }
    }
}

/// The pitch and the roll that lay [`STACK`], turned to the north at `at`, on `ground`: its zero is a corner, and it is
/// read half a metre behind and beside that.
fn laid_stack(at: (f64, f64), ground: impl Fn(f64, f64) -> f64) -> (f64, f64) {
    let north = (ground(at.0, at.1 + 12.0) - ground(at.0, at.1 - 0.5)) / 12.5;
    let east = (ground(at.0 + 9.0, at.1) - ground(at.0 - 0.5, at.1)) / 9.5;
    let forward = DVec3::new(0.0, 1.0, north).normalize();
    let up = DVec3::new(1.0, 0.0, east).cross(forward).normalize();
    let right = forward.cross(up);
    (north.atan().to_degrees(), -right.z.atan2(up.z).to_degrees())
}

#[test]
fn shift_g_takes_the_ground_that_is_shown() {
    for in_3d in [true, false] {
        let mut s = near();
        let h = &mut s.h;
        let at = (AT.0 + 4.0, AT.1 - 6.0);
        let ObjectKey::Placed(id) = place(h, STACK, at, |_| {}) else {
            panic!("a placed model")
        };
        if !in_3d {
            h.key_press_modifiers(Modifiers::CTRL, Key::Tab);
            h.run_steps(2);
            assert_eq!(h.state().views.active().kind(), ViewKind::Map);
        }
        let old = h.state().shown_heights().unwrap();
        let serial = h.state().terrain_serial;
        h.key_press(Key::Num1);
        h.run_steps(2);
        h.state_mut().tool = ToolId::BRUSH;
        h.run_steps(1);
        let end = start_stroke(h, vec2(20.0, 0.0));
        finish_stroke(h, end);
        if !in_3d {
            // the map has the stroke once its heights are made again
            run_until(h, |app| app.map_serial == app.terrain_serial);
        }
        take(h, Target::Model(id), ToolId::SELECT);
        let HeightmapState::Ready(data) = &h.state().heightmap else {
            panic!("the map is ready")
        };
        let of_the_map = Arc::clone(&data.heightmap);
        // the roads are not fitted to the stroke yet
        h.state_mut().shaped = Some((Arc::clone(&old), serial));
        let (pitch, roll) = if in_3d {
            laid_stack(at, |x, y| ground_at(h, x, y))
        } else {
            laid_stack(at, |x, y| of_the_map.sample_game(x, y))
        };
        let (was, _) = laid_stack(at, |x, y| old.sample_game(x, y));
        assert!((pitch - was).abs() > 0.5, "the stroke tilts it: {pitch}");
        // at once: with the next frame the roads may be there
        h.state_mut().follow_ground();
        let model = only(h);
        assert!(
            (model.pitch_deg - pitch).abs() < 0.02 && (model.roll_deg - roll).abs() < 0.02,
            "in 3D: {in_3d}: {model:?} for {pitch}, {roll}"
        );
        // the roads that are fitted to it are newer than the map
        if !in_3d {
            let newer = h.state().terrain_serial;
            h.state_mut().shaped = Some((Arc::clone(&old), newer));
            h.state_mut().follow_ground();
            assert!((only(h).pitch_deg - was).abs() < 0.02);
        }
    }
}

#[test]
fn a_long_model_follows_the_ground_it_covers() {
    let mut s = near();
    let h = &mut s.h;
    // a step of the ground to the north of the zero, which only the far end of the stack reaches
    let flat = h.state().shown_heights().unwrap();
    let side = usize::try_from(flat.size).unwrap();
    let mut stepped = (*flat).clone();
    #[expect(clippy::cast_precision_loss, reason = "a small grid")]
    for (i, height) in stepped.h.iter_mut().enumerate() {
        let north = f64::from((i / side) as f32 * flat.cell_m);
        *height = if north > AT.1 + 8.0 { 204.0 } else { 200.0 };
    }
    h.state_mut().shaped = Some((Arc::new(stepped), 0));
    h.run_steps(2);
    with_model(h, STACK, ToolId::SELECT, |new| new.scale = 3.0);
    let far = ground_at(h, AT.0, AT.1 + 36.0) - ground_at(h, AT.0, AT.1);
    assert!(far.abs() > 3.9, "{far}");
    h.key_press_modifiers(Modifiers::SHIFT, Key::G);
    h.run_steps(2);
    // 36 m of stack and the half metre behind its zero
    let want = (far / 36.5).atan().to_degrees();
    assert!(
        (only(h).pitch_deg - want).abs() < 0.02,
        "{:?} {want}",
        only(h)
    );
}

#[test]
fn what_cannot_follow_the_ground_says_why() {
    let mut s = near();
    let h = &mut s.h;
    let bridge = h.state().catalog.as_ref().unwrap().bridges()[0]
        .model
        .clone();
    for model in [bridge.as_str(), HOUSE] {
        with_model(h, model, ToolId::SELECT, |_| {});
        let before = models(h);
        h.key_press_modifiers(Modifiers::SHIFT, Key::G);
        h.run_steps(2);
        assert_eq!(models(h), before);
        assert!(says(h, "always stand upright"), "{model}");
        assert!(h.query_by_label("Pitch").is_none(), "{model}");
    }
    let id = generated(h).objects[0].id.clone().unwrap();
    take(h, Target::Built(id), ToolId::SELECT);
    h.key_press_modifiers(Modifiers::SHIFT, Key::G);
    h.run_steps(2);
    assert!(says(h, "no pitch and roll of its own"));
    assert_eq!(ObjectEdits::load(&s.dir).unwrap().objects, []);
}

#[test]
fn why_something_cannot_follow_the_ground_goes_with_it() {
    let mut s = near();
    let h = &mut s.h;
    let bridge = h.state().catalog.as_ref().unwrap().bridges()[0]
        .model
        .clone();
    let of = |key: &ObjectKey| match key {
        ObjectKey::Placed(id) => Target::Model(*id),
        other => panic!("{other:?}"),
    };
    let bridge = with_model(h, &bridge, ToolId::SELECT, |_| {});
    let stack = place(h, STACK, (AT.0 + 30.0, AT.1), |_| {});
    let refused = |h: &mut Harness<'_, NavesApp>| {
        take(h, of(&bridge), ToolId::SELECT);
        h.key_press_modifiers(Modifiers::SHIFT, Key::G);
        h.run_steps(3);
        assert!(says(h, "always stand upright"), "it stays while it is true");
    };
    // another object, no object, another tool
    refused(h);
    take(h, of(&stack), ToolId::SELECT);
    assert!(!says(h, "always stand upright"));
    refused(h);
    h.state_mut().selection = None;
    h.run_steps(2);
    assert!(!says(h, "always stand upright"));
    refused(h);
    h.state_mut().tool = ToolId::MOVE;
    h.run_steps(2);
    assert!(says(h, "drag an arrow"));
    // and it ends what was said before when it works, in the same frame
    let app = h.state_mut();
    app.notice = Some("Click at least three points.");
    app.selection.as_mut().unwrap().target = Some(of(&stack));
    app.follow_ground();
    assert_eq!(app.notice, None);
}

/// Adds an object of the build at [`AT`]: a power pole, or a tree, a forest object or a rock that leans.
fn with_built(h: &mut Harness<'_, NavesApp>, preset: &str, model: &str) -> ObjectId {
    let id: ObjectId = format!("{preset}/forest:1:1/4").parse().unwrap();
    let object = PlacedObject {
        id: Some(id.clone()),
        model: model.to_string(),
        x: AT.0,
        y: AT.1,
        yaw: 0.5,
        scale: 1.0,
    };
    #[expect(clippy::cast_possible_truncation, reason = "metres of a map")]
    let height = ground_at(h, AT.0, AT.1) as f32 - 0.25;
    let mut changed = (*generated(h)).clone();
    let tilt = Tilt {
        angle: 0.2,
        azimuth: 1.0,
    };
    let leaning = match preset {
        FOREST_PRESET => Some(&mut changed.forestry),
        ROCK_PRESET => Some(&mut changed.rocks),
        _ => None,
    };
    if let Some(leaning) = leaning {
        leaning.objects.push(object);
        leaning.zeros_m.push(height);
        leaning.tilts.push(tilt);
    } else if preset == TREE_PRESET {
        changed.vegetation = vec![object];
        changed.vegetation_heights = vec![height];
        changed.vegetation_tilts = vec![tilt];
    } else {
        changed.objects.push(object);
        changed.heights.push(height);
        changed.pitches.push(0.0);
        changed.rolls.push(0.0);
    }
    h.state_mut().roads = RoadsState::Ready(Arc::new(changed));
    h.run_steps(2);
    id
}

fn built_edit(s: &Setup) -> Option<((f64, f64), f64)> {
    let edits = ObjectEdits::load(&s.dir).unwrap();
    let edit = edits.objects.first()?;
    let ObjectAction::Moved { at, yaw_deg } = edit.edit else {
        panic!("{edit:?}")
    };
    let frame = &s.h.state().edit.session().unwrap().source.frame;
    Some((frame.to_map(at.0, at.1).unwrap(), yaw_deg))
}

#[test]
fn what_leans_is_dragged_with_its_lean() {
    for (preset, model) in [
        (TREE_PRESET, OAK),
        (FOREST_PRESET, TOWER),
        (ROCK_PRESET, BARREL),
    ] {
        is_dragged_with_its_lean(preset, model);
    }
}

fn is_dragged_with_its_lean(preset: &str, model: &str) {
    let mut s = near();
    let id = with_built(&mut s.h, preset, model);
    let key = ObjectKey::Built(id.clone());
    let there = boxes(&s.h)[&key].clone();
    take(&mut s.h, Target::Built(id), ToolId::MOVE);
    let (from, to) = along(&s.h, Axis::X, 10.0);
    hold(&mut s.h, from, to);
    let shown = ghost(&s.h).expect("its box");
    assert_eq!(shown.kind, there.kind);
    assert_eq!(shown.matrix[..3], there.matrix[..3], "it leans as before");
    let zero = gizmo(&s.h).0.anchor;
    // as far under the ground as the build put it
    assert!((zero.z - ground_at(&s.h, zero.x, zero.y) + 0.25).abs() < 1e-2);
    assert!((zero.x - AT.0 - 10.0).abs() < 0.05, "{zero}");
    assert_eq!(marks(&s.h).hidden, Some(key));
    up(&mut s.h, to, NONE);
    let ((x, y), yaw) = built_edit(&s).expect("one edit");
    // over a hill it climbs with the ground
    let far = Pull::Level(DVec2::new(600.0, 0.0));
    s.h.state_mut().route(&ViewEvent::Grab);
    s.h.state_mut().route(&ViewEvent::Pull(far));
    s.h.run_steps(1);
    let there = gizmo(&s.h).0.anchor;
    let climbed = there.z - zero.z;
    assert!(climbed.abs() > 5.0, "{climbed}");
    assert!((there.z - ground_at(&s.h, there.x, there.y) + 0.25).abs() < 1e-2);
    s.h.state_mut().gizmo.cancel();
    assert!((x - zero.x).abs() < 1e-3 && (y - AT.1).abs() < 1e-3);
    assert!((yaw - 0.5_f64.to_degrees()).abs() < 1e-9);
}

fn pull(h: &mut Harness<'_, NavesApp>, tool: ToolId, pull: Pull) {
    h.state_mut().tool = tool;
    h.run_steps(1);
    for event in [ViewEvent::Grab, ViewEvent::Pull(pull), ViewEvent::LetGo] {
        h.state_mut().route(&event);
    }
    h.run_steps(1);
}

#[test]
fn a_turned_object_of_the_build_keeps_its_place_and_its_turn() {
    let mut s = near();
    let id = with_built(&mut s.h, POWER_PRESET, WOOD5.path);
    take(&mut s.h, Target::Built(id.clone()), ToolId::ROTATE);
    // a drag back to where it began is no edit
    let nothing = Pull::Around {
        axis: DVec3::Z,
        deg: 0.0,
    };
    pull(&mut s.h, ToolId::ROTATE, nothing);
    pull(&mut s.h, ToolId::MOVE, Pull::Level(DVec2::ZERO));
    assert_eq!(built_edit(&s), None);
    let quarter = Pull::Around {
        axis: DVec3::Z,
        deg: 90.0,
    };
    pull(&mut s.h, ToolId::ROTATE, quarter);
    let ((x, y), yaw) = built_edit(&s).unwrap();
    assert!(
        (x - AT.0).abs() < 1e-3 && (y - AT.1).abs() < 1e-3,
        "{x} {y}"
    );
    let turned = (0.5_f64.to_degrees() - 90.0).round() + 360.0;
    assert!((yaw - turned).abs() < 1e-9, "{yaw}");
    // the roads were not built again: a move from there keeps the turn
    let by = Pull::Level(DVec2::new(6.0, 3.0));
    pull(&mut s.h, ToolId::MOVE, by);
    let ((x, y), yaw) = built_edit(&s).unwrap();
    assert!((x - AT.0 - 6.0).abs() < 1e-3 && (y - AT.1 - 3.0).abs() < 1e-3);
    assert!((yaw - turned).abs() < 1e-9, "{yaw}");
    // and a turn after that the place
    let eighth = Pull::Around {
        axis: DVec3::Z,
        deg: -45.0,
    };
    pull(&mut s.h, ToolId::ROTATE, eighth);
    let ((x, y), yaw) = built_edit(&s).unwrap();
    assert!((x - AT.0 - 6.0).abs() < 1e-3 && (y - AT.1 - 3.0).abs() < 1e-3);
    assert!((yaw - (0.5_f64.to_degrees() + 45.0).round()).abs() < 1e-9);
}

#[test]
fn a_move_before_the_roads_are_built_again_keeps_the_turn() {
    for (preset, model) in [
        (TREE_PRESET, OAK),
        (FOREST_PRESET, TOWER),
        (ROCK_PRESET, BARREL),
        ("road", "dz\\structures\\roads\\parts\\asf1_25.p3d"),
    ] {
        let mut s = near();
        let id = with_built(&mut s.h, preset, model);
        take(&mut s.h, Target::Built(id), ToolId::ROTATE);
        let quarter = Pull::Around {
            axis: DVec3::Z,
            deg: 90.0,
        };
        pull(&mut s.h, ToolId::ROTATE, quarter);
        let (_, turned) = built_edit(&s).unwrap();
        let by = Pull::Level(DVec2::new(6.0, 3.0));
        pull(&mut s.h, ToolId::MOVE, by);
        let ((x, y), yaw) = built_edit(&s).unwrap();
        assert!((x - AT.0 - 6.0).abs() < 1e-3 && (y - AT.1 - 3.0).abs() < 1e-3);
        assert_eq!(yaw.to_bits(), turned.to_bits(), "{preset}: {yaw}");
    }
}

#[test]
fn a_move_shows_the_turn_that_it_saves() {
    let mut s = near();
    let id = with_built(&mut s.h, POWER_PRESET, WOOD5.path);
    take(&mut s.h, Target::Built(id), ToolId::ROTATE);
    let quarter = Pull::Around {
        axis: DVec3::Z,
        deg: 90.0,
    };
    pull(&mut s.h, ToolId::ROTATE, quarter);
    // the roads are not built again: the last build does not have the turn
    s.h.state_mut().tool = ToolId::MOVE;
    s.h.run_steps(1);
    let by = Pull::Level(DVec2::new(6.0, 3.0));
    for event in [ViewEvent::Grab, ViewEvent::Pull(by)] {
        s.h.state_mut().route(&event);
    }
    let Some(crate::gui::edit::gizmo_tool::Subject::Built(shown)) =
        s.h.state().gizmo.dragged().cloned()
    else {
        panic!("it is dragged");
    };
    s.h.state_mut().route(&ViewEvent::LetGo);
    let ((x, y), yaw) = built_edit(&s).unwrap();
    let shown = &shown.object;
    let off = (shown.yaw.to_degrees() - yaw).rem_euclid(360.0);
    assert!(off.min(360.0 - off) < 1e-6, "{yaw} is not {}", shown.yaw);
    assert!((shown.x - x).hypot(shown.y - y) < 1e-3);
}

#[test]
fn the_axes_do_not_switch_during_a_drag() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |new| new.yaw_deg = 90.0);
    let axes = |h: &Harness<'_, NavesApp>| h.state().gizmo_offer().unwrap().axes;
    let before = axes(h);
    let (from, to) = along(h, Axis::X, 9.0);
    hold(h, from, to);
    h.key_press_modifiers(Modifiers::SHIFT, Key::X);
    h.run_steps(2);
    assert_eq!(axes(h), before, "the arrow that is held");
    up(h, to, NONE);
    let after = map_at(h, &only(h));
    assert!((after.x - AT.0 - 9.0).abs() < 0.1 && (after.y - AT.1).abs() < 1e-6);
    h.key_press_modifiers(Modifiers::SHIFT, Key::X);
    h.run_steps(2);
    assert_ne!(axes(h), before);
}

#[test]
fn the_turns_of_the_build_are_saved_as_whole_degrees() {
    let mut s = near();
    let id = with_built(&mut s.h, POWER_PRESET, WOOD5.path);
    take(&mut s.h, Target::Built(id), ToolId::ROTATE);
    // to degrees that do not come back from radians as they were
    for want in [3.0_f64, 6.0, 12.0, 15.0, 29.0, 58.0, 101.0, 205.0, 359.0] {
        let by = Pull::Around {
            axis: DVec3::Z,
            deg: 0.5_f64.to_degrees() - want,
        };
        pull(&mut s.h, ToolId::ROTATE, by);
        let (_, yaw) = built_edit(&s).unwrap();
        assert_eq!(yaw.to_bits(), want.to_bits(), "{yaw} is not {want}");
    }
}

#[test]
fn a_replaced_object_of_the_build_stays_where_it_is() {
    for (preset, model) in [
        (POWER_PRESET, WOOD5.path),
        (FOREST_PRESET, TOWER),
        (ROCK_PRESET, BARREL),
    ] {
        stays_where_it_is_once_replaced(preset, model);
    }
}

fn stays_where_it_is_once_replaced(preset: &str, model: &str) {
    let mut s = near();
    let id = with_built(&mut s.h, preset, model);
    let frame = s.h.state().edit.session().unwrap().source.frame.clone();
    let replaced = ObjectAction::Replaced {
        model: HOUSE.to_string(),
    };
    let edit = NewObjectEdit {
        object: id.clone(),
        generated_model: model.to_string(),
        generated_at: frame.to_geo(AT.0, AT.1).unwrap(),
        generated_yaw_deg: 0.0,
        edit: replaced.clone(),
        by: naves_core::edits::By::User,
    };
    let app = s.h.state_mut();
    app.edit_objects(|objects, _| objects.set_object_edit(edit))
        .unwrap();
    // there is one edit of an object: a move or a turn would be in the place of the replacement
    let turn = Pull::Around {
        axis: DVec3::Z,
        deg: 90.0,
    };
    let by = Pull::Level(DVec2::new(6.0, 3.0));
    for (tool, by) in [(ToolId::MOVE, by), (ToolId::ROTATE, turn)] {
        take(&mut s.h, Target::Built(id.clone()), tool);
        assert!(s.h.state().gizmo_offer().is_none(), "{preset} {tool:?}");
        pull(&mut s.h, tool, by);
        assert_eq!(
            saved_action(&s, &id),
            Some(replaced.clone()),
            "{preset} {tool:?}"
        );
        let status = s.h.state().gizmo_status().expect("it says why");
        assert!(status.contains("replaced"), "{status}");
    }
    // without the replacement it goes on
    let app = s.h.state_mut();
    app.edit_objects(|objects, _| Ok(objects.reset_object(&id)))
        .unwrap();
    pull(&mut s.h, ToolId::MOVE, by);
    assert!(built_edit(&s).is_some());
}

#[test]
fn an_object_of_the_build_is_looked_up_once_per_build() {
    let mut s = near();
    let h = &mut s.h;
    let there = with_built(h, TREE_PRESET, OAK);
    // a removed tree stays selected; the next build does not have it
    let gone: ObjectId = format!("{TREE_PRESET}/forest:1:1/5").parse().unwrap();
    for (id, has_one) in [(there, true), (gone, false)] {
        take(h, Target::Built(id), ToolId::MOVE);
        for _ in 0..2 {
            assert_eq!(h.state().gizmo_offer().is_some(), has_one);
            h.state_mut().gizmo.lookups = 0;
            h.run_steps(5);
            assert_eq!(h.state().gizmo.lookups, 0, "in the same build");
            let again = (*generated(h)).clone();
            h.state_mut().roads = RoadsState::Ready(Arc::new(again));
            h.run_steps(5);
            assert_eq!(h.state().gizmo.lookups, 1, "in the next build");
        }
    }
}

#[test]
fn an_object_of_the_build_that_is_taken_away_has_no_gizmo() {
    let mut s = near();
    let h = &mut s.h;
    let id = with_built(h, POWER_PRESET, WOOD5.path);
    take(h, Target::Built(id.clone()), ToolId::MOVE);
    assert!(h.state().gizmo_offer().is_some());
    let frame = h.state().edit.session().unwrap().source.frame.clone();
    let gone = NewObjectEdit {
        object: id,
        generated_model: WOOD5.path.to_string(),
        generated_at: frame.to_geo(AT.0, AT.1).unwrap(),
        generated_yaw_deg: 0.0,
        edit: ObjectAction::Deleted,
        by: naves_core::edits::By::User,
    };
    let app = h.state_mut();
    app.edit_objects(|objects, _| objects.set_object_edit(gone))
        .unwrap();
    h.run_steps(1);
    assert!(h.state().gizmo_offer().is_none());
}

#[test]
fn a_model_does_not_leave_the_map() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, HOUSE, ToolId::MOVE, |_| {});
    for event in [
        ViewEvent::Grab,
        ViewEvent::Pull(Pull::Level(DVec2::new(5.0, 0.0))),
        ViewEvent::Pull(Pull::Level(DVec2::new(5000.0, 0.0))),
        ViewEvent::LetGo,
    ] {
        h.state_mut().route(&event);
    }
    let there = only(h);
    let after = map_at(h, &there);
    assert!((after.x - AT.0 - 5.0).abs() < 1e-3, "{after:?}");
    // less than a centimetre is no move
    pull(h, ToolId::MOVE, Pull::Level(DVec2::new(0.004, -0.008)));
    assert_eq!(only(h), there);
}

#[test]
fn pitch_and_roll_are_properties_of_a_model_that_has_them() {
    let mut s = near();
    let h = &mut s.h;
    with_model(h, STACK, ToolId::SELECT, |_| {});
    for (name, value) in [("Pitch", "12.5"), ("Roll", "-200")] {
        h.get_by_label(name).focus();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(egui::Event::Text(value.to_string()));
        h.key_press(Key::Enter);
        h.run_steps(3);
    }
    let after = only(h);
    assert!((after.pitch_deg - 12.5).abs() < 1e-9, "{after:?}");
    assert!((after.roll_deg + 180.0).abs() < 1e-9, "{after:?}");
    undo(h);
    assert!((only(h).pitch_deg - 12.5).abs() < 1e-9, "one step each");
}
