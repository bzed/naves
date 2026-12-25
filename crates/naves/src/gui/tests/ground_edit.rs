// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ground brushes of the Ground level: Paint and Edge, their class selector, the stroke they save to
//! `edits/ground.toml`, the undo step, and the edits another program left in that file. Also the Area tool, the
//! properties of a selected area and the outline of every edit on the Ground level's map.

use egui::{Key, Modifiers};
use naves_core::edits::{
    By, ClassSet, EdgeSet, GroundArea, GroundEdits, NewGroundArea, NewGroundStroke,
};
use naves_core::prefs::{Preferences, default_path};
use naves_core::surface::SurfaceClass;

use super::edit::wait_for_the_session;
use super::*;
use crate::gui::agent_chat::Files;
use crate::gui::edit::ground::AUTO_CLASS;
use crate::gui::edit::hit::Target;
use crate::gui::edit::overlay::{Dash, OverlayShape};
use crate::gui::edit::properties::{GroundAreaChange, ground_area_properties};
use crate::gui::levels::Level;
use crate::gui::shortcuts::{Action, ToolId, action_exists};
use crate::gui::testing::{FakeHandle, FakeViewport};
use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};
use crate::gui::worker::HeightmapState;

fn at(x: f64, y: f64) -> WorldPoint {
    WorldPoint { x, y }
}

struct Setup {
    h: Harness<'static, NavesApp>,
    fake: FakeHandle,
    dir: PathBuf,
    settings: PathBuf,
    _root: tempfile::TempDir,
}

impl Setup {
    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(3);
    }

    fn key_with(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.h.run_steps(3);
    }

    fn send(&mut self, events: &[ViewEvent]) {
        self.fake.borrow_mut().queued.extend_from_slice(events);
        self.h.run_steps(3);
    }

    fn drag(&mut self, from: (f64, f64), to: (f64, f64), modifiers: Modifiers) {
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

    fn saved(&self) -> GroundEdits {
        GroundEdits::load(&self.dir).unwrap()
    }

    fn prefs(&self) -> Preferences {
        Preferences::load(&self.settings).unwrap()
    }

    fn app(&self) -> &NavesApp {
        self.h.state()
    }

    /// The scale that turns the brush's real metres into map metres.
    fn scale(&self) -> f64 {
        self.app().form.project.scale.horizontal
    }

    fn circles(&self) -> Vec<(WorldPoint, f64, Dash)> {
        self.app()
            .overlay_shapes()
            .into_iter()
            .filter_map(|s| match s {
                OverlayShape::Circle {
                    at, radius_m, dash, ..
                } => Some((at, radius_m, dash)),
                _ => None,
            })
            .collect()
    }

    /// Runs the GUI until no job decides the ground any more and none is waiting to.
    fn settle(&mut self) {
        step_until(&mut self.h, |h| {
            h.state().job.is_none()
                && h.state().after_job == crate::gui::AfterJob::Nothing
                && matches!(h.state().heightmap, HeightmapState::Ready(_))
        });
    }

    /// The class the map shows at a point.
    fn class_at(&self, x: f64, y: f64) -> SurfaceClass {
        match &self.app().heightmap {
            HeightmapState::Ready(data) => data.surfaces.at(x, y),
            _ => panic!("the map is not read"),
        }
    }

    /// A tarmac stroke along `points` (map metres), as the brush would save it.
    fn tarmac(&self, points: &[(f64, f64)]) -> NewGroundStroke {
        let frame = &self.app().edit.session().unwrap().source.frame;
        NewGroundStroke {
            points: points
                .iter()
                .map(|&(x, y)| frame.to_geo(x, y).unwrap())
                .collect(),
            radius_m: 6.0,
            class: Some(ClassSet::Class(SurfaceClass::Tarmac)),
            edge_m: None,
            by: By::User,
        }
    }

    fn lines(&self) -> usize {
        self.app()
            .overlay_shapes()
            .into_iter()
            .filter(|s| matches!(s, OverlayShape::Line { .. }))
            .count()
    }

    /// Back to Select, as Esc does: the click picks what is on the ground again.
    fn select(&mut self) {
        self.key(Key::Escape);
        assert_eq!(self.app().tool, ToolId::SELECT);
    }

    /// A click on the map, which picks on the Ground level.
    fn click(&mut self, x: f64, y: f64) {
        self.send(&[ViewEvent::Click {
            at: at(x, y),
            modifiers: Modifiers::NONE,
            on: Pointed::flat(at(x, y)),
        }]);
    }

    fn selected(&self) -> Option<Target> {
        self.app().selection.as_ref().and_then(|s| s.target.clone())
    }

    /// A tarmac area over `ring` (map metres), as another program would leave it in the file.
    fn new_area(&self, ring: &[(f64, f64)]) -> NewGroundArea {
        let frame = &self.app().edit.session().unwrap().source.frame;
        NewGroundArea {
            ring: ring
                .iter()
                .map(|&(x, y)| frame.to_geo(x, y).unwrap())
                .collect(),
            class: Some(ClassSet::Class(SurfaceClass::Tarmac)),
            edge_m: None,
            by: By::User,
        }
    }

    fn add_area(&mut self, ring: &[(f64, f64)]) -> u64 {
        let new = self.new_area(ring);
        let mut id = 0;
        self.h
            .state_mut()
            .edit_ground(|edits, _| {
                id = edits.add_area(new)?;
                Ok(())
            })
            .unwrap();
        self.h.run_steps(3);
        id
    }

    /// The rings of the overlay as `(closed, selected)`.
    fn rings(&self) -> Vec<(bool, bool)> {
        self.app()
            .overlay_shapes()
            .into_iter()
            .filter_map(|s| match s {
                OverlayShape::Ring {
                    closed, selected, ..
                } => Some((closed, selected)),
                _ => None,
            })
            .collect()
    }
}

/// The Ground level with the session and the map read, and the brush keys ready.
fn setup() -> Setup {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let settings = default_path(&root.path().join("config/naves"));
    let mut app = app(root.path(), &dir).with_preferences(settings.clone());
    wait_for_the_session(&mut app);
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
    let mut s = Setup {
        h,
        fake: handle,
        dir,
        settings,
        _root: root,
    };
    s.key(Key::Num2);
    s
}

/// A ground stroke as another program would leave it in the file.
fn a_stroke() -> GroundEdits {
    let mut edits = GroundEdits::default();
    edits
        .add_stroke(NewGroundStroke {
            points: vec![(47.5499, 12.9748)],
            radius_m: 4.0,
            class: Some(ClassSet::Class(SurfaceClass::Tarmac)),
            edge_m: None,
            by: By::User,
        })
        .unwrap();
    edits
}

#[test]
fn drag_adds_one_stroke_and_one_undo_step() {
    let mut s = setup();
    assert_eq!(s.app().panel.active, Level::Ground);
    s.key(Key::B);
    assert_eq!(s.app().tool, ToolId::BRUSH);
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::NONE);
    let saved = s.saved();
    assert_eq!(saved.strokes.len(), 1);
    let stroke = &saved.strokes[0];
    assert_eq!(stroke.class, Some(ClassSet::Class(SurfaceClass::Grass)));
    assert_eq!(
        stroke.edge_m, None,
        "the paint brush leaves the edge as it is"
    );
    assert!((stroke.radius_m - 4.0).abs() < 1e-9);
    assert!(stroke.points.len() >= 4, "{}", stroke.points.len());
    // the points are along the drag, one every quarter of the radius at most
    let frame = s.app().edit.session().unwrap().source.frame.clone();
    let xs: Vec<(f64, f64)> = stroke
        .points
        .iter()
        .map(|&(lat, lon)| frame.to_map(lat, lon).unwrap())
        .collect();
    assert!((xs[0].0 - 600.0).abs() < 0.01 && (xs[xs.len() - 1].0 - 620.0).abs() < 0.01);
    let spacing = 4.0 * s.scale() / 4.0;
    for w in xs.windows(2) {
        assert!((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) <= spacing + 0.01);
    }
    // the session holds the stroke, and one Ctrl+Z takes it back out of the file
    assert_eq!(
        s.app().edit.session().unwrap().source.ground.strokes.len(),
        1
    );
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().strokes.len(), 0);
}

#[test]
fn shift_drag_erases() {
    let mut s = setup();
    s.key(Key::B);
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::SHIFT);
    let saved = s.saved();
    assert_eq!(saved.strokes.len(), 1);
    assert_eq!(saved.strokes[0].class, Some(ClassSet::Auto));
    assert_eq!(saved.strokes[0].edge_m, Some(EdgeSet::Auto));
}

#[test]
fn edge_tool_sets_only_edge() {
    let mut s = setup();
    s.key(Key::R);
    assert_eq!(s.app().tool, ToolId::SOFTEN);
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::NONE);
    let saved = s.saved();
    assert_eq!(saved.strokes.len(), 1);
    assert_eq!(saved.strokes[0].class, None, "the class stays as it is");
    assert_eq!(saved.strokes[0].edge_m, Some(EdgeSet::Metres(0.0)));
    // the width the edge tool sets comes from the settings
    s.h.state_mut().prefs.map.ground_brush.edge_m = 6.0;
    s.drag((600.0, 620.0), (620.0, 620.0), Modifiers::NONE);
    assert_eq!(s.saved().strokes[1].edge_m, Some(EdgeSet::Metres(6.0)));
}

#[test]
fn radius_keys_change_ground_radius_only() {
    let mut s = setup();
    s.key(Key::B);
    s.key(Key::Period);
    assert!((s.app().prefs.map.ground_brush.radius_m - 5.0).abs() < 1e-9);
    assert!(
        (s.app().prefs.map.brush.radius_m - 20.0).abs() < 1e-9,
        "the terrain brush keeps its size"
    );
    assert!((s.prefs().map.ground_brush.radius_m - 5.0).abs() < 1e-9);
    s.key(Key::Comma);
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::NONE);
    assert!((s.saved().strokes[0].radius_m - 4.0).abs() < 1e-9);
    for _ in 0..40 {
        s.key(Key::Period);
    }
    assert!((s.app().prefs.map.ground_brush.radius_m - 500.0).abs() < 1e-9);
    for _ in 0..60 {
        s.key(Key::Comma);
    }
    assert!((s.app().prefs.map.ground_brush.radius_m - 0.5).abs() < 1e-9);
    // the wheel with Alt does the same, over the map
    s.send(&[ViewEvent::Hover {
        at: at(640.0, 580.0),
        on: Pointed::flat(at(640.0, 580.0)),
    }]);
    s.h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
    s.h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 10.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::ALT,
    });
    s.h.run_steps(3);
    s.h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    s.h.run_steps(2);
    assert!((s.app().prefs.map.ground_brush.radius_m - 0.625).abs() < 1e-9);
    for _ in 0..60 {
        s.key(Key::Comma);
    }
    // and with another level's brush the ground brush keeps its size
    s.key(Key::Num1);
    s.key(Key::B);
    s.key(Key::Period);
    assert!((s.app().prefs.map.ground_brush.radius_m - 0.5).abs() < 1e-9);
    assert!((s.app().prefs.map.brush.radius_m - 25.0).abs() < 1e-9);
}

#[test]
fn terrain_brush_status_not_on_ground_level() {
    let mut s = setup();
    s.key(Key::B);
    // the terrain brush's words are not here; the ground brush's are
    assert!(s.h.query_by_label_contains("Raise:").is_none());
    assert!(
        s.h.query_by_label_contains("Paint: drag to paint grass")
            .is_some()
    );
    assert!(s.h.query_by_label_contains("Radius 4 m").is_some());
    s.key(Key::R);
    assert!(
        s.h.query_by_label_contains("Edge: drag to set the edge")
            .is_some()
    );
    // on the Terrain level B is the terrain brush again
    s.key(Key::Num1);
    s.key(Key::B);
    assert!(
        s.h.query_by_label_contains("Raise: drag to raise")
            .is_some()
    );
}

#[test]
fn the_ring_and_the_swept_line_follow_the_pointer() {
    let mut s = setup();
    assert_eq!(s.circles().len(), 0, "no brush is the tool");
    s.key(Key::B);
    s.send(&[ViewEvent::Hover {
        at: at(640.0, 580.0),
        on: Pointed::flat(at(640.0, 580.0)),
    }]);
    let circles = s.circles();
    assert_eq!(circles.len(), 1, "the ground brush has no strength ring");
    assert!((circles[0].1 - 4.0 * s.scale()).abs() < 1e-9);
    assert_eq!(circles[0].0, at(640.0, 580.0));
    assert_eq!(circles[0].2, Dash::Solid);
    // while the drag goes on, the path so far is drawn and the ring is dashed as an erase would be
    s.send(&[
        ViewEvent::Press {
            at: at(600.0, 600.0),
            modifiers: Modifiers::SHIFT,
            on: Pointed::flat(at(600.0, 600.0)),
        },
        ViewEvent::Drag {
            at: at(620.0, 600.0),
            modifiers: Modifiers::SHIFT,
            on: Pointed::flat(at(620.0, 600.0)),
        },
    ]);
    assert!(s.lines() >= 1, "the stroke is drawn while it is dragged");
    assert_eq!(s.circles()[0].2, Dash::Dashed);
    s.send(&[ViewEvent::Release {
        at: at(620.0, 600.0),
        modifiers: Modifiers::SHIFT,
        on: Pointed::flat(at(620.0, 600.0)),
    }]);
    assert_eq!(s.saved().strokes.len(), 1);
}

#[test]
fn outside_change_to_ground_file_is_noticed() {
    let mut s = setup();
    // what another program left in the file while the editor had the map
    a_stroke().save(&s.dir).unwrap();
    let file = s.dir.join("edits/ground.toml");
    let theirs = std::fs::read_to_string(&file).unwrap();
    s.key(Key::B);
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::NONE);
    // the stroke was refused and their file is untouched
    assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
    assert!(
        s.app().edit_problems.iter().any(|p| p
            .message
            .contains("edits/ground.toml was changed outside Náves")),
        "{:?}",
        s.app().edit_problems
    );
}

#[test]
fn agent_ground_change_is_adopted() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    // the files as the chat saw them before the turn
    app.files_seen = Some(Files::read(&dir));
    a_stroke().save(&dir).unwrap();
    app.read_files_after_turn();
    let session = app.edit.session().unwrap();
    assert_eq!(session.source.ground.strokes.len(), 1);
    assert_eq!(
        session.source.ground.strokes[0].class,
        Some(ClassSet::Class(SurfaceClass::Tarmac))
    );
    assert!(!session.dirty, "a ground edit leaves the roads alone");
    // one undo step: Ctrl+Z takes the agent's stroke out of the file
    app.undo();
    assert_eq!(GroundEdits::load(&dir).unwrap().strokes.len(), 0);
    assert!(app.edit_problems.is_empty(), "{:?}", app.edit_problems);
}

#[test]
fn a_damaged_ground_file_the_agent_left_is_a_row() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    app.files_seen = Some(Files::read(&dir));
    std::fs::create_dir_all(dir.join("edits")).unwrap();
    std::fs::write(dir.join("edits/ground.toml"), "[[stroke]]\nid = 1\n").unwrap();
    app.read_files_after_turn();
    assert!(
        app.agent_problems
            .rows()
            .iter()
            .any(|row| row.message.contains("edits/ground.toml damaged")),
        "{:?}",
        app.agent_problems.rows()
    );
    // the editor keeps what it had
    assert!(
        app.edit
            .session()
            .is_some_and(|s| s.source.ground.strokes.is_empty())
    );
}

#[test]
fn a_brush_that_paints_nothing_says_so() {
    let mut s = setup();
    // neither the class nor the edge is on: the drag changes nothing and the reason is a problem row
    s.h.state_mut().prefs.map.ground_brush.set_class = false;
    s.key(Key::B);
    assert!(
        s.h.query_by_label_contains("nothing to paint").is_some(),
        "the status line says it before the drag"
    );
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::NONE);
    assert_eq!(s.saved().strokes.len(), 0);
    assert!(
        s.app()
            .edit_problems
            .iter()
            .any(|p| p.message.contains("neither a class nor the edge")),
        "{:?}",
        s.app().edit_problems
    );
    // *Automatic* in the settings is the eraser, so a drag paints the class back
    s.h.state_mut().prefs.map.ground_brush.class = AUTO_CLASS.to_string();
    s.h.state_mut().prefs.map.ground_brush.set_class = true;
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::NONE);
    assert_eq!(s.saved().strokes[0].class, Some(ClassSet::Auto));
    // with the edge on as well, one drag paints both
    s.h.state_mut().prefs.map.ground_brush.set_edge = true;
    s.h.state_mut().prefs.map.ground_brush.edge_auto = true;
    s.drag((600.0, 620.0), (620.0, 620.0), Modifiers::NONE);
    let saved = s.saved();
    assert_eq!(saved.strokes[1].class, Some(ClassSet::Auto));
    assert_eq!(saved.strokes[1].edge_m, Some(EdgeSet::Auto));
    assert!(
        s.h.query_by_label_contains("with the project's width")
            .is_some()
    );
}

#[test]
fn panel_counts_edits() {
    let mut s = setup();
    assert!(s.h.query_by_label("Edited: 0 areas, 0 strokes").is_some());
    s.key(Key::B);
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::NONE);
    assert!(s.h.query_by_label("Edited: 0 areas, 1 stroke").is_some());
    s.drag((640.0, 600.0), (660.0, 600.0), Modifiers::NONE);
    assert!(s.h.query_by_label("Edited: 0 areas, 2 strokes").is_some());
}

#[test]
fn picking_a_class_sets_the_class_the_brush_paints() {
    let mut s = setup();
    assert_eq!(s.app().prefs.map.ground_brush.class, "grass");
    // the selector lists every class and the eraser; a group of 15 starts folded
    s.h.get_by_label("Ground classes").click();
    s.h.run_steps(3);
    assert!(
        s.h.query_all_by_label("Automatic").count() >= 1,
        "the eraser is in the list"
    );
    // the class is in the list and in the shares above; the list's row is the higher one
    for name in ["Grass", "Tarmac"] {
        assert!(s.h.query_all_by_label(name).count() >= 2, "{name}");
    }
    let tarmac =
        s.h.query_all_by_label("Tarmac")
            .min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
            .unwrap();
    tarmac.click();
    s.h.run_steps(3);
    assert_eq!(s.app().prefs.map.ground_brush.class, "tarmac");
    assert_eq!(s.app().tool, ToolId::BRUSH);
    assert_eq!(s.prefs().map.ground_brush.class, "tarmac");
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::NONE);
    assert_eq!(
        s.saved().strokes[0].class,
        Some(ClassSet::Class(SurfaceClass::Tarmac))
    );
}

#[test]
fn a_stroke_shows_on_the_map_and_ctrl_z_takes_it_off() {
    let mut s = setup();
    s.settle();
    let before = s.class_at(610.0, 600.0);
    assert_ne!(
        before,
        SurfaceClass::Tarmac,
        "the test needs other ground there"
    );
    s.h.state_mut().prefs.map.ground_brush.class = "tarmac".to_string();
    s.key(Key::B);
    s.drag((600.0, 600.0), (620.0, 600.0), Modifiers::NONE);
    s.settle();
    assert_eq!(s.class_at(610.0, 600.0), SurfaceClass::Tarmac);
    s.key_with(Modifiers::CTRL, Key::Z);
    s.settle();
    assert_eq!(
        s.class_at(610.0, 600.0),
        before,
        "undo takes the stroke off the map"
    );
    s.key_with(Modifiers::CTRL | Modifiers::SHIFT, Key::Z);
    s.settle();
    assert_eq!(
        s.class_at(610.0, 600.0),
        SurfaceClass::Tarmac,
        "redo puts it back"
    );
}

#[test]
fn a_stroke_saved_while_the_ground_is_decided_is_shown_after_it() {
    let mut s = setup();
    s.settle();
    let first = s.tarmac(&[(600.0, 600.0), (620.0, 600.0)]);
    let second = s.tarmac(&[(600.0, 640.0), (620.0, 640.0)]);
    s.h.state_mut()
        .edit_ground(|edits, _| edits.add_stroke(first).map(|_| ()))
        .unwrap();
    assert!(s.app().job.is_some(), "the first stroke starts a job");
    // the second stroke comes while that job runs: it may have read the file before this save
    s.h.state_mut()
        .edit_ground(|edits, _| edits.add_stroke(second).map(|_| ()))
        .unwrap();
    assert!(
        s.app().after_job == crate::gui::AfterJob::Ground,
        "the ground is decided again after the job"
    );
    s.settle();
    assert_eq!(s.class_at(610.0, 600.0), SurfaceClass::Tarmac);
    assert_eq!(s.class_at(610.0, 640.0), SurfaceClass::Tarmac);
}

#[test]
fn the_ground_brushes_have_no_strength_keys() {
    let mut s = setup();
    s.key(Key::B);
    let app = s.app();
    assert!(action_exists(Action::BrushLarger, app));
    assert!(!action_exists(Action::BrushStronger, app));
    assert!(!action_exists(Action::BrushWeaker, app));
}

#[test]
fn area_tool_adds_area() {
    let mut s = setup();
    s.key(Key::V);
    assert_eq!(s.app().tool, ToolId::AREA);
    assert_eq!(
        s.app().item,
        None,
        "V on the Ground level paints no earthwork shape"
    );
    // a drag makes a rectangle in the class the selector shows
    s.drag((600.0, 600.0), (640.0, 640.0), Modifiers::NONE);
    let saved = s.saved();
    assert_eq!(saved.strokes.len(), 0);
    assert_eq!(saved.areas.len(), 1);
    let area = &saved.areas[0];
    assert_eq!(area.class, Some(ClassSet::Class(SurfaceClass::Grass)));
    assert_eq!(area.edge_m, None, "the edge is off in the settings");
    assert_eq!(area.id, 1);
    let frame = s.app().edit.session().unwrap().source.frame.clone();
    let ring: Vec<(f64, f64)> = area
        .ring
        .iter()
        .map(|&(lat, lon)| frame.to_map(lat, lon).unwrap())
        .collect();
    assert_eq!(ring.len(), 4);
    assert!((ring[0].0 - 600.0).abs() < 0.01 && (ring[0].1 - 600.0).abs() < 0.01);
    assert!((ring[2].0 - 640.0).abs() < 0.01 && (ring[2].1 - 640.0).abs() < 0.01);
    // Alt+drag makes a circle
    s.drag((600.0, 700.0), (630.0, 700.0), Modifiers::ALT);
    assert_eq!(s.saved().areas.len(), 2);
    assert_eq!(s.saved().areas[1].ring.len(), 32);
    // clicks make a ring which Space finishes; the edge of the settings comes with it
    s.h.state_mut().prefs.map.ground_brush.set_edge = true;
    s.h.state_mut().prefs.map.ground_brush.edge_m = 8.0;
    for (x, y) in [(700.0, 600.0), (760.0, 600.0), (700.0, 660.0)] {
        s.click(x, y);
    }
    assert_eq!(s.app().drawing.points.len(), 3);
    s.key(Key::Space);
    let saved = s.saved();
    assert_eq!(saved.areas.len(), 3);
    assert_eq!(saved.areas[2].ring.len(), 3);
    assert_eq!(
        saved.areas[2].class,
        Some(ClassSet::Class(SurfaceClass::Grass))
    );
    assert_eq!(saved.areas[2].edge_m, Some(EdgeSet::Metres(8.0)));
    assert!(s.app().drawing.points.is_empty(), "the ring is finished");
    // one area is one undo step
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().areas.len(), 2);
}

#[test]
fn a_brush_that_paints_nothing_says_so_for_an_area_too() {
    let mut s = setup();
    s.h.state_mut().prefs.map.ground_brush.set_class = false;
    s.key(Key::V);
    s.drag((600.0, 600.0), (640.0, 640.0), Modifiers::NONE);
    assert_eq!(s.saved().areas.len(), 0);
    assert!(
        s.app()
            .edit_problems
            .iter()
            .any(|p| p.message.contains("neither a class nor the edge")),
        "{:?}",
        s.app().edit_problems
    );
}

#[test]
fn click_selects_area_and_shows_properties() {
    let mut s = setup();
    s.key(Key::V);
    s.drag((600.0, 600.0), (660.0, 660.0), Modifiers::NONE);
    s.select();
    s.click(630.0, 630.0);
    assert_eq!(s.selected(), Some(Target::GroundArea(1)));
    assert_eq!(s.app().selection.as_ref().unwrap().level, Level::Ground);
    s.h.get_by_label("Delete area").scroll_to_me();
    s.h.run_steps(3);
    for name in ["Ground area", "Class", "Soft edge", "Delete area"] {
        assert_eq!(s.h.query_all_by_label(name).count(), 1, "{name}");
    }
    // the card names the area it shows
    assert!(s.h.query_by_label("Area 1").is_some());
}

#[test]
fn property_change_is_one_undo_step() {
    let mut s = setup();
    let id = s.add_area(&[
        (600.0, 600.0),
        (640.0, 600.0),
        (640.0, 640.0),
        (600.0, 640.0),
    ]);
    s.click(610.0, 610.0);
    assert_eq!(s.selected(), Some(Target::GroundArea(id)));
    let app = s.h.state_mut();
    app.change_ground_area(
        id,
        &GroundAreaChange::Class(Some(ClassSet::Class(SurfaceClass::Sand))),
    )
    .unwrap();
    app.change_ground_area(id, &GroundAreaChange::Edge(Some(EdgeSet::Metres(12.0))))
        .unwrap();
    let saved = s.saved();
    assert_eq!(
        saved.areas[0].class,
        Some(ClassSet::Class(SurfaceClass::Sand))
    );
    assert_eq!(saved.areas[0].edge_m, Some(EdgeSet::Metres(12.0)));
    // one step per property
    s.h.state_mut().undo();
    let saved = s.saved();
    assert_eq!(saved.areas[0].edge_m, None, "the edge step alone");
    assert_eq!(
        saved.areas[0].class,
        Some(ClassSet::Class(SurfaceClass::Sand)),
        "the class step stays"
    );
    s.h.state_mut().undo();
    assert_eq!(
        s.saved().areas[0].class,
        Some(ClassSet::Class(SurfaceClass::Tarmac))
    );
    // a change that changes nothing is no step: the next one back takes the area away
    s.h.state_mut()
        .change_ground_area(id, &GroundAreaChange::Edge(None))
        .unwrap();
    assert_eq!(s.saved().areas.len(), 1);
    s.h.state_mut().undo();
    assert!(
        s.saved().areas.is_empty(),
        "nothing was saved for a change that changed nothing"
    );
}

#[test]
fn delete_removes_area() {
    let mut s = setup();
    let id = s.add_area(&[
        (600.0, 600.0),
        (640.0, 600.0),
        (640.0, 640.0),
        (600.0, 640.0),
    ]);
    s.click(610.0, 610.0);
    assert_eq!(s.selected(), Some(Target::GroundArea(id)));
    s.h.get_by_label("Delete area").scroll_to_me();
    s.h.run_steps(3);
    s.h.get_by_label("Delete area").click();
    s.h.run_steps(3);
    assert_eq!(s.saved().areas.len(), 0);
    assert!(
        s.app().selection.is_none(),
        "the deleted area is no longer selected"
    );
    // one undo step brings it back
    s.key_with(Modifiers::CTRL, Key::Z);
    assert_eq!(s.saved().areas.len(), 1);
    // and X takes the selected area away
    s.click(610.0, 610.0);
    assert_eq!(s.selected(), Some(Target::GroundArea(id)));
    s.key(Key::X);
    assert_eq!(s.saved().areas.len(), 0);
}

#[test]
fn edits_outlined_on_ground_level_only() {
    let mut s = setup();
    let id = s.add_area(&[
        (600.0, 600.0),
        (640.0, 600.0),
        (640.0, 640.0),
        (600.0, 640.0),
    ]);
    let stroke = s.tarmac(&[(600.0, 700.0), (620.0, 700.0)]);
    s.h.state_mut()
        .edit_ground(|edits, _| edits.add_stroke(stroke).map(|_| ()))
        .unwrap();
    s.h.run_steps(3);
    // the area's ring, then the two sides of the stroke's capsule
    assert_eq!(
        s.rings(),
        vec![(true, false), (false, false), (false, false)]
    );
    let circles = s.circles();
    assert_eq!(circles.len(), 2, "the ends of the capsule");
    assert!((circles[0].1 - 6.0 * s.scale()).abs() < 1e-9);
    // the selected area is the highlighted one
    s.click(610.0, 610.0);
    assert_eq!(s.selected(), Some(Target::GroundArea(id)));
    assert_eq!(
        s.rings(),
        vec![(true, true), (false, false), (false, false)]
    );
    // the other levels do not carry the ground edits
    s.key(Key::Num1);
    assert_eq!(s.app().panel.active, Level::Terrain);
    let shapes = s.app().overlay_shapes();
    assert!(
        !shapes.iter().any(|shape| matches!(
            shape,
            OverlayShape::Ring { .. } | OverlayShape::Circle { .. }
        )),
        "{shapes:?}"
    );
}

#[test]
fn click_outside_areas_reads_class() {
    let mut s = setup();
    s.add_area(&[
        (600.0, 600.0),
        (640.0, 600.0),
        (640.0, 640.0),
        (600.0, 640.0),
    ]);
    s.click(700.0, 550.0);
    let selection = s.app().selection.clone().unwrap();
    assert_eq!(selection.target, None);
    assert_eq!(selection.title, "Ground");
    assert!(selection.rows.iter().any(|(name, _)| name == "Ground"));
    assert!(selection.rows.iter().any(|(name, _)| name == "Position"));
    // inside the area the click picks the area
    s.click(610.0, 610.0);
    assert_eq!(s.selected(), Some(Target::GroundArea(1)));
}

#[test]
fn every_area_property_has_a_name() {
    let mut s = setup();
    let id = s.add_area(&[
        (600.0, 600.0),
        (640.0, 600.0),
        (640.0, 640.0),
        (600.0, 640.0),
    ]);
    let mut area: GroundArea = s.saved().areas.into_iter().find(|a| a.id == id).unwrap();
    // a width on, so that the slider of the width is there too
    area.edge_m = Some(EdgeSet::Metres(6.0));
    let mut h = Harness::builder().with_size((320.0, 600.0)).build_ui_state(
        |ui, area: &mut GroundArea| {
            ground_area_properties(ui, area, 4.0);
        },
        area,
    );
    h.run_steps(3);
    // the slider carries the name of its row as well, so only the presence of each is checked here
    for name in ["Ground area", "Class", "Soft edge", "Width", "Delete area"] {
        assert!(
            h.query_all_by_label(name).count() >= 1,
            "{name} names a widget"
        );
    }
    assert_eq!(
        h.get_all_by_role(egui::accesskit::Role::Slider).count(),
        1,
        "the width of the soft edge is a slider"
    );
}

/// The two combos of the card: a class, and how the area treats the edge under it.
#[test]
fn the_card_picks_a_class_and_an_edge() {
    use egui::accesskit::Role;

    let mut s = setup();
    let id = s.add_area(&[
        (600.0, 600.0),
        (640.0, 600.0),
        (640.0, 640.0),
        (600.0, 640.0),
    ]);
    let area = s.saved().areas.into_iter().find(|a| a.id == id).unwrap();
    assert_eq!(area.class, Some(ClassSet::Class(SurfaceClass::Tarmac)));
    assert_eq!(area.edge_m, None);
    let state = (area, Vec::<GroundAreaChange>::new());
    let mut h = Harness::builder().with_size((400.0, 600.0)).build_ui_state(
        |ui, (area, changes): &mut (GroundArea, Vec<GroundAreaChange>)| {
            if let Some(change) = ground_area_properties(ui, area, 6.0) {
                changes.push(change);
            }
        },
        state,
    );
    h.run_steps(3);
    let pick =
        |h: &mut Harness<'_, (GroundArea, Vec<GroundAreaChange>)>, which: usize, item: &str| {
            let combo = h.get_all_by_role(Role::ComboBox).nth(which).unwrap();
            combo.click();
            h.run_steps(3);
            h.get_by_label(item).click();
            h.run_steps(3);
        };
    pick(&mut h, 0, "Rock");
    pick(&mut h, 0, "Automatic");
    pick(&mut h, 1, "Set width");
    pick(&mut h, 1, "Project's width");
    pick(&mut h, 1, "Keep");
    let changes = &h.state().1;
    assert_eq!(
        changes.as_slice(),
        [
            GroundAreaChange::Class(Some(ClassSet::Class(SurfaceClass::Rock))),
            GroundAreaChange::Class(Some(ClassSet::Auto)),
            // Set width starts at the project's width
            GroundAreaChange::Edge(Some(EdgeSet::Metres(6.0))),
            GroundAreaChange::Edge(Some(EdgeSet::Auto)),
            GroundAreaChange::Edge(None),
        ]
    );
}

#[test]
fn one_drag_of_the_edge_slider_is_one_change() {
    use egui::accesskit::Role;

    let mut s = setup();
    let id = s.add_area(&[
        (600.0, 600.0),
        (640.0, 600.0),
        (640.0, 640.0),
        (600.0, 640.0),
    ]);
    let mut area = s.saved().areas.into_iter().find(|a| a.id == id).unwrap();
    area.edge_m = Some(EdgeSet::Metres(4.0));
    let state = (area, Vec::<GroundAreaChange>::new());
    let mut h = Harness::builder()
        .with_size((320.0, 600.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, (area, changes): &mut (GroundArea, Vec<GroundAreaChange>)| {
                if let Some(change) = ground_area_properties(ui, area, 4.0) {
                    changes.push(change);
                }
            },
            state,
        );
    h.run_steps(3);
    let start = h
        .get_all_by_role(Role::Slider)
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
        matches!(changes.as_slice(), [GroundAreaChange::Edge(Some(EdgeSet::Metres(v)))] if *v > 4.0),
        "{changes:?}"
    );
}

#[test]
fn shift_area_erases() {
    let mut s = setup();
    s.key(Key::V);
    // a drag that ends with Shift held
    s.drag((600.0, 600.0), (640.0, 640.0), Modifiers::SHIFT);
    // a ring whose first click has Shift: the later clicks need not
    s.send(&[ViewEvent::Click {
        at: at(700.0, 600.0),
        modifiers: Modifiers::SHIFT,
        on: Pointed::flat(at(700.0, 600.0)),
    }]);
    s.click(760.0, 600.0);
    s.click(700.0, 660.0);
    s.key(Key::Space);
    // and a ring without Shift paints again
    for (x, y) in [(800.0, 600.0), (860.0, 600.0), (800.0, 660.0)] {
        s.click(x, y);
    }
    s.key(Key::Space);
    let saved = s.saved();
    assert_eq!(saved.areas.len(), 3);
    for area in &saved.areas[..2] {
        assert_eq!(area.class, Some(ClassSet::Auto));
        assert_eq!(area.edge_m, Some(EdgeSet::Auto));
    }
    assert_eq!(
        saved.areas[2].class,
        Some(ClassSet::Class(SurfaceClass::Grass))
    );
}

#[test]
fn finishing_no_ring_says_nothing() {
    let mut s = setup();
    s.key(Key::V);
    s.key(Key::Space);
    assert_eq!(s.app().notice, None);
    s.click(700.0, 600.0);
    s.key(Key::Space);
    assert!(s.app().notice.is_some(), "one point is too few");
}
