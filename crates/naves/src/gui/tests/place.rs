// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Objects level: a catalog model is placed with a click, turned, scaled, moved, duplicated and deleted, drawn as
//! its footprint, and its properties name every widget.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use naves_core::edits::{By, Earthwork, HeightMode, ObjectEdits, PlacedModel};

use super::edit::wait_for_the_session;
use super::*;
use crate::gui::edit::hit::Target;
use crate::gui::edit::overlay::OverlayShape;
use crate::gui::edit::place::{ModelChange, model_properties};
use crate::gui::levels::{Level, roads};
use crate::gui::palette::ItemKind;
use crate::gui::shortcuts::ToolId;
use crate::gui::testing::{FakeHandle, FakeViewport};
use naves_render::{Hit, ObjectKey};

use crate::gui::viewport::{Footing, Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};
use crate::gui::worker::HeightmapState;

fn at(x: f64, y: f64) -> WorldPoint {
    WorldPoint { x, y }
}

/// A model of the catalogue, as the list offers it.
struct Model {
    /// Its id in the list (`model.<path>`).
    id: String,
    /// The name of its row.
    name: String,
    /// Its path, as the file stores it.
    path: String,
    /// Its length between the ports, in metres.
    size_m: f64,
}

/// The first bridge model of the catalogue: a long one, so that a drag has room.
fn bridge(h: &Harness<'_, NavesApp>) -> Model {
    let item = roads::items(h.state())
        .into_iter()
        .find(|i| i.group == "Bridges" && i.kind == ItemKind::Model)
        .expect("the catalogue of the fake tools has bridges");
    Model {
        path: item
            .id
            .strip_prefix("model.")
            .expect("a model item")
            .to_string(),
        id: item.id,
        name: item.name,
        size_m: item.size_m.expect("a bridge has a size"),
    }
}

/// The catalogue of the game's models must be read before a model can be listed or drawn.
fn wait_for_the_catalog(app: &mut NavesApp) {
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while app.catalog_job.is_some() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the catalog"
        );
        app.poll_background();
        std::thread::yield_now();
    }
    assert!(app.catalog.is_some(), "the models of the fake tools");
}

struct Setup {
    h: Harness<'static, NavesApp>,
    fake: FakeHandle,
    dir: PathBuf,
    _root: tempfile::TempDir,
}

fn setup() -> Setup {
    setup_at(1.0)
}

/// The same for a project whose map is `horizontal` map metres per real metre.
fn setup_at(horizontal: f64) -> Setup {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads_at(root.path(), horizontal);
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    wait_for_the_catalog(&mut app);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
    });
    step_until_settled(&mut h);
    handle.borrow_mut().focus = Some(ViewFocus {
        center: at(650.0, 550.0),
        span_m: 100.0,
    });
    h.run_steps(3);
    Setup {
        h,
        fake: handle,
        dir,
        _root: root,
    }
}

impl Setup {
    fn level(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    fn key_with(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.h.run_steps(3);
    }

    fn pick(&mut self, name: &str) {
        // hundreds of models: narrow the list so that the row is in view
        self.h.state_mut().palette.search = name.to_string();
        self.h.run_steps(2);
        self.h.get_by_label(name).click();
        self.h.run_steps(3);
        self.h.state_mut().palette.search.clear();
        self.h.run_steps(2);
    }

    fn send(&mut self, events: &[ViewEvent]) {
        self.fake.borrow_mut().queued.extend_from_slice(events);
        self.h.run_steps(3);
    }

    fn click(&mut self, x: f64, y: f64) {
        self.send(&[ViewEvent::Click {
            at: at(x, y),
            modifiers: Modifiers::NONE,
            on: Pointed::flat(at(x, y)),
        }]);
    }

    fn drag(&mut self, from: (f64, f64), to: (f64, f64)) {
        self.send(&[
            ViewEvent::Press {
                at: at(from.0, from.1),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(from.0, from.1)),
            },
            ViewEvent::Drag {
                at: at(to.0, to.1),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(to.0, to.1)),
            },
            ViewEvent::Release {
                at: at(to.0, to.1),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(to.0, to.1)),
            },
        ]);
    }

    /// Where the pointer is, so that the Place ghost is drawn.
    fn hover(&mut self, x: f64, y: f64) {
        self.send(&[ViewEvent::Hover {
            at: at(x, y),
            on: Pointed::flat(at(x, y)),
        }]);
    }

    fn saved(&self) -> ObjectEdits {
        ObjectEdits::load(&self.dir).unwrap()
    }

    fn models(&self) -> Vec<PlacedModel> {
        self.saved().models
    }

    fn frame(&self) -> naves_core::heightmap::MapGeo {
        self.h.state().edit.session().unwrap().source.frame.clone()
    }

    /// The map metres of a placed model.
    fn position(&self, model: &PlacedModel) -> (f64, f64) {
        self.frame().to_map(model.at.0, model.at.1).unwrap()
    }

    /// Places `model` at the map point `(x, y)` with the Objects level active.
    fn place(&mut self, model: &Model, x: f64, y: f64) {
        self.level(Key::Num7);
        self.pick(&model.name);
        self.click(x, y);
        assert_eq!(self.models().len(), 1, "one model placed");
        assert_eq!(self.models()[0].model, model.path);
    }
}

/// The yaw of the Place ghost, in radians, once the pointer is over the map.
fn ghost_yaw(h: &Harness<'_, NavesApp>) -> Option<f64> {
    h.state()
        .model_shapes()
        .into_iter()
        .find_map(|shape| match shape {
            OverlayShape::Footprint {
                ghost: true,
                yaw_rad,
                ..
            } => Some(yaw_rad),
            _ => None,
        })
}

/// Turns the wheel up (positive) or down with `modifiers` held.
fn wheel(s: &mut Setup, delta: f32, modifiers: Modifiers) {
    s.h.event(egui::Event::ModifiersChanged(modifiers));
    s.h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, delta),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers,
    });
    s.h.run_steps(3);
    s.h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    s.h.run_steps(2);
}

#[test]
fn objects_level_has_its_tools() {
    let mut s = setup();
    s.level(Key::Num7);
    assert_eq!(s.h.state().panel.active, Level::Objects);
    for label in ["Esc Select", "T Place", "R Rotate", "Shift+R Scale"] {
        assert!(s.h.query_by_label(label).is_some(), "{label}");
    }
    s.key(Key::F1);
    for label in ["Place", "Rotate", "Scale", "Shift+R"] {
        assert!(s.h.query_by_label(label).is_some(), "{label} in the sheet");
    }
}

#[test]
fn picking_a_model_switches_to_place() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.level(Key::Num7);
    s.pick(&model.name);
    assert_eq!(s.h.state().tool, ToolId::ADD);
    assert_eq!(s.h.state().item.as_deref(), Some(model.id.as_str()));
    // on Roads the model fits too: Place joins the rail and T stays Join
    s.level(Key::Num4);
    s.pick(&model.name);
    assert_eq!(
        s.h.state().tool,
        ToolId::ADD,
        "picking a model switches to Place"
    );
    assert!(
        s.h.query_by_label(" Place").is_some(),
        "the rail gains Place, which has no letter of its own on Roads"
    );
    s.key(Key::T);
    assert_eq!(s.h.state().tool, ToolId::JOIN, "T is Join on Roads");
}

#[test]
fn a_click_places_one_model() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.level(Key::Num7);
    s.pick(&model.name);
    s.h.state_mut().place_yaw = 37.0;
    s.click(700.0, 760.0);
    let saved = s.models();
    assert_eq!(saved.len(), 1);
    let placed = &saved[0];
    assert_eq!(placed.model, model.path);
    assert!((placed.yaw_deg - 37.0).abs() < 1e-9, "{}", placed.yaw_deg);
    assert!((placed.scale - 1.0).abs() < 1e-9);
    assert_eq!(placed.height, HeightMode::Ground);
    assert_eq!(placed.earthwork, None, "the default of its kind");
    let (x, y) = s.position(placed);
    assert!((x - 700.0).hypot(y - 760.0) < 0.01, "{x} {y}");
    // it stays in Place, so the next click puts another one down
    assert_eq!(s.h.state().tool, ToolId::ADD);
    // and one Ctrl+Z takes it away
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.models().len(), 0);
}

#[test]
fn alt_wheel_turns_the_ghost() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.level(Key::Num7);
    s.pick(&model.name);
    s.hover(660.0, 560.0);
    let yaw = ghost_yaw(&s.h).expect("the footprint of the model that would be placed");
    assert!(yaw.abs() < 1e-9, "north to begin with");
    wheel(&mut s, 10.0, Modifiers::ALT);
    let turned = ghost_yaw(&s.h).expect("the ghost is still there");
    assert!(
        (turned - 15f64.to_radians()).abs() < 1e-9,
        "fifteen degrees a turn: {turned}"
    );
    wheel(&mut s, 10.0, Modifiers::ALT.plus(Modifiers::SHIFT));
    let fine = ghost_yaw(&s.h).expect("the ghost is still there");
    assert!(
        (fine - 16f64.to_radians()).abs() < 1e-9,
        "Shift turns it by one degree: {fine}"
    );
    wheel(&mut s, -10.0, Modifiers::ALT);
    let back = ghost_yaw(&s.h).expect("the ghost is still there");
    assert!((back - 1f64.to_radians()).abs() < 1e-9, "{back}");
    // the model that is placed gets that turn
    s.click(700.0, 700.0);
    assert!((s.models()[0].yaw_deg - 1.0).abs() < 1e-9);
}

#[test]
fn rotate_drags_one_edit() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.place(&model, 700.0, 700.0);
    s.key(Key::R);
    assert_eq!(s.h.state().tool, ToolId::ROTATE);
    // a quarter turn around the origin: from east of it to north of it
    // the model faces north, so its length runs north of its origin: press a quarter of it along that
    let arm = model.size_m / 4.0;
    s.drag((700.0, 700.0 + arm), (700.0 + arm, 700.0));
    let placed = &s.models()[0];
    assert!((placed.yaw_deg - 90.0).abs() < 1e-9, "{}", placed.yaw_deg);
    let (x, y) = s.position(placed);
    assert!(
        (x - 700.0).hypot(y - 700.0) < 0.01,
        "the model did not move"
    );
    // one gesture, one step
    s.key_with(Modifiers::CTRL, Key::Z);
    assert!(s.models()[0].yaw_deg.abs() < 1e-9);
}

#[test]
fn scale_drags_one_edit_and_clamps() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.place(&model, 700.0, 700.0);
    s.key_with(Modifiers::SHIFT, Key::R);
    assert_eq!(s.h.state().tool, ToolId::SCALE);
    let arm = model.size_m / 4.0;
    // twice the distance from the origin: twice the size
    s.drag((700.0, 700.0 + arm), (700.0, 700.0 + 2.0 * arm));
    assert!(
        (s.models()[0].scale - 2.0).abs() < 1e-6,
        "{}",
        s.models()[0].scale
    );
    // far beyond the model's limits: stuck at the top of the range
    s.drag((700.0, 700.0 + arm), (700.0, 700.0 + 100.0 * arm));
    assert!((s.models()[0].scale - 10.0).abs() < 1e-9);
    // two drags, two steps
    s.key_with(Modifiers::CTRL, Key::Z);
    s.key_with(Modifiers::CTRL, Key::Z);
    assert!((s.models()[0].scale - 1.0).abs() < 1e-9);
}

#[test]
fn ctrl_g_duplicates() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.h.state_mut().place_yaw = 30.0;
    s.place(&model, 700.0, 700.0);
    s.key_with(Modifiers::CTRL, Key::G);
    let saved = s.models();
    assert_eq!(saved.len(), 2);
    let copy = &saved[1];
    assert_eq!(copy.model, model.path);
    assert!((copy.yaw_deg - 30.0).abs() < 1e-9);
    assert!((copy.scale - 1.0).abs() < 1e-9);
    // five map metres east of the original
    let (x, y) = s.position(copy);
    assert!((x - 705.0).abs() < 0.01, "{x}");
    assert!((y - 700.0).abs() < 0.01, "{y}");
    // the copy is selected, so the next key works on it
    assert_eq!(s.h.state().selected_model(), Some(copy.id));
    // one step
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.models().len(), 1);
}

#[test]
fn g_moves_a_placed_model() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.place(&model, 700.0, 700.0);
    s.key(Key::G);
    assert_eq!(s.h.state().tool, ToolId::MOVE);
    assert!(
        s.h.query_by_label("G Move").is_some(),
        "a selected model can be moved"
    );
    s.drag((700.0, 700.0), (710.0, 720.0));
    let (x, y) = s.position(&s.models()[0]);
    assert!((x - 710.0).hypot(y - 720.0) < 0.01, "{x} {y}");
    // one gesture, one step
    s.key_with(Modifiers::CTRL, Key::Z);
    let (x, y) = s.position(&s.models()[0]);
    assert!((x - 700.0).hypot(y - 700.0) < 0.01);
}

#[test]
fn every_gesture_keeps_pitch_and_roll() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.place(&model, 700.0, 700.0);
    // a pitch and a roll as a hand-written file or the server's tools give them
    let mut new = s.models()[0].clone();
    (new.pitch_deg, new.roll_deg) = (12.0, -34.0);
    s.h.state_mut()
        .edit_objects(|objects, _| {
            objects.models[0] = new.clone();
            Ok(())
        })
        .unwrap();
    s.h.run_steps(3);
    let arm = model.size_m / 4.0;
    s.key(Key::R);
    s.drag((700.0, 700.0 + arm), (700.0 + arm, 700.0));
    s.key_with(Modifiers::SHIFT, Key::R);
    s.drag((700.0 + arm, 700.0), (700.0 + 2.0 * arm, 700.0));
    s.key(Key::G);
    s.drag((700.0, 700.0), (710.0, 720.0));
    let id = s.models()[0].id;
    for change in [
        ModelChange::Height(HeightMode::Offset(1.0)),
        ModelChange::Earthwork(Earthwork::None),
    ] {
        s.h.state_mut().change_model(id, &change).unwrap();
        s.h.run_steps(3);
    }
    s.key_with(Modifiers::CTRL, Key::G);
    let saved = s.models();
    assert_eq!(saved.len(), 2);
    assert!((saved[0].yaw_deg - 90.0).abs() < 1e-9, "turned");
    assert!(saved[0].scale > 1.5, "scaled: {}", saved[0].scale);
    for model in saved {
        assert!((model.pitch_deg - 12.0).abs() < 1e-9, "{model:?}");
        assert!((model.roll_deg + 34.0).abs() < 1e-9, "{model:?}");
    }
}

#[test]
fn x_deletes_a_placed_model() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.place(&model, 700.0, 700.0);
    s.key(Key::X);
    assert_eq!(s.models().len(), 0);
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.models().len(), 1, "one step");
}

#[test]
fn a_placed_model_is_drawn_as_its_footprint() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.h.state_mut().place_yaw = 30.0;
    s.place(&model, 700.0, 700.0);
    let shapes = s.h.state().model_shapes();
    let (points, selected, yaw_rad, origin) = shapes
        .iter()
        .find_map(|shape| match shape {
            OverlayShape::Footprint {
                points,
                selected,
                yaw_rad,
                at,
                ghost: false,
            } => Some((points.clone(), *selected, *yaw_rad, *at)),
            _ => None,
        })
        .expect("the footprint of the placed model");
    assert_eq!(points.len(), 4, "the outline the item list draws");
    assert!(selected, "it is selected after it was placed");
    assert!((yaw_rad - 30f64.to_radians()).abs() < 1e-9);
    // the corners are the catalogue's outline, turned the way the build turns it
    let outline =
        s.h.state()
            .catalog
            .as_deref()
            .expect("the catalogue")
            .footprint(&model.path)
            .expect("its footprint");
    assert_eq!(outline.len(), points.len());
    let (sin, cos) = 30f64.to_radians().sin_cos();
    for (&(x, y), corner) in outline.iter().zip(&points) {
        let east = origin.x + x * sin + y * cos;
        let north = origin.y + x * cos - y * sin;
        assert!(
            (corner.x - east).hypot(corner.y - north) < 1e-6,
            "{corner:?} {east} {north}"
        );
    }
    // a handle at its origin, and the heading it faces
    assert!(
        shapes.iter().any(|shape| matches!(
            shape,
            OverlayShape::Handle(p) if (p.x - origin.x).hypot(p.y - origin.y) < 1e-9
        )),
        "one handle at the origin"
    );
}

#[test]
fn a_click_further_along_a_model_hits_it_at_a_half_scale() {
    let mut s = setup_at(0.5);
    let model = bridge(&s.h);
    s.place(&model, 650.0, 550.0);
    s.key(Key::Escape);
    assert_eq!(s.h.state().tool, ToolId::SELECT);
    // the model keeps the size the game gives it, also on a map of half the real extent: three quarters of the way
    // along it from its origin is on it
    let along = 0.75 * model.size_m / 2.0;
    s.click(650.0, 550.0 + along);
    let picked =
        s.h.state()
            .selection
            .clone()
            .expect("the click is on the model");
    assert_eq!(picked.target, Some(Target::Model(s.models()[0].id)));
    // and it is drawn at that size, not at half of it
    let points =
        s.h.state()
            .model_shapes()
            .into_iter()
            .find_map(|shape| match shape {
                OverlayShape::Footprint {
                    ghost: false,
                    points,
                    ..
                } => Some(points),
                _ => None,
            })
            .expect("the footprint of the placed model");
    let yaw_deg = s.models()[0].yaw_deg;
    let (sin, cos) = yaw_deg.to_radians().sin_cos();
    let reach = points
        .iter()
        .map(|p| ((p.x - 650.0) * sin + (p.y - 550.0) * cos).abs())
        .fold(0.0_f64, f64::max);
    assert!(
        (reach - model.size_m / 2.0).abs() < 0.5,
        "the outline reaches {reach:.1} m along the model, not the {:.1} m of its game size",
        model.size_m / 2.0
    );
}

#[test]
fn the_model_properties_have_names() {
    let model = PlacedModel {
        id: 3,
        model: "dz\\gear\\bridges\\naves_bridge.p3d".to_string(),
        at: (47.55, 12.97),
        yaw_deg: 30.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        scale: 1.0,
        height: HeightMode::Ground,
        earthwork: None,
        by: By::User,
    };
    let mut h = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
        |ui, model: &mut PlacedModel| {
            if let Some(change) = model_properties(ui, model, "naves_bridge", true, true, false) {
                match change {
                    ModelChange::Yaw(v) => model.yaw_deg = v,
                    ModelChange::Pitch(v) => model.pitch_deg = v,
                    ModelChange::Roll(v) => model.roll_deg = v,
                    ModelChange::Scale(v) => model.scale = v,
                    ModelChange::Height(height) => model.height = height,
                    ModelChange::Earthwork(earthwork) => model.earthwork = Some(earthwork),
                    ModelChange::Delete => {}
                }
            }
        },
        model,
    );
    h.run_steps(3);
    for name in [
        "Yaw",
        "Scale",
        "Height",
        "Shape the ground to fit",
        "Delete",
    ] {
        assert_eq!(
            h.query_all_by_label(name).count(),
            1,
            "{name} names exactly one widget"
        );
    }
    for name in ["Pitch", "Roll"] {
        assert!(h.query_by_label(name).is_none(), "a bridge has no {name}");
    }
    assert!(h.query_by_label("naves_bridge").is_some(), "its name");
    assert!(
        h.query_by_label("dz\\gear\\bridges\\naves_bridge.p3d")
            .is_some(),
        "its path"
    );
    // above the ground: the choice, and then a row with the metres
    h.get_by_label("Height").click();
    h.run_steps(3);
    assert_eq!(
        h.query_all_by_label("On the ground").count(),
        1,
        "the choice as it is"
    );
    h.get_by_label("Above the ground").click();
    h.run_steps(3);
    assert_eq!(h.state().height, HeightMode::Offset(0.0));
    assert_eq!(
        h.query_all_by_label("Above the ground by").count(),
        1,
        "the row with the metres"
    );
    // a road piece has the ground shaped to it until it is switched off
    h.get_by_label("Shape the ground to fit").click();
    h.run_steps(3);
    assert_eq!(h.state().earthwork, Some(Earthwork::None));
    h.get_by_label("Shape the ground to fit").click();
    h.run_steps(3);
    assert_eq!(h.state().earthwork, Some(Earthwork::Fit));
    assert!(
        h.query_by_role_and_label(Role::Button, "Delete").is_some(),
        "the Delete button"
    );
}

#[test]
fn a_model_without_an_outline_cannot_be_shaped_to() {
    let mut model = PlacedModel {
        id: 3,
        model: "dz\\structures\\residential\\house.p3d".to_string(),
        at: (47.55, 12.97),
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        scale: 1.0,
        height: HeightMode::Ground,
        earthwork: None,
        by: By::User,
    };
    let why = "Only road, rail and bridge parts have the ground shaped to them.";
    // the switch is off and cannot be used; one that the file has on can be switched off
    for (earthwork, usable) in [(None, false), (Some(Earthwork::Fit), true)] {
        model.earthwork = earthwork;
        let mut h = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
            |ui, model: &mut PlacedModel| {
                let _ = model_properties(ui, model, "house", false, false, true);
            },
            model.clone(),
        );
        h.run_steps(3);
        let switch = h.get_by_label("Shape the ground to fit");
        assert_eq!(
            !switch.accesskit_node().is_disabled(),
            usable,
            "{earthwork:?}"
        );
        assert!(h.query_by_label(why).is_some());
    }
}

/// What a view reports when the pointer is on the object `key` in front of the ground point `at`.
fn on_object(at: WorldPoint, key: ObjectKey) -> Pointed {
    Pointed {
        at,
        z: Some(3.0),
        hit: Hit::Object(key),
        footing: Footing::Here,
        has_ground: true,
    }
}

impl Setup {
    /// A click at the ground point `(x, y)` with the placed model `id` in front of it.
    fn click_through(&mut self, x: f64, y: f64, id: u64, modifiers: Modifiers) {
        self.send(&[ViewEvent::Click {
            at: at(x, y),
            modifiers,
            on: on_object(at(x, y), ObjectKey::Placed(id)),
        }]);
    }

    fn selected(&self) -> Option<Target> {
        self.h.state().selection.as_ref()?.target.clone()
    }

    /// Places a bridge at (700, 550) and goes back to Select with nothing selected; returns its id.
    fn one_model(&mut self) -> u64 {
        let model = bridge(&self.h);
        self.place(&model, 700.0, 550.0);
        self.h.state_mut().tool = ToolId::SELECT;
        self.h.state_mut().selection = None;
        self.models()[0].id
    }
}

#[test]
fn a_click_on_an_object_selects_it_whatever_is_behind_it() {
    let mut s = setup();
    let id = s.one_model();
    // the ground behind it is far from the model
    s.click_through(400.0, 800.0, id, Modifiers::NONE);
    assert_eq!(s.selected(), Some(Target::Model(id)));
    // an object that is not there any more: the click works with the ground point
    s.click_through(400.0, 800.0, id + 100, Modifiers::NONE);
    assert_eq!(s.selected(), None);
}

#[test]
fn another_level_selects_an_object_only_with_alt() {
    let mut s = setup();
    let id = s.one_model();
    s.level(Key::Num4);
    s.click_through(400.0, 800.0, id, Modifiers::NONE);
    assert_ne!(s.selected(), Some(Target::Model(id)));
    s.click_through(400.0, 800.0, id, Modifiers::ALT);
    assert_eq!(s.selected(), Some(Target::Model(id)));
    assert_eq!(s.h.state().panel.active, Level::Objects);
}

#[test]
fn the_terrain_level_picks_an_object_only_with_alt() {
    let mut s = setup();
    let id = s.one_model();
    s.level(Key::Num1);
    assert_eq!(s.h.state().panel.active, Level::Terrain);
    s.click_through(400.0, 800.0, id, Modifiers::NONE);
    assert_ne!(s.selected(), Some(Target::Model(id)));
    assert_eq!(s.h.state().panel.active, Level::Terrain);
    s.click_through(400.0, 800.0, id, Modifiers::ALT);
    assert_eq!(s.selected(), Some(Target::Model(id)));
    assert_eq!(s.h.state().panel.active, Level::Objects);
}

#[test]
fn move_takes_the_model_the_pointer_is_on() {
    let mut s = setup();
    let id = s.one_model();
    s.click_through(400.0, 800.0, id, Modifiers::NONE);
    s.h.state_mut().tool = ToolId::MOVE;
    let before = s.position(&s.models()[0]);
    let none = Modifiers::NONE;
    // the press is on the model's box, its ground point far off the footprint
    s.send(&[
        ViewEvent::Press {
            at: at(400.0, 800.0),
            modifiers: none,
            on: on_object(at(400.0, 800.0), ObjectKey::Placed(id)),
        },
        ViewEvent::Release {
            at: at(410.0, 820.0),
            modifiers: none,
            on: Pointed::flat(at(410.0, 820.0)),
        },
    ]);
    let after = s.position(&s.models()[0]);
    assert!(
        (after.0 - before.0 - 10.0).abs() < 0.05 && (after.1 - before.1 - 20.0).abs() < 0.05,
        "{before:?} {after:?}"
    );
}

impl Setup {
    /// A drag from `from` to `to` whose press is on the box of the model `id`.
    fn drag_on(&mut self, id: u64, from: WorldPoint, to: WorldPoint) {
        let none = Modifiers::NONE;
        self.send(&[
            ViewEvent::Press {
                at: from,
                modifiers: none,
                on: on_object(from, ObjectKey::Placed(id)),
            },
            ViewEvent::Release {
                at: to,
                modifiers: none,
                on: Pointed::flat(to),
            },
        ]);
    }
}

#[test]
fn rotate_and_scale_take_the_model_the_pointer_is_on() {
    let mut s = setup();
    let id = s.one_model();
    s.click_through(400.0, 800.0, id, Modifiers::NONE);
    let (x, y) = s.position(&s.models()[0]);
    // far off the footprint: a quarter turn about the model, then twice as far from it
    s.h.state_mut().tool = ToolId::ROTATE;
    s.drag_on(id, at(x + 100.0, y), at(x, y - 100.0));
    let yaw = s.models()[0].yaw_deg;
    assert!((yaw - 90.0).abs() < 0.01, "{yaw}");
    s.h.state_mut().tool = ToolId::SCALE;
    s.drag_on(id, at(x + 100.0, y), at(x + 200.0, y));
    let scale = s.models()[0].scale;
    assert!((scale - 2.0).abs() < 0.01, "{scale}");
}

#[test]
fn what_is_pointed_at_says_where_a_click_puts_the_model() {
    let mut s = setup();
    let model = bridge(&s.h);
    s.level(Key::Num7);
    s.pick(&model.name);
    let (ground_behind, on_it) = (at(700.0, 700.0), at(705.0, 703.0));
    let click = |s: &mut Setup, footing, z: f64| {
        s.send(&[ViewEvent::Click {
            at: ground_behind,
            modifiers: Modifiers::NONE,
            on: Pointed {
                at: on_it,
                z: Some(z),
                hit: Hit::Object(ObjectKey::Placed(u64::MAX - 1)),
                footing,
                // a top is one against the sky, too
                has_ground: matches!(footing, Footing::Here | Footing::Behind),
            },
        }]);
    };
    // on a top, 3 m over the ground under it; on a road; on the ground behind a wall; a top no higher than the ground
    click(&mut s, Footing::Top(10.0), 13.0);
    click(&mut s, Footing::Here, 10.2);
    click(&mut s, Footing::Behind, 13.0);
    click(&mut s, Footing::Top(10.0), 10.03);
    let scale = s.h.state().form.project.scale.height;
    let placed = s.models();
    let stands: Vec<_> = placed
        .iter()
        .map(|m| (s.position(m).0.round(), m.height))
        .collect();
    assert_eq!(
        stands,
        [
            (
                705.0,
                HeightMode::Offset((3.0 / scale * 1000.0).round() / 1000.0)
            ),
            (705.0, HeightMode::Ground),
            (700.0, HeightMode::Ground),
            (705.0, HeightMode::Ground),
        ]
    );
    // nowhere, too high for the file, and no height scale: nothing is placed, and it says why
    for (footing, z, height_scale, why) in [
        (Footing::Nowhere, 13.0, scale, "no ground"),
        (Footing::Top(10.0), 510.0, scale, "100 m"),
        (Footing::Top(10.0), 13.0, 0.0, "height scale"),
    ] {
        s.h.state_mut().form.project.scale.height = height_scale;
        click(&mut s, footing, z);
        assert_eq!(s.models().len(), 4, "{why}");
        let notice = s.h.state().notice.expect("it says why");
        assert!(notice.contains(why), "{notice}");
    }
}
