// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Earthwork shapes on the map: their outline, selecting, the properties, Delete, moving a vertex, and the way's
//! "Shape the ground to fit" switch.

use egui::{Key, Modifiers};
use naves_core::edits::{
    Attached, By, ElementId, Height, NewShape, ShapeKind, Stage, TerrainEdits,
};

use super::edit::wait_for_the_session;
use super::*;
use crate::gui::edit::EditState;
use crate::gui::edit::fixture::session as fixture_session;
use crate::gui::edit::hit::Target;
use crate::gui::edit::overlay::OverlayShape;
use crate::gui::edit::properties::{ShapeChange, ShapeGround, WayChange, shape_properties};
use crate::gui::levels::Level;
use crate::gui::shortcuts::ToolId;
use crate::gui::testing::{FakeHandle, FakeViewport};
use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};
use crate::gui::worker::HeightmapState;

fn at(x: f64, y: f64) -> WorldPoint {
    WorldPoint { x, y }
}

/// A road along y = 500 from x = 500 to 600.
const ROAD: &[(f64, f64)] = &[(500.0, 500.0), (600.0, 500.0)];
/// A pad that the road crosses.
const PAD: [(f64, f64); 4] = [
    (540.0, 470.0),
    (580.0, 470.0),
    (580.0, 530.0),
    (540.0, 530.0),
];

struct Setup {
    h: Harness<'static, NavesApp>,
    fake: FakeHandle,
    dir: PathBuf,
    _root: tempfile::TempDir,
}

fn setup() -> Setup {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    app.edit = EditState::Ready(Box::new(fixture_session(&[(7, ROAD)])));
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
    });
    step_until_settled(&mut h);
    handle.borrow_mut().focus = Some(ViewFocus {
        center: at(560.0, 500.0),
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
    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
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
        let modifiers = Modifiers::NONE;
        self.send(&[
            ViewEvent::Press {
                at: at(from.0, from.1),
                modifiers,
                on: Pointed::flat(at(from.0, from.1)),
            },
            ViewEvent::Drag {
                at: at(to.0, to.1),
                modifiers,
                on: Pointed::flat(at(to.0, to.1)),
            },
            ViewEvent::Release {
                at: at(to.0, to.1),
                modifiers,
                on: Pointed::flat(at(to.0, to.1)),
            },
        ]);
    }

    fn saved(&self) -> TerrainEdits {
        TerrainEdits::load(&self.dir).unwrap()
    }

    fn app(&self) -> &NavesApp {
        self.h.state()
    }

    fn new_shape(&self, ring: &[(f64, f64)], stage: Stage, attached: Option<Attached>) -> NewShape {
        let frame = &self.app().edit.session().unwrap().source.frame;
        NewShape {
            kind: ShapeKind::Pad,
            ring: ring
                .iter()
                .map(|&(x, y)| frame.to_geo(x, y).unwrap())
                .collect(),
            line: Vec::new(),
            width_m: None,
            target: Some(Height::Offset(0.0)),
            from: None,
            to: None,
            height_m: None,
            blend_m: 10.0,
            stage,
            attached,
            by: By::User,
        }
    }

    fn add(&mut self, new: NewShape) -> u64 {
        let mut id = 0;
        self.h
            .state_mut()
            .edit_terrain(|edits, _| {
                id = edits.add_shape(new)?;
                Ok(())
            })
            .unwrap();
        self.h.run_steps(3);
        id
    }

    fn pad(&mut self) -> u64 {
        let new = self.new_shape(&PAD, Stage::Ground, None);
        self.add(new)
    }

    fn level(&mut self, key: Key) {
        self.key(key);
    }

    fn selected(&self) -> Option<Target> {
        self.app().selection.as_ref().and_then(|s| s.target.clone())
    }

    fn ring_ring(&self, edge: usize) -> (f64, f64) {
        let shape = &self.saved().shapes[0];
        let frame = &self.app().edit.session().unwrap().source.frame;
        let (lat, lon) = shape.ring[edge];
        frame.to_map(lat, lon).unwrap()
    }
}

#[test]
fn a_pad_is_drawn_as_its_outline_and_band() {
    let mut s = setup();
    s.level(Key::Num1);
    let new = s.new_shape(&PAD, Stage::Ground, None);
    s.add(new);
    let finish = [
        (600.0, 470.0),
        (620.0, 470.0),
        (620.0, 490.0),
        (600.0, 490.0),
    ];
    let new = s.new_shape(&finish, Stage::Finish, None);
    s.add(new);
    let shapes = s.app().overlay_shapes();
    let rings: Vec<bool> = shapes
        .iter()
        .filter_map(|shape| match shape {
            OverlayShape::Ring { dashed, closed, .. } => {
                assert!(*closed);
                Some(*dashed)
            }
            _ => None,
        })
        .collect();
    assert_eq!(rings, vec![false, true], "ground solid, finish dashed");
    let bands = shapes
        .iter()
        .filter(|shape| matches!(shape, OverlayShape::Band { .. }))
        .count();
    assert_eq!(bands, 2);
    // no handles until it is selected
    assert!(
        !shapes
            .iter()
            .any(|shape| matches!(shape, OverlayShape::Handle(_)))
    );
    s.click(560.0, 500.0);
    let handles = s
        .app()
        .overlay_shapes()
        .iter()
        .filter(|shape| matches!(shape, OverlayShape::Handle(_)))
        .count();
    assert_eq!(handles, 4, "the selected shape shows its corners");
}

#[test]
fn a_click_inside_a_pad_selects_it_on_terrain() {
    let mut s = setup();
    s.level(Key::Num1);
    let id = s.pad();
    s.click(560.0, 480.0);
    assert_eq!(s.selected(), Some(Target::Shape(id)));
    assert_eq!(s.app().selection.as_ref().unwrap().level, Level::Terrain);
    // outside: the terrain point
    s.click(700.0, 700.0);
    assert_eq!(s.selected(), None);
    assert_eq!(s.app().selection.as_ref().unwrap().title, "Terrain");
}

#[test]
fn on_other_levels_only_the_outline_picks() {
    let mut s = setup();
    s.level(Key::Num0);
    let id = s.pad();
    s.click(560.0, 480.0);
    assert!(s.app().selection.is_none(), "inside is not the outline");
    s.click(560.5, 470.0);
    assert_eq!(s.selected(), Some(Target::Shape(id)));
}

#[test]
fn on_roads_a_road_wins_over_a_shape_it_crosses() {
    let mut s = setup();
    s.level(Key::Num4);
    let id = s.pad();
    s.click(560.0, 500.0);
    assert_eq!(s.selected(), Some(Target::Way(7)));
    // off the road, on the shape's outline
    s.click(540.0, 490.0);
    assert_eq!(s.selected(), Some(Target::Shape(id)));
}

#[test]
fn the_properties_change_one_thing_per_edit() {
    let mut s = setup();
    s.level(Key::Num1);
    let id = s.pad();
    s.click(560.0, 480.0);
    let app = s.h.state_mut();
    app.change_shape(id, &ShapeChange::Target(Height::Offset(2.5)))
        .unwrap();
    app.change_shape(id, &ShapeChange::Stage(Stage::Finish))
        .unwrap();
    let saved = s.saved();
    assert_eq!(saved.shapes[0].target, Some(Height::Offset(2.5)));
    assert_eq!(saved.shapes[0].stage, Stage::Finish);
    s.h.state_mut().undo();
    let saved = s.saved();
    assert_eq!(saved.shapes[0].target, Some(Height::Offset(2.5)));
    assert_eq!(saved.shapes[0].stage, Stage::Ground);
    s.h.state_mut().undo();
    assert_eq!(s.saved().shapes[0].target, Some(Height::Offset(0.0)));
    // a change that changes nothing is no step
    s.h.state_mut()
        .change_shape(id, &ShapeChange::Stage(Stage::Ground))
        .unwrap();
    s.h.state_mut().undo();
    assert!(
        s.saved().shapes.is_empty(),
        "the next step back is the shape itself"
    );
}

#[test]
fn the_properties_say_what_a_shape_serves() {
    let mut s = setup();
    s.level(Key::Num1);
    let attached = s.new_shape(&PAD, Stage::Ground, Some(Attached::Way(ElementId::User(3))));
    s.add(attached);
    s.click(560.0, 480.0);
    assert!(s.h.query_by_label("Shapes the ground for way u3").is_some());
    let free = [
        (600.0, 600.0),
        (620.0, 600.0),
        (620.0, 620.0),
        (600.0, 620.0),
    ];
    let new = s.new_shape(&free, Stage::Ground, None);
    s.add(new);
    s.click(610.0, 610.0);
    assert!(s.h.query_by_label("Earthwork only").is_some());
    assert!(s.h.query_by_label("Shapes the ground for way u3").is_none());
}

#[test]
fn x_deletes_the_selected_shape() {
    let mut s = setup();
    s.level(Key::Num1);
    s.pad();
    s.click(560.0, 480.0);
    s.key(Key::X);
    assert_eq!(s.saved().shapes.len(), 0);
    assert!(s.app().selection.is_none());
    s.h.state_mut().undo();
    assert_eq!(s.saved().shapes.len(), 1);
}

#[test]
fn g_moves_one_vertex() {
    let mut s = setup();
    s.level(Key::Num1);
    let id = s.pad();
    s.click(560.0, 480.0);
    s.key(Key::G);
    assert_eq!(s.app().tool, ToolId::MOVE);
    s.drag((580.0, 470.0), (590.0, 465.0));
    let saved = s.saved();
    assert_eq!(saved.shapes.len(), 1);
    assert_eq!(saved.shapes[0].id, id);
    let (x, y) = s.ring_ring(1);
    assert!((x - 590.0).hypot(y - 465.0) < 0.01, "{x} {y}");
    let (x, y) = s.ring_ring(0);
    assert!((x - 540.0).hypot(y - 470.0) < 0.01, "{x} {y}");
    // one gesture, one undo step
    s.h.state_mut().undo();
    let (x, y) = s.ring_ring(1);
    assert!((x - 580.0).hypot(y - 470.0) < 0.01);
    // a press away from every corner moves nothing
    s.h.state_mut().redo();
    s.drag((560.0, 500.0), (570.0, 505.0));
    let (x, y) = s.ring_ring(1);
    assert!((x - 590.0).hypot(y - 465.0) < 0.01);
}

#[test]
fn shape_the_ground_to_fit_switches_earthwork_off() {
    let mut s = setup();
    s.level(Key::Num4);
    s.click(550.0, 500.0);
    assert_eq!(s.selected(), Some(Target::Way(7)));
    let tags = |s: &Setup| s.app().edit.session().unwrap().way(7).unwrap().tags.clone();
    assert!(!tags(&s).contains_key("naves:earthwork"));
    // the properties are under the stack, below the fold of the test's window
    s.h.get_by_label("Shape the ground to fit").scroll_to_me();
    s.h.run_steps(3);
    s.h.get_by_label("Shape the ground to fit").click();
    s.h.run_steps(3);
    assert_eq!(
        tags(&s).get("naves:earthwork").map(String::as_str),
        Some("no")
    );
    s.h.get_by_label("Shape the ground to fit").click();
    s.h.run_steps(3);
    assert!(!tags(&s).contains_key("naves:earthwork"));
    s.h.state_mut()
        .change_way(7, &WayChange::Earthwork(false))
        .unwrap();
    assert_eq!(
        tags(&s).get("naves:earthwork").map(String::as_str),
        Some("no")
    );
}

#[test]
fn every_shape_property_has_a_name() {
    let mut s = setup();
    let id = s.pad();
    let shape = s.saved().shapes.into_iter().find(|x| x.id == id).unwrap();
    let mut h = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
        |ui, shape: &mut naves_core::edits::Shape| {
            shape_properties(ui, shape, Some("u3".to_string()), ShapeGround::default());
        },
        shape,
    );
    h.run_steps(3);
    for name in [
        "Height",
        "Measured from",
        "Soft edge",
        "Ground",
        "Finish",
        "Delete shape",
    ] {
        assert_eq!(
            h.query_all_by_label(name).count(),
            1,
            "{name} names exactly one widget"
        );
    }
}

#[test]
fn one_drag_of_a_shape_number_is_one_change() {
    use egui::accesskit::Role;

    let mut s = setup();
    let id = s.pad();
    let shape = s.saved().shapes.into_iter().find(|x| x.id == id).unwrap();
    let state = (shape, Vec::<ShapeChange>::new());
    let mut h = Harness::builder()
        .with_size((320.0, 600.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, (shape, changes): &mut (naves_core::edits::Shape, Vec<ShapeChange>)| {
                if let Some(change) = shape_properties(ui, shape, None, ShapeGround::default()) {
                    changes.push(change);
                }
            },
            state,
        );
    h.run_steps(3);
    let start = h
        .get_all_by_role(Role::SpinButton)
        .next()
        .unwrap()
        .rect()
        .center();
    h.hover_at(start);
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(1);
    for dx in [10.0, 20.0, 40.0, 60.0] {
        h.hover_at(start + egui::vec2(dx, 0.0));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton {
        pos: start + egui::vec2(60.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    let changes = &h.state().1;
    assert!(
        matches!(changes.as_slice(), [ShapeChange::Target(Height::Offset(v))] if *v > 0.0),
        "{changes:?}"
    );
}

/// The DEM height in real metres at the centroid of the pad.
fn pad_ground(s: &Setup) -> f64 {
    let app = s.app();
    let at = naves_core::edits::height_reference(
        ShapeKind::Pad,
        naves_core::edits::HeightSlot::Target,
        &PAD,
    )
    .unwrap();
    let HeightmapState::Ready(data) = &app.heightmap else {
        panic!("no data");
    };
    f64::from(data.dem.sample(at.0, at.1).height) / app.form.project.scale.height
}

#[test]
fn switching_how_a_height_is_measured_keeps_the_height() {
    let mut s = setup();
    s.level(Key::Num1);
    let id = s.pad();
    s.click(560.0, 480.0);
    s.h.state_mut()
        .change_shape(id, &ShapeChange::Target(Height::Offset(2.0)))
        .unwrap();
    s.h.run_steps(3);
    let ground = pad_ground(&s);
    assert!(ground.abs() > 1.0, "the fixture ground is not at sea level");
    let pick = |s: &mut Setup, to: &str| {
        s.h.get_by_label("Measured from").click();
        s.h.run_steps(3);
        s.h.get_by_label(to).click();
        s.h.run_steps(3);
    };
    pick(&mut s, "Height above sea level");
    let Some(Height::Level(v)) = s.saved().shapes[0].target else {
        panic!("{:?}", s.saved().shapes[0].target);
    };
    assert!((v - (ground + 2.0)).abs() < 1e-6, "{v} {ground}");
    pick(&mut s, "Height above the ground here");
    let Some(Height::Offset(v)) = s.saved().shapes[0].target else {
        panic!("{:?}", s.saved().shapes[0].target);
    };
    assert!((v - 2.0).abs() < 1e-6, "{v}");
    // one undo step each
    s.h.state_mut().undo();
    assert!(matches!(s.saved().shapes[0].target, Some(Height::Level(_))));
    s.h.state_mut().undo();
    assert_eq!(s.saved().shapes[0].target, Some(Height::Offset(2.0)));
}
