// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The edit session: edits are saved at once, undone and redone, and a source change keeps them.

use egui_kittest::kittest::Queryable;
use naves_core::edits::{By, ElementId, HeightMode, NewModel, WayEdits};
use naves_core::osm::OsmWay;

use super::*;
use crate::gui::edit::{EditSession, EditState, Origin};
use crate::gui::worker::{HeightmapState, RoadsState};

/// A session on the roads of the Königssee fixture.
fn session(root: &Path) -> (EditSession, PathBuf) {
    let dir = with_roads(root);
    let project = Project::load(&dir).unwrap();
    let source = naves_export::generate::read_source(&dir, &project).unwrap();
    (EditSession::new(source), dir)
}

fn first_way(session: &EditSession) -> OsmWay {
    session.source.extract.ways.first().unwrap().clone()
}

fn delete(session: &mut EditSession, dir: &Path, way: &OsmWay) {
    session
        .apply_ways(dir, |edits, _| edits.delete_way(way, By::User))
        .unwrap();
}

#[test]
fn an_edit_is_saved_at_once() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    let way = first_way(&session);
    delete(&mut session, &dir, &way);
    let saved = WayEdits::load(&dir).unwrap();
    assert_eq!(saved.ways.len(), 1);
    assert_eq!(saved, session.source.edits);
    assert!(session.way(way.id).is_none());
    assert!(session.original(way.id).is_some());
    assert_eq!(session.origin(way.id), Origin::EditedOsm);
    assert!(session.dirty);
}

#[test]
fn which_file_an_edit_wrote_is_told_once() {
    use crate::gui::edit::Written;
    use naves_core::edits::{BrushTool, NewStroke, Stage};
    let stroke = || NewStroke {
        tool: BrushTool::Raise,
        points: vec![(47.5, 12.9), (47.5, 12.91)],
        radius_m: 10.0,
        strength: 1.0,
        stage: Stage::Ground,
        by: By::User,
    };
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    assert_eq!(session.take_written(), Written::default(), "nothing yet");
    let way = first_way(&session);
    delete(&mut session, &dir, &way);
    assert_eq!(
        session.take_written(),
        Written {
            ways: true,
            ..Written::default()
        }
    );
    assert_eq!(
        session.take_written(),
        Written::default(),
        "the question resets it"
    );
    session
        .apply(&dir, |snapshot, _| {
            snapshot.terrain.add_stroke(stroke())?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        session.take_written(),
        Written {
            terrain: true,
            ..Written::default()
        }
    );
    // one gesture that changes both files writes both
    let second = session.source.extract.ways.get(1).unwrap().clone();
    session
        .apply(&dir, |snapshot, _| {
            snapshot.terrain.add_stroke(stroke())?;
            snapshot.ways.delete_way(&second, By::User)
        })
        .unwrap();
    assert_eq!(
        session.take_written(),
        Written {
            ways: true,
            terrain: true,
            ..Written::default()
        }
    );
    // the objects file is told apart as well: a placed model writes it alone
    let model = NewModel {
        model: "naves\\asf3\\asf3_25.p3d".to_string(),
        at: session.source.frame.to_geo(750.0, 750.0).unwrap(),
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        roll_deg: 0.0,
        scale: 1.0,
        height: HeightMode::Ground,
        earthwork: None,
        by: By::User,
    };
    session
        .apply(&dir, |snapshot, _| {
            snapshot.objects.add_model(model)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        session.take_written(),
        Written {
            objects: true,
            ..Written::default()
        }
    );
    // taking the agent's files over writes nothing: they are what they should be already
    let ways = session.source.edits.clone();
    let terrain = session.source.terrain.clone();
    let objects = session.source.objects.clone();
    session.adopt(&dir, Some(&ways), Some(&terrain), None, Some(&objects));
    assert_eq!(session.take_written(), Written::default());
}

#[test]
fn the_projected_ways_are_built_once_per_change_of_the_edits() {
    use crate::gui::edit::hit::{hit, tolerance_m};
    use crate::gui::edit::overlay::overlay;
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    assert_eq!(
        session.projection_builds(),
        1,
        "built when the session starts"
    );
    let way = first_way(&session);
    let at = session.projected()[0].points[0].1;
    // frames and clicks read the cache
    for _ in 0..5 {
        let _ = overlay(&session, None, &[], None);
        let _ = hit(&session, at, tolerance_m(100.0, 1000.0));
    }
    assert_eq!(session.projection_builds(), 1);
    delete(&mut session, &dir, &way);
    assert_eq!(session.projection_builds(), 2, "refreshed after an edit");
    assert!(session.projected().iter().all(|p| p.id != way.id));
    assert_eq!(session.undo(&dir), Ok(true));
    assert_eq!(session.projection_builds(), 3, "and after an undo");
    assert!(session.projected().iter().any(|p| p.id == way.id));
}

#[test]
fn a_moved_node_marks_its_way_as_changed() {
    use crate::gui::edit::fixture::session as fixture_session;
    use crate::gui::edit::overlay::{OverlayShape, overlay};
    let mut s = fixture_session(&[
        (7, &[(500.0, 500.0), (550.0, 500.0), (600.0, 500.0)]),
        (8, &[(500.0, 600.0), (600.0, 600.0)]),
    ]);
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(s.origin(7), Origin::Osm);
    let before = s.source.extract.ways[0].points[1];
    let (lat, lon) = s.source.frame.to_geo(550.0, 520.0).unwrap();
    s.apply_ways(dir.path(), |edits, _| {
        edits.move_node(ElementId::Osm(701), lat, lon, Some(before), By::User)
    })
    .unwrap();
    assert_eq!(s.origin(7), Origin::EditedOsm, "the road is changed");
    assert_eq!(s.origin(8), Origin::Osm);
    let ticks = overlay(&s, None, &[], None)
        .iter()
        .filter(|shape| matches!(shape, OverlayShape::Tick { .. }))
        .count();
    assert_eq!(ticks, 2, "ticks at both ends of the moved road");
}

#[test]
fn undo_and_redo_restore_the_file() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    let way = first_way(&session);
    delete(&mut session, &dir, &way);
    assert_eq!(session.undo(&dir), Ok(true));
    assert_eq!(WayEdits::load(&dir).unwrap(), WayEdits::default());
    assert!(session.way(way.id).is_some());
    assert_eq!(session.origin(way.id), Origin::Osm);
    assert_eq!(session.redo(&dir), Ok(true));
    assert_eq!(WayEdits::load(&dir).unwrap().ways.len(), 1);
    assert!(session.way(way.id).is_none());
    assert_eq!(session.undo(&dir), Ok(true));
    assert_eq!(session.undo(&dir), Ok(false));
}

#[test]
fn the_undo_stack_holds_one_hundred() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    for i in 0..=EditSession::UNDO_DEPTH {
        let lat = 47.5 + f64::from(u32::try_from(i).unwrap()) * 1e-5;
        session
            .apply_ways(&dir, |edits, _| {
                edits.new_node(lat, 12.9, By::User).map(|_| ())
            })
            .unwrap();
    }
    for _ in 0..EditSession::UNDO_DEPTH {
        assert_eq!(session.undo(&dir), Ok(true));
    }
    assert_eq!(session.undo(&dir), Ok(false));
}

#[test]
fn a_new_edit_clears_redo() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    let way = first_way(&session);
    delete(&mut session, &dir, &way);
    session.undo(&dir).unwrap();
    assert!(session.can_redo());
    session
        .apply_ways(&dir, |edits, _| {
            edits.new_node(47.5, 12.9, By::User).map(|_| ())
        })
        .unwrap();
    assert!(!session.can_redo());
    assert_eq!(session.redo(&dir), Ok(false));
}

#[test]
fn a_drawn_way_is_drawn() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    let mut added = None;
    session
        .apply_ways(&dir, |edits, _| {
            let a = edits.new_node(47.55, 12.97, By::User)?;
            let b = edits.new_node(47.551, 12.97, By::User)?;
            let tags = [("highway".to_string(), "track".to_string())].into();
            added = Some(edits.add_way(tags, vec![a, b], By::User)?);
            Ok(())
        })
        .unwrap();
    let raw = added.and_then(ElementId::raw).unwrap();
    assert_eq!(session.origin(raw), Origin::Drawn);
    assert!(session.way(raw).is_some());
    assert!(session.original(raw).is_some());
}

#[test]
fn an_edit_that_cannot_be_made_changes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    let error = session
        .apply_ways(&dir, |edits, _| {
            edits.new_node(95.0, 12.9, By::User).map(|_| ())
        })
        .unwrap_err();
    assert!(error.starts_with("The edit cannot be made: "), "{error}");
    assert!(!session.can_undo() && !session.dirty);
    assert!(!dir.join("edits/ways.toml").exists());
}

#[cfg(unix)]
#[test]
fn a_failed_save_is_a_problem_until_the_next_edit() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    let way = app.edit.session().unwrap().source.extract.ways[0].clone();
    std::fs::create_dir_all(dir.join("edits")).unwrap();
    std::fs::set_permissions(dir.join("edits"), std::fs::Permissions::from_mode(0o555)).unwrap();
    let result = app.edit_way(|edits, _| edits.delete_way(&way, By::User));
    std::fs::set_permissions(dir.join("edits"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(result.is_err());
    app.refresh_problems();
    assert!(
        app.problems
            .rows
            .iter()
            .any(|p| p.message.starts_with("Could not save the edit: "))
    );
    app.edit_way(|edits, _| edits.delete_way(&way, By::User))
        .unwrap();
    app.refresh_problems();
    assert!(
        app.problems
            .rows
            .iter()
            .all(|p| !p.message.starts_with("Could not save the edit: "))
    );
}

#[test]
fn undo_redo_and_regenerate_are_built() {
    use crate::gui::shortcuts::{Action, action_built};
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let app = app(root.path(), &dir);
    for action in [Action::Undo, Action::Redo, Action::Regenerate] {
        assert!(action_built(action, &app), "{action:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_failed_save_undoes_the_edit() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    std::fs::create_dir_all(dir.join("edits")).unwrap();
    std::fs::set_permissions(dir.join("edits"), std::fs::Permissions::from_mode(0o555)).unwrap();
    let before = session.source.edits.clone();
    let way = first_way(&session);
    let result = session.apply_ways(&dir, |edits, _| edits.delete_way(&way, By::User));
    std::fs::set_permissions(dir.join("edits"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let error = result.unwrap_err();
    assert!(error.starts_with("Could not save the edit: "), "{error}");
    assert_eq!(session.source.edits, before);
    assert!(!session.can_undo() && !session.dirty);
    assert!(session.way(way.id).is_some());
}

pub(super) fn wait_for_the_session(app: &mut NavesApp) {
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while !matches!(app.edit, EditState::Ready(_)) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the session"
        );
        app.poll_background();
        std::thread::yield_now();
    }
}

#[test]
fn a_source_change_reloads_the_session_and_keeps_the_edits() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    let way = app.edit.session().unwrap().source.extract.ways[0].clone();
    app.edit_way(|edits, _| edits.delete_way(&way, By::User))
        .unwrap();
    let file = std::fs::read(dir.join("edits/ways.toml")).unwrap();
    std::fs::copy(dir.join("osm/roads.osm.pbf"), dir.join("osm/other.osm.pbf")).unwrap();
    app.form.project.sources.osm = vec!["osm/other.osm.pbf".into()];
    app.settings_changed();
    assert!(matches!(app.edit, EditState::Loading));
    wait_for_the_session(&mut app);
    assert_eq!(std::fs::read(dir.join("edits/ways.toml")).unwrap(), file);
    assert_eq!(app.edit.session().unwrap().source.edits.ways.len(), 1);
}

#[test]
fn ctrl_r_rebuilds_after_an_edit() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    wait_for_the_roads(&mut app);
    let way = app.edit.session().unwrap().source.extract.ways[0].clone();
    app.edit_way(|edits, _| edits.delete_way(&way, By::User))
        .unwrap();
    let mut h = state_harness(app);
    step_until_settled(&mut h);
    assert!(
        h.query_by_label("● Edited: press Ctrl+R to rebuild.")
            .is_some()
    );
    let before = match &h.state().roads {
        RoadsState::Ready(roads) => Some(std::sync::Arc::clone(roads)),
        _ => None,
    };
    h.key_press_modifiers(egui::Modifiers::CTRL, egui::Key::R);
    h.run_steps(2);
    // a new generation started: it still runs, or it already ended with roads of its own (a fast machine)
    let rebuilt = match &h.state().roads {
        RoadsState::Generating => true,
        RoadsState::Ready(roads) => before
            .as_ref()
            .is_none_or(|old| !std::sync::Arc::ptr_eq(old, roads)),
        _ => false,
    };
    assert!(rebuilt, "Ctrl+R starts the roads again");
    assert!(!h.state().edit.session().unwrap().dirty);
}

#[test]
fn undo_keeps_working_after_a_rebuild() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    let way = app.edit.session().unwrap().source.extract.ways[0].clone();
    app.edit_way(|edits, _| edits.delete_way(&way, By::User))
        .unwrap();
    app.regenerate();
    assert!(app.edit.session().unwrap().can_undo());
    app.undo();
    assert_eq!(WayEdits::load(&dir).unwrap(), WayEdits::default());
}

#[test]
fn roads_are_built_from_edits_without_osm() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut edits = WayEdits::default();
    let a = edits.new_node(47.549, 12.97, By::User).unwrap();
    let b = edits.new_node(47.551, 12.97, By::User).unwrap();
    let tags = [("highway".to_string(), "track".to_string())].into();
    edits.add_way(tags, vec![a, b], By::User).unwrap();
    edits.save(&dir).unwrap();
    let mut app = app(root.path(), &dir);
    assert!(matches!(app.roads, RoadsState::Generating));
    wait_for_the_roads(&mut app);
    let RoadsState::Ready(generated) = &app.roads else {
        panic!("the roads are not ready");
    };
    assert!(
        generated
            .features
            .iter()
            .any(|f| f.id.starts_with("user/way/")),
        "{:?}",
        generated.features.iter().map(|f| &f.id).collect::<Vec<_>>()
    );
}

#[test]
fn a_damaged_edits_file_is_reported_and_blocks_edits() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    std::fs::create_dir_all(dir.join("edits")).unwrap();
    std::fs::write(dir.join("edits/ways.toml"), "not toml [").unwrap();
    let mut app = app(root.path(), &dir);
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while !matches!(app.edit, EditState::Failed(_)) {
        assert!(Instant::now() < deadline, "timed out");
        app.poll_background();
        std::thread::yield_now();
    }
    let error = app
        .edit_way(|edits, _| edits.new_node(47.5, 12.9, By::User).map(|_| ()))
        .unwrap_err();
    assert!(error.starts_with("The edit cannot be made: "), "{error}");
    app.refresh_problems();
    assert!(app.problems.rows.iter().any(|p| {
        p.message
            .starts_with("The map data for editing could not be read: ")
    }));
}

#[test]
fn a_click_in_select_picks_the_source_way() {
    use crate::gui::edit::hit::{Target, hit, tolerance_m};
    use crate::gui::levels::Level;
    use crate::gui::testing::FakeViewport;
    use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};

    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    wait_for_the_session(&mut app);
    wait_for_the_roads(&mut app);
    let (fake, handle) = FakeViewport::new();
    let views: Vec<Box<dyn Viewport>> = vec![Box::new(fake)];
    let mut h = state_harness(app.with_views(views));
    h.key_press(egui::Key::Num4);
    h.run_steps(3);
    assert_eq!(h.state().panel.active, Level::Roads);
    // the map has to be drawn before a click can be read off it: the rectangle the map is given decides how far off
    // a click may be, and the view only gets the click while the map is drawn at all
    step_until(&mut h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
            && h.state().seen_rect != egui::Rect::NOTHING
    });
    let map = h.state().form.project.map_size_m();
    let focus = ViewFocus {
        center: WorldPoint {
            x: map / 2.0,
            y: map / 2.0,
        },
        span_m: 100.0,
    };
    handle.borrow_mut().focus = Some(focus);
    h.run_steps(1);
    let rect = h.state().seen_rect;
    let tol = tolerance_m(focus.span_m, f64::from(rect.width().min(rect.height())));
    // a place on a way where a built piece is under the click too
    let state = h.state();
    let session = state.edit.session().unwrap();
    let (way, at) = session
        .source
        .ways
        .ways
        .iter()
        .flat_map(|w| {
            let points: Vec<WorldPoint> = w
                .points
                .iter()
                .filter_map(|&(lat, lon)| session.source.frame.to_map(lat, lon).ok())
                .map(|(x, y)| WorldPoint { x, y })
                .collect();
            points
                .windows(2)
                .map(|p| {
                    (
                        w.clone(),
                        WorldPoint {
                            x: f64::midpoint(p[0].x, p[1].x),
                            y: f64::midpoint(p[0].y, p[1].y),
                        },
                    )
                })
                .collect::<Vec<_>>()
        })
        .find(|(w, at)| {
            hit(session, *at, tol) == Some(Target::Way(w.id))
                && crate::gui::selection::pick_at(state, *at, egui::Modifiers::NONE).is_some()
        })
        .expect("a way with a built piece under its middle");
    handle.borrow_mut().queued.push(ViewEvent::Click {
        at,
        modifiers: egui::Modifiers::NONE,
        on: Pointed::flat(at),
    });
    h.run_steps(3);
    let selection = h.state().selection.clone().expect("something is picked");
    assert_eq!(selection.target, Some(Target::Way(way.id)));
    let class = way.tags["highway"].replace('_', " ");
    let class = class[..1].to_uppercase() + &class[1..];
    assert!(selection.title.starts_with(&class), "{}", selection.title);
    assert_ne!(selection.title, "Road piece");
    let names: Vec<&str> = selection.rows.iter().map(|r| r.0.as_str()).collect();
    let built = names.iter().position(|n| *n == "Built here").unwrap();
    assert!(names[built..].contains(&"Surface"), "{names:?}");
    assert!(h.query_by_label("Built here").is_some());
    // nothing near: nothing is picked
    handle.borrow_mut().queued.push(ViewEvent::Click {
        at: WorldPoint { x: 1.0e6, y: 1.0e6 },
        modifiers: egui::Modifiers::NONE,
        on: Pointed::flat(WorldPoint { x: 1.0e6, y: 1.0e6 }),
    });
    h.run_steps(3);
    assert!(h.state().selection.is_none());
}

// ---- the tools: Move, Draw, Cut, Join, Bridge and Delete ----

mod tools {
    use egui::{Key, Modifiers};
    use naves_core::edits::{USER_ID_BASE, WayAction};

    use super::*;
    use crate::gui::edit::fixture::session as fixture_session;
    use crate::gui::levels::Level;
    use crate::gui::shortcuts::ToolId;
    use crate::gui::testing::{FAKE_LEVEL, FakeHandle, FakeViewport};
    use crate::gui::viewport::{Pointed, ViewEvent, ViewFocus, Viewport, WorldPoint};

    /// Seven nodes apart, so that a click lands on one node only.
    const A: &[(f64, f64)] = &[
        (500.0, 500.0),
        (550.0, 500.0),
        (600.0, 500.0),
        (650.0, 500.0),
        (700.0, 500.0),
    ];
    const B: &[(f64, f64)] = &[(710.0, 500.0), (760.0, 500.0), (810.0, 500.0)];
    const C: &[(f64, f64)] = &[(500.0, 600.0), (600.0, 600.0)];

    fn at(x: f64, y: f64) -> WorldPoint {
        WorldPoint { x, y }
    }

    struct Setup {
        h: Harness<'static, NavesApp>,
        fake: FakeHandle,
        dir: PathBuf,
        _root: tempfile::TempDir,
    }

    fn setup(extra: bool) -> Setup {
        setup_with(extra, true)
    }

    /// With `fixture` the session holds three drawn ways; without it the project's own (empty) session.
    fn setup_with(extra: bool, fixture: bool) -> Setup {
        let root = tempfile::tempdir().unwrap();
        let dir = project(root.path());
        let mut app = app(root.path(), &dir);
        if extra {
            app = app.with_extra_level(&FAKE_LEVEL);
        }
        wait_for_the_session(&mut app);
        if fixture {
            app.edit = EditState::Ready(Box::new(fixture_session(&[(7, A), (8, B), (9, C)])));
        }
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
        fn roads(&mut self) {
            self.h.key_press(Key::Num4);
            self.h.run_steps(3);
            assert_eq!(self.h.state().panel.active, Level::Roads);
        }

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

        fn click(&mut self, x: f64, y: f64) {
            self.send(&[ViewEvent::Click {
                at: at(x, y),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(x, y)),
            }]);
        }

        fn clicks(&mut self, points: &[(f64, f64)]) {
            for &(x, y) in points {
                self.click(x, y);
            }
        }

        fn saved(&self) -> WayEdits {
            WayEdits::load(&self.dir).unwrap()
        }

        fn file(&self) -> PathBuf {
            self.dir.join("edits/ways.toml")
        }

        fn session(&self) -> &EditSession {
            self.h.state().edit.session().unwrap()
        }

        fn pick_class(&mut self, name: &str) {
            self.h.get_by_label(name).click();
            self.h.run_steps(3);
        }

        fn geo(&self, x: f64, y: f64) -> (f64, f64) {
            self.session().source.frame.to_geo(x, y).unwrap()
        }
    }

    fn tag<'a>(edit: &'a naves_core::edits::WayEdit, key: &str) -> Option<&'a str> {
        edit.tags.get(key).map(String::as_str)
    }

    fn osm(ids: &[i64]) -> Vec<ElementId> {
        ids.iter()
            .map(|&i| ElementId::from_raw(i).unwrap())
            .collect()
    }

    #[test]
    fn move_drags_a_node() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::G);
        assert_eq!(s.h.state().tool, ToolId::MOVE);
        s.send(&[
            ViewEvent::Press {
                at: at(550.0, 500.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(550.0, 500.0)),
            },
            ViewEvent::Drag {
                at: at(551.0, 510.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(551.0, 510.0)),
            },
            ViewEvent::Drag {
                at: at(552.0, 530.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(552.0, 530.0)),
            },
            ViewEvent::Release {
                at: at(552.0, 530.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(552.0, 530.0)),
            },
        ]);
        let saved = s.saved();
        assert_eq!(saved.nodes.len(), 1);
        let node = &saved.nodes[0];
        assert_eq!(node.id, ElementId::Osm(701));
        let (lat, lon) = s.geo(552.0, 530.0);
        assert!((node.lat - lat).abs() < 1e-9 && (node.lon - lon).abs() < 1e-9);
        let (base_lat, base_lon) = s.geo(550.0, 500.0);
        let base = node.base.expect("the OSM position is kept");
        assert!((base.0 - base_lat).abs() < 1e-9 && (base.1 - base_lon).abs() < 1e-9);
        assert!(s.session().can_undo());
        assert_eq!(saved.ways.len(), 0);
    }

    #[test]
    fn esc_during_a_drag_moves_nothing() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::G);
        s.send(&[
            ViewEvent::Press {
                at: at(550.0, 500.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(550.0, 500.0)),
            },
            ViewEvent::Drag {
                at: at(552.0, 530.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(552.0, 530.0)),
            },
        ]);
        s.key(Key::Escape);
        s.send(&[ViewEvent::Release {
            at: at(552.0, 530.0),
            modifiers: Modifiers::NONE,
            on: Pointed::flat(at(552.0, 530.0)),
        }]);
        assert!(!s.file().exists());
        assert!(!s.session().can_undo());
        assert_eq!(
            s.h.state().tool,
            ToolId::MOVE,
            "Esc cancelled the drag only"
        );
    }

    #[test]
    fn draw_adds_a_way_with_the_class_tags() {
        let mut s = setup(false);
        s.roads();
        s.pick_class("Secondary");
        assert_eq!(s.h.state().tool, ToolId::LINE);
        s.clicks(&[(520.0, 540.0), (560.0, 560.0), (600.0, 540.0)]);
        assert_eq!(s.h.state().drawing.points.len(), 3);
        assert!(!s.file().exists(), "nothing is saved before the line ends");
        s.key(Key::Space);
        let saved = s.saved();
        assert_eq!(saved.ways.len(), 1);
        let way = &saved.ways[0];
        assert_eq!(way.action, WayAction::Add);
        assert_eq!(tag(way, "highway"), Some("secondary"));
        assert_eq!(tag(way, "naves:keep"), Some("yes"));
        assert_eq!(way.nodes.len(), 3);
        assert!(way.nodes.iter().all(|n| n.is_user()));
        assert_eq!(saved.nodes.len(), 3);
        assert_eq!(s.h.state().drawing.points.len(), 0);
        assert!(s.session().can_undo());
    }

    #[test]
    fn draw_save_rebuild() {
        let mut s = setup_with(false, false);
        s.roads();
        s.pick_class("Secondary");
        s.clicks(&[(300.0, 300.0), (500.0, 400.0), (700.0, 400.0)]);
        s.key(Key::Space);
        assert_eq!(s.saved().ways.len(), 1);
        s.key_with(Modifiers::CTRL, Key::R);
        step_until(&mut s.h, |h| {
            !matches!(h.state().roads, RoadsState::Generating)
        });
        let RoadsState::Ready(generated) = &s.h.state().roads else {
            panic!("the roads are not ready");
        };
        let roads: Vec<_> = generated
            .features
            .iter()
            .filter(|f| f.id.starts_with("user/way/"))
            .collect();
        assert_eq!(
            roads.len(),
            1,
            "{:?}",
            generated.features.iter().map(|f| &f.id).collect::<Vec<_>>()
        );
        assert!(roads[0].id.ends_with("/0"), "{}", roads[0].id);
        // held: the way is kept as drawn (the build's `Stretch::held` comes from this tag)
        assert_eq!(tag(&s.saved().ways[0], "naves:keep"), Some("yes"));
        assert_ne!(generated.pieces.len(), 0);
    }

    #[test]
    fn draw_without_a_class_is_a_residential_street() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::C);
        s.clicks(&[(520.0, 540.0), (560.0, 560.0)]);
        s.key(Key::Enter);
        let saved = s.saved();
        assert_eq!(tag(&saved.ways[0], "highway"), Some("residential"));
    }

    #[test]
    fn draw_joins_an_existing_node() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::C);
        s.clicks(&[(500.0, 500.0), (500.0, 550.0), (480.0, 580.0)]);
        s.key(Key::Space);
        let saved = s.saved();
        let way = &saved.ways[0];
        assert_eq!(way.nodes[0], ElementId::Osm(700));
        assert!(way.nodes[1].is_user());
        assert_eq!(saved.nodes.len(), 2, "no node edit for the node it joins");
        assert!(saved.nodes.iter().all(|n| n.id != ElementId::Osm(700)));
    }

    #[test]
    fn ctrl_z_takes_a_point_back() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::C);
        s.clicks(&[(520.0, 540.0), (560.0, 560.0), (600.0, 540.0)]);
        s.key_with(Modifiers::CTRL, Key::Z);
        assert_eq!(s.h.state().drawing.points.len(), 2);
        s.key(Key::Backspace);
        assert_eq!(s.h.state().drawing.points.len(), 1);
        assert!(!s.file().exists(), "taking a point back saves nothing");
        assert!(!s.session().can_undo());
    }

    #[test]
    fn ctrl_z_while_drawing_leaves_a_saved_edit_alone() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::R);
        s.click(550.0, 500.0);
        let after_cut = std::fs::read(s.file()).unwrap();
        s.key(Key::C);
        s.clicks(&[(520.0, 540.0), (560.0, 560.0)]);
        s.key_with(Modifiers::CTRL, Key::Z);
        assert_eq!(s.h.state().drawing.points.len(), 1);
        assert_eq!(std::fs::read(s.file()).unwrap(), after_cut);
        // with nothing being drawn Ctrl+Z undoes the edit again
        s.key(Key::Escape);
        s.key_with(Modifiers::CTRL, Key::Z);
        assert_no_edits(&s.saved());
    }

    #[test]
    fn space_with_one_point_draws_nothing() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::C);
        s.click(520.0, 540.0);
        s.key(Key::Space);
        assert!(!s.file().exists());
        assert_eq!(s.h.state().drawing.points.len(), 1, "the point stays");
    }

    #[test]
    fn esc_discards_the_line() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::C);
        s.clicks(&[(520.0, 540.0), (560.0, 560.0)]);
        s.key(Key::Escape);
        assert_eq!(s.h.state().drawing.points.len(), 0);
        assert!(!s.file().exists());
    }

    #[test]
    fn right_click_and_double_click_finish() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::C);
        s.clicks(&[(520.0, 540.0), (560.0, 560.0)]);
        s.send(&[ViewEvent::SecondaryClick {
            at: at(560.0, 560.0),
            modifiers: Modifiers::NONE,
            on: Pointed::flat(at(560.0, 560.0)),
        }]);
        assert_eq!(s.saved().ways.len(), 1);
        // a double click comes as two clicks and the double click; the doubled point is one point
        s.send(&[
            ViewEvent::Click {
                at: at(520.0, 570.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(520.0, 570.0)),
            },
            ViewEvent::Click {
                at: at(580.0, 590.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(580.0, 590.0)),
            },
            ViewEvent::Click {
                at: at(580.0, 590.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(580.0, 590.0)),
            },
            ViewEvent::DoubleClick {
                at: at(580.0, 590.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(580.0, 590.0)),
            },
        ]);
        let saved = s.saved();
        assert_eq!(saved.ways.len(), 2);
        assert_eq!(saved.ways[1].nodes.len(), 2);
    }

    #[test]
    fn cut_splits_a_way_in_one_undo_step() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::R);
        assert_eq!(s.h.state().tool, ToolId::CUT);
        s.click(600.0, 500.0);
        let saved = s.saved();
        assert_eq!(saved.ways.len(), 2);
        let first = saved
            .ways
            .iter()
            .find(|w| w.id == ElementId::Osm(7))
            .unwrap();
        assert_eq!(first.action, WayAction::Modify);
        assert_eq!(first.nodes, osm(&[700, 701, 702]));
        let second = saved.ways.iter().find(|w| w.id.is_user()).unwrap();
        assert_eq!(second.action, WayAction::Add);
        assert_eq!(second.nodes, osm(&[702, 703, 704]));
        assert_eq!(tag(second, "highway"), Some("residential"));
        assert_eq!(s.session().source.ways.ways.len(), 4);
        s.key_with(Modifiers::CTRL, Key::Z);
        assert_no_edits(&s.saved());
        assert_eq!(s.session().source.ways.ways.len(), 3);
    }

    /// A drawn way of four nodes, clear of the fixture ways.
    fn draw_four(s: &mut Setup) {
        s.pick_class("Secondary");
        s.clicks(&[
            (520.0, 540.0),
            (540.0, 560.0),
            (560.0, 540.0),
            (580.0, 560.0),
        ]);
        s.key(Key::Space);
        assert_eq!(s.saved().nodes.len(), 4);
    }

    fn every_node_has_an_edit(saved: &WayEdits) {
        for way in &saved.ways {
            for node in way.nodes.iter().filter(|n| n.is_user()) {
                assert!(saved.nodes.iter().any(|n| n.id == *node), "{node:?}");
            }
        }
        for node in &saved.nodes {
            assert!(saved.ways.iter().any(|w| w.nodes.contains(&node.id)));
        }
    }

    #[test]
    fn cutting_a_drawn_way_keeps_the_nodes_of_both_parts() {
        let mut s = setup(false);
        s.roads();
        draw_four(&mut s);
        s.key(Key::R);
        s.click(540.0, 560.0);
        let saved = s.saved();
        assert_eq!(saved.ways.len(), 2);
        assert_eq!(saved.nodes.len(), 4);
        every_node_has_an_edit(&saved);
    }

    #[test]
    fn a_bridge_on_a_drawn_way_keeps_all_nodes() {
        let mut s = setup(false);
        s.roads();
        draw_four(&mut s);
        s.key_with(Modifiers::SHIFT, Key::T);
        s.clicks(&[(540.0, 560.0), (560.0, 540.0)]);
        let saved = s.saved();
        assert_eq!(saved.ways.len(), 3);
        assert_eq!(saved.nodes.len(), 4);
        every_node_has_an_edit(&saved);
    }

    #[test]
    fn an_edit_that_drops_a_node_from_a_drawn_way_prunes_it() {
        let mut s = setup(false);
        s.roads();
        draw_four(&mut s);
        let way = s.saved().ways[0].clone();
        let original = s.session().original(way.id.raw().unwrap()).unwrap().clone();
        let kept = vec![way.nodes[0], way.nodes[1], way.nodes[3]];
        s.h.state_mut()
            .edit_way(|edits, _| edits.modify_way(&original, way.tags.clone(), kept, By::User))
            .unwrap();
        assert_eq!(s.saved().nodes.len(), 3);
    }

    #[test]
    fn cut_at_an_end_node_does_nothing() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::R);
        s.click(500.0, 500.0);
        assert!(!s.file().exists());
    }

    #[test]
    fn join_with_the_same_tags_makes_one_way() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::T);
        assert_eq!(s.h.state().tool, ToolId::JOIN);
        s.clicks(&[(700.0, 500.0), (710.0, 500.0)]);
        let saved = s.saved();
        let joined = saved
            .ways
            .iter()
            .find(|w| w.id == ElementId::Osm(7))
            .unwrap();
        assert_eq!(joined.action, WayAction::Modify);
        assert_eq!(joined.nodes, osm(&[700, 701, 702, 703, 704, 800, 801, 802]));
        let gone = saved
            .ways
            .iter()
            .find(|w| w.id == ElementId::Osm(8))
            .unwrap();
        assert_eq!(gone.action, WayAction::Delete);
        assert_eq!(s.session().source.ways.ways.len(), 2);
        s.key_with(Modifiers::CTRL, Key::Z);
        assert_no_edits(&s.saved());
    }

    #[test]
    fn join_with_other_tags_connects_the_ends() {
        let mut s = setup(false);
        let b = s.session().original(8).unwrap().clone();
        let tags = [("highway".to_string(), "track".to_string())].into();
        s.h.state_mut()
            .edit_way(|edits, _| edits.modify_way(&b, tags, osm(&[800, 801, 802]), By::User))
            .unwrap();
        s.roads();
        s.key(Key::T);
        s.clicks(&[(700.0, 500.0), (710.0, 500.0)]);
        let saved = s.saved();
        assert_eq!(
            saved.ways.len(),
            1,
            "both ways are kept, A is not even edited"
        );
        let second = &saved.ways[0];
        assert_eq!(second.id, ElementId::Osm(8));
        assert_eq!(second.action, WayAction::Modify);
        assert_eq!(second.nodes, osm(&[704, 801, 802]));
        assert_eq!(tag(second, "highway"), Some("track"));
        assert_eq!(s.session().source.ways.ways.len(), 3);
    }

    /// Way 8 changed to run through `nodes`, so that it shares nodes with way 7.
    fn reroute_eight(s: &mut Setup, nodes: &[i64]) {
        let b = s.session().original(8).unwrap().clone();
        let tags = b.tags.clone();
        s.h.state_mut()
            .edit_way(|edits, _| edits.modify_way(&b, tags, osm(nodes), By::User))
            .unwrap();
    }

    #[test]
    fn join_two_ways_that_share_an_end() {
        let mut s = setup(false);
        reroute_eight(&mut s, &[704, 801, 802]);
        s.roads();
        s.key(Key::T);
        s.clicks(&[(700.0, 500.0), (700.0, 500.0)]);
        let saved = s.saved();
        let joined = saved
            .ways
            .iter()
            .find(|w| w.id == ElementId::Osm(7))
            .expect("way 7 is the joined road");
        assert_eq!(joined.nodes, osm(&[700, 701, 702, 703, 704, 801, 802]));
        let gone = saved
            .ways
            .iter()
            .find(|w| w.id == ElementId::Osm(8))
            .unwrap();
        assert_eq!(gone.action, WayAction::Delete);
        assert_eq!(s.session().source.ways.ways.len(), 2);
    }

    #[test]
    fn cut_through_a_t_junction() {
        let mut s = setup(false);
        // way 8 ends on the inner node 702 of way 7
        reroute_eight(&mut s, &[800, 801, 702]);
        s.roads();
        s.key(Key::R);
        s.click(600.0, 500.0);
        let saved = s.saved();
        let cut = saved
            .ways
            .iter()
            .find(|w| w.id == ElementId::Osm(7))
            .expect("way 7 is cut");
        assert_eq!(cut.nodes, osm(&[700, 701, 702]));
        let rest = saved.ways.iter().find(|w| w.id.is_user()).unwrap();
        assert_eq!(rest.nodes, osm(&[702, 703, 704]));
    }

    #[test]
    fn bridge_from_a_junction_node() {
        let mut s = setup(false);
        // way 8 ends on the end node 704 of way 7 and has the higher id
        reroute_eight(&mut s, &[704, 801, 802]);
        s.roads();
        s.key_with(Modifiers::SHIFT, Key::T);
        s.clicks(&[(500.0, 500.0), (700.0, 500.0)]);
        let saved = s.saved();
        let bridge = saved
            .ways
            .iter()
            .find(|w| tag(w, "bridge") == Some("yes"))
            .expect("the bridge was made on way 7");
        assert_eq!(bridge.nodes, osm(&[700, 701, 702, 703, 704]));
    }

    #[test]
    fn bridge_at_a_junction_takes_the_road_under_the_pointer() {
        let mut s = setup(false);
        // way 8 starts at the end node 704 of way 7
        reroute_eight(&mut s, &[704, 801, 802]);
        s.roads();
        s.key_with(Modifiers::SHIFT, Key::T);
        hover(&mut s, 730.0, 500.0); // on way 8, off the node
        s.click(700.0, 500.0);
        assert_eq!(s.h.state().pending.first_click(), Some((704, 8)));
    }

    #[test]
    fn join_at_a_junction_starts_on_the_road_under_the_pointer() {
        let mut s = setup(false);
        // way 8 starts at the end node 704 of way 7
        reroute_eight(&mut s, &[704, 801, 802]);
        s.roads();
        s.key(Key::T);
        hover(&mut s, 730.0, 500.0);
        s.click(700.0, 500.0);
        assert_eq!(s.h.state().pending.first_click(), Some((704, 8)));
    }

    fn handles(s: &Setup) -> usize {
        s.h.state()
            .overlay_shapes()
            .iter()
            .filter(|shape| matches!(shape, crate::gui::edit::overlay::OverlayShape::Handle(_)))
            .count()
    }

    fn hover(s: &mut Setup, x: f64, y: f64) {
        s.send(&[ViewEvent::Hover {
            at: at(x, y),
            on: Pointed::flat(at(x, y)),
        }]);
    }

    #[test]
    fn the_node_tools_show_the_nodes_of_the_road_under_the_pointer() {
        let mut s = setup(false);
        s.roads();
        for (modifiers, key, shown) in [
            (Modifiers::NONE, Key::G, 5),
            (Modifiers::NONE, Key::R, 5),
            (Modifiers::SHIFT, Key::T, 5),
            (Modifiers::NONE, Key::T, 2),
        ] {
            s.key_with(modifiers, key);
            assert_eq!(handles(&s), 0, "no handles away from the roads");
            hover(&mut s, 575.0, 500.0);
            assert_eq!(handles(&s), shown, "{key:?}");
            hover(&mut s, 575.0, 530.0);
            assert_eq!(handles(&s), 0, "the pointer left the road");
        }
        // the pointer leaves the map
        s.key(Key::G);
        hover(&mut s, 575.0, 500.0);
        s.send(&[ViewEvent::Left]);
        assert_eq!(handles(&s), 0);
        // the other tools show none
        s.key(Key::C);
        hover(&mut s, 575.0, 500.0);
        assert_eq!(handles(&s), 0);
    }

    #[test]
    fn join_ignores_an_inner_node() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::T);
        s.clicks(&[(600.0, 500.0), (710.0, 500.0)]);
        assert!(!s.file().exists());
    }

    #[test]
    fn bridge_splits_out_the_part_and_tags_it() {
        let mut s = setup(false);
        s.roads();
        s.key_with(Modifiers::SHIFT, Key::T);
        assert_eq!(s.h.state().tool, ToolId::BRIDGE);
        s.clicks(&[(550.0, 500.0), (650.0, 500.0)]);
        let saved = s.saved();
        assert_eq!(saved.ways.len(), 3);
        let before = saved
            .ways
            .iter()
            .find(|w| w.id == ElementId::Osm(7))
            .unwrap();
        assert_eq!(before.nodes, osm(&[700, 701]));
        assert_eq!(tag(before, "bridge"), None);
        let added: Vec<_> = saved.ways.iter().filter(|w| w.id.is_user()).collect();
        assert_eq!(added.len(), 2);
        let bridge = added.iter().find(|w| tag(w, "bridge").is_some()).unwrap();
        assert_eq!(bridge.nodes, osm(&[701, 702, 703]));
        assert_eq!(tag(bridge, "bridge"), Some("yes"));
        assert_eq!(tag(bridge, "layer"), Some("1"));
        let after = added.iter().find(|w| tag(w, "bridge").is_none()).unwrap();
        assert_eq!(after.nodes, osm(&[703, 704]));
        s.key_with(Modifiers::CTRL, Key::Z);
        assert_no_edits(&s.saved());
    }

    #[test]
    fn bridge_on_a_bridge_untags_it() {
        let mut s = setup(false);
        s.roads();
        s.key_with(Modifiers::SHIFT, Key::T);
        s.clicks(&[(550.0, 500.0), (650.0, 500.0)]);
        // a node inside the bridge: one click
        s.click(600.0, 500.0);
        let saved = s.saved();
        let bridge = saved
            .ways
            .iter()
            .find(|w| w.nodes == osm(&[701, 702, 703]))
            .unwrap();
        assert_eq!(tag(bridge, "bridge"), None);
        assert_eq!(tag(bridge, "layer"), None);
        assert_eq!(tag(bridge, "highway"), Some("residential"));
    }

    #[test]
    fn delete_removes_the_selected_way() {
        let mut s = setup(false);
        s.roads();
        s.click(525.0, 500.0); // Select: a way
        assert!(s.h.state().selection.is_some());
        s.key(Key::X);
        let saved = s.saved();
        assert_eq!(saved.ways.len(), 1);
        assert_eq!(saved.ways[0].id, ElementId::Osm(7));
        assert_eq!(saved.ways[0].action, WayAction::Delete);
        assert!(s.session().way(7).is_none());
        assert!(s.h.state().selection.is_none());
        s.key_with(Modifiers::CTRL, Key::Z);
        assert!(s.session().way(7).is_some());
    }

    #[test]
    fn a_road_that_is_gone_is_not_selected() {
        let mut s = setup(false);
        s.roads();
        // cut way 7, select the new way, take the cut back
        s.key(Key::R);
        s.click(600.0, 500.0);
        s.key(Key::Escape);
        s.click(650.0, 500.0);
        let picked = match s
            .h
            .state()
            .selection
            .as_ref()
            .and_then(|x| x.target.clone())
        {
            Some(crate::gui::edit::hit::Target::Node { way, .. }) => way,
            other => panic!("the new way is picked: {other:?}"),
        };
        assert!(picked >= USER_ID_BASE, "{picked}");
        s.key_with(Modifiers::CTRL, Key::Z);
        assert!(s.session().way(picked).is_none());
        assert!(s.h.state().selection.is_none(), "the picked road is gone");
        // a deleted road too
        s.key(Key::Escape);
        s.click(525.0, 600.0);
        assert!(s.h.state().selection.is_some());
        let c = s.session().original(9).unwrap().clone();
        s.h.state_mut()
            .edit_way(|edits, _| edits.delete_way(&c, By::User))
            .unwrap();
        assert!(s.h.state().selection.is_none());
    }

    #[test]
    fn the_delete_key_deletes_too() {
        let mut s = setup(false);
        s.roads();
        s.click(525.0, 600.0);
        s.key(Key::Delete);
        assert_eq!(s.saved().ways[0].id, ElementId::Osm(9));
    }

    #[test]
    fn delete_takes_a_drawn_node_out() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::C);
        s.clicks(&[(520.0, 540.0), (560.0, 560.0), (600.0, 540.0)]);
        s.key(Key::Space);
        s.key(Key::Escape); // back to Select
        assert_eq!(s.h.state().tool, ToolId::SELECT);
        s.click(560.0, 560.0);
        s.key(Key::X);
        let saved = s.saved();
        assert_eq!(saved.ways.len(), 1);
        assert_eq!(saved.ways[0].nodes.len(), 2);
        // a way left with one node is deleted
        s.click(520.0, 540.0);
        s.key(Key::X);
        let saved = s.saved();
        assert!(saved.ways.is_empty(), "{saved:?}");
        assert_eq!(saved.nodes.len(), 0);
    }

    #[test]
    fn an_osm_node_is_not_deleted() {
        let mut s = setup(false);
        s.roads();
        s.click(550.0, 500.0);
        s.key(Key::X);
        assert!(!s.file().exists());
        assert!(s.session().way(7).is_some());
    }

    #[test]
    fn delete_does_nothing_without_a_selection() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::X);
        assert!(!s.file().exists());
    }

    #[test]
    fn a_click_on_nothing_changes_nothing() {
        let mut s = setup(false);
        s.roads();
        // an edit first, so that there is a file, a stamp and an undo step
        s.key(Key::R);
        s.click(550.0, 500.0);
        let bytes = std::fs::read(s.file()).unwrap();
        let stamp = std::fs::metadata(s.file()).unwrap().modified().unwrap();
        let ways = s.session().source.ways.ways.len();
        let status = s.h.state().status_text();
        for (modifiers, key, name) in [
            (Modifiers::NONE, Key::R, "Cut"),
            (Modifiers::NONE, Key::T, "Join"),
            (Modifiers::SHIFT, Key::T, "Bridge"),
            (Modifiers::NONE, Key::G, "Move"),
        ] {
            s.key_with(modifiers, key);
            let tool_status = s.h.state().status_text();
            assert!(tool_status.starts_with(name), "{tool_status}");
            s.send(&[
                ViewEvent::Press {
                    at: at(1.0e5, 1.0e5),
                    modifiers: Modifiers::NONE,
                    on: Pointed::flat(at(1.0e5, 1.0e5)),
                },
                ViewEvent::Release {
                    at: at(1.0e5, 1.0e5),
                    modifiers: Modifiers::NONE,
                    on: Pointed::flat(at(1.0e5, 1.0e5)),
                },
            ]);
            s.click(1.0e5, 1.0e5);
            s.click(1.0e5, 1.0e5);
            assert_eq!(std::fs::read(s.file()).unwrap(), bytes);
            assert_eq!(
                std::fs::metadata(s.file()).unwrap().modified().unwrap(),
                stamp
            );
            assert_eq!(s.session().source.ways.ways.len(), ways);
            assert_eq!(s.h.state().status_text(), tool_status);
        }
        assert!(
            status.starts_with("Cut"),
            "the status line still names the tool: {status}"
        );
        assert!(
            s.h.query_by_label("● Edited: press Ctrl+R to rebuild.")
                .is_some()
        );
        // one undo step is all there is
        s.key(Key::Escape);
        s.key_with(Modifiers::CTRL, Key::Z);
        assert_no_edits(&s.saved());
        assert!(!s.session().can_undo());
    }

    #[test]
    fn the_roads_tools_work_from_another_level() {
        let mut s = setup(true);
        s.h.key_press(Key::Num6);
        s.h.run_steps(3);
        assert_eq!(s.h.state().panel.active, Level::Buildings);
        s.h.get_by_label("Everything").click();
        s.h.run_steps(3);
        s.h.state_mut().palette.search = "secondary".to_string();
        s.h.run_steps(3);
        s.pick_class("Secondary");
        assert_eq!(s.h.state().panel.active, Level::Buildings);
        assert_eq!(s.h.state().item_level, Some(Level::Roads));
        assert_eq!(s.h.state().tool, ToolId::LINE);
        assert!(
            s.h.query_by_label("C Draw").is_some(),
            "the rail lists Draw"
        );
        s.clicks(&[(520.0, 540.0), (560.0, 560.0), (600.0, 540.0)]);
        s.key(Key::Space);
        let saved = s.saved();
        assert_eq!(saved.ways.len(), 1);
        assert_eq!(tag(&saved.ways[0], "highway"), Some("secondary"));
        assert!(saved.ways[0].id.raw().unwrap() >= USER_ID_BASE);
    }

    // ---- the properties of a selected way ----

    use crate::gui::edit::properties::{WayChange, class_label, class_of, origin_line, way_title};

    fn tags_of(s: &Setup, raw: i64) -> std::collections::BTreeMap<String, String> {
        s.session().way(raw).unwrap().tags.clone()
    }

    #[test]
    fn the_origin_line_says_where_a_way_came_from() {
        assert_eq!(origin_line(Origin::Osm, 8421), "OSM way 8421, unchanged");
        assert_eq!(
            origin_line(Origin::EditedOsm, 8421),
            "OSM way 8421, edited by you"
        );
        assert_eq!(origin_line(Origin::Drawn, USER_ID_BASE), "Drawn by you");
        // the picked way says the same
        let mut s = setup(false);
        s.roads();
        s.click(525.0, 500.0);
        let selection = s.h.state().selection.clone().unwrap();
        assert_eq!(selection.origin.as_deref(), Some("OSM way 7, unchanged"));
    }

    #[test]
    fn changing_the_class_retags_the_way() {
        let mut s = setup(false);
        let app = s.h.state_mut();
        app.change_way(7, &WayChange::Class("secondary")).unwrap();
        app.change_way(7, &WayChange::Surface(Some("asphalt")))
            .unwrap();
        app.change_way(7, &WayChange::Class("track2")).unwrap();
        let saved = s.saved();
        let way = saved
            .ways
            .iter()
            .find(|w| w.id == ElementId::Osm(7))
            .unwrap();
        assert_eq!(tag(way, "highway"), Some("track"));
        assert_eq!(tag(way, "tracktype"), Some("grade2"));
        assert_eq!(tag(way, "surface"), Some("asphalt"));
        // and back: the track type goes with the old class
        s.h.state_mut()
            .change_way(7, &WayChange::Class("primary"))
            .unwrap();
        let tags = tags_of(&s, 7);
        assert_eq!(tags.get("highway").map(String::as_str), Some("primary"));
        assert!(!tags.contains_key("tracktype"));
        assert_eq!(way_title(&tags), "Primary");
    }

    #[test]
    fn keep_and_plan_are_switches() {
        let mut s = setup(false);
        let app = s.h.state_mut();
        app.change_way(7, &WayChange::Keep(true)).unwrap();
        app.change_way(7, &WayChange::Keep(false)).unwrap();
        app.change_way(7, &WayChange::Plan(true)).unwrap();
        let saved = s.saved();
        let way = &saved.ways[0];
        assert_eq!(tag(way, "naves:keep"), Some("no"));
        assert_eq!(tag(way, "naves:plan"), Some("yes"));
        s.h.state_mut()
            .change_way(7, &WayChange::Plan(false))
            .unwrap();
        assert!(!tags_of(&s, 7).contains_key("naves:plan"));
    }

    #[test]
    fn bridge_layer_and_surface_write_their_tags() {
        let mut s = setup(false);
        let app = s.h.state_mut();
        app.change_way(7, &WayChange::Bridge(true)).unwrap();
        let tags = tags_of(&s, 7);
        assert_eq!(tags.get("bridge").map(String::as_str), Some("yes"));
        assert_eq!(tags.get("layer").map(String::as_str), Some("1"));
        let app = s.h.state_mut();
        app.change_way(7, &WayChange::Layer(9)).unwrap();
        assert_eq!(tags_of(&s, 7).get("layer").map(String::as_str), Some("5"));
        let app = s.h.state_mut();
        app.change_way(7, &WayChange::Bridge(false)).unwrap();
        assert!(
            !tags_of(&s, 7).contains_key("layer"),
            "unticking Bridge ends the layer like the Bridge tool"
        );
        let app = s.h.state_mut();
        app.change_way(7, &WayChange::Layer(0)).unwrap();
        let tags = tags_of(&s, 7);
        assert!(!tags.contains_key("layer") && !tags.contains_key("bridge"));
        s.h.state_mut()
            .change_way(7, &WayChange::Surface(Some("gravel")))
            .unwrap();
        s.h.state_mut()
            .change_way(7, &WayChange::Surface(None))
            .unwrap();
        assert!(!tags_of(&s, 7).contains_key("surface"));
    }

    #[test]
    fn reset_to_osm_removes_the_edit() {
        let mut s = setup(false);
        s.h.state_mut()
            .change_way(7, &WayChange::Class("track2"))
            .unwrap();
        assert_eq!(s.session().origin(7), Origin::EditedOsm);
        s.h.state_mut().change_way(7, &WayChange::Reset).unwrap();
        assert_no_edits(&s.saved());
        assert_eq!(s.session().origin(7), Origin::Osm);
        assert_eq!(
            origin_line(s.session().origin(7), 7),
            "OSM way 7, unchanged"
        );
        s.key_with(Modifiers::CTRL, Key::Z);
        assert_eq!(s.session().origin(7), Origin::EditedOsm, "one undo step");
    }

    #[test]
    fn reset_to_osm_puts_the_moved_nodes_back() {
        let mut s = setup(false);
        s.roads();
        s.key(Key::G);
        s.send(&[
            ViewEvent::Press {
                at: at(550.0, 500.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(550.0, 500.0)),
            },
            ViewEvent::Release {
                at: at(552.0, 530.0),
                modifiers: Modifiers::NONE,
                on: Pointed::flat(at(552.0, 530.0)),
            },
        ]);
        assert_eq!(s.session().origin(7), Origin::EditedOsm);
        s.h.state_mut().change_way(7, &WayChange::Reset).unwrap();
        assert_no_edits(&s.saved());
        assert_eq!(s.session().origin(7), Origin::Osm);
        s.key_with(Modifiers::CTRL, Key::Z);
        assert_eq!(s.session().origin(7), Origin::EditedOsm, "one undo step");
    }

    #[test]
    fn an_unknown_highway_is_shown_as_other() {
        let tags = [("highway".to_string(), "cycleway".to_string())].into();
        assert!(class_of(&tags).is_none());
        assert_eq!(class_label(&tags), "Other: highway=cycleway");
        assert_eq!(way_title(&tags), "Road");
        let tags = [
            ("highway".to_string(), "track".to_string()),
            ("tracktype".to_string(), "grade3".to_string()),
        ]
        .into();
        assert_eq!(class_label(&tags), "Track, grade 3");
    }
}

#[test]
fn one_drag_of_the_layer_is_one_change() {
    use crate::gui::edit::fixture::session as fixture_session;
    use crate::gui::edit::properties::{WayChange, way_properties};
    use egui::accesskit::Role;

    let way: &[(f64, f64)] = &[(500.0, 500.0), (600.0, 500.0)];
    let state = (fixture_session(&[(7, way)]), Vec::<WayChange>::new());
    let mut h = Harness::builder()
        .with_size((300.0, 400.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, (session, changes): &mut (EditSession, Vec<WayChange>)| {
                if let Some(change) = way_properties(ui, session, 7, None) {
                    changes.push(change);
                }
            },
            state,
        );
    h.run_steps(3);
    let rect = h.get_by_role(Role::SpinButton).rect();
    let start = rect.center();
    h.hover_at(start);
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    // three steps of the value, moved a few pixels at a time
    for dx in [10.0, 20.0, 40.0, 60.0] {
        h.hover_at(start + egui::vec2(dx, 0.0));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton {
        pos: start + egui::vec2(60.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    let changes = &h.state().1;
    assert_eq!(changes, &[WayChange::Layer(3)], "{changes:?}");
}

#[test]
fn the_way_properties_have_names() {
    use crate::gui::edit::fixture::session as fixture_session;
    use crate::gui::edit::properties::way_properties;

    let way: &[(f64, f64)] = &[(500.0, 500.0), (600.0, 500.0)];
    let mut h = Harness::builder().with_size((300.0, 400.0)).build_ui_state(
        |ui, session: &mut EditSession| {
            way_properties(ui, session, 7, None);
        },
        fixture_session(&[(7, way)]),
    );
    h.run_steps(3);
    for name in [
        "Class",
        "Surface",
        "Layer",
        "Bridge",
        "Keep as drawn",
        "Let road planning route it",
        "Shape the ground to fit",
    ] {
        assert_eq!(
            h.query_all_by_label(name).count(),
            1,
            "{name} names exactly one widget"
        );
    }
}

#[test]
fn the_source_is_shared_and_an_edit_leaves_a_handed_out_copy_alone() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    let before = session.source_arc();
    assert!(std::sync::Arc::ptr_eq(&before, &session.source));
    let way = first_way(&session);
    let value = session
        .apply(&dir, |edits, _| {
            edits.ways.delete_way(&way, By::User).map(|()| 7)
        })
        .unwrap();
    assert_eq!(value, 7, "apply returns the op value");
    assert!(
        before.edits.ways.is_empty(),
        "the handed-out copy is unchanged"
    );
    assert_eq!(session.source.edits.ways.len(), 1);
    assert!(!std::sync::Arc::ptr_eq(&before, &session.source));
}

#[test]
fn changed_bounds_cover_moved_added_and_deleted_ways() {
    use crate::gui::edit::changed_bounds;
    use crate::gui::edit::fixture::session as fixture_session;

    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    // the first way is left alone: it would widen every box below if unchanged ways counted
    let mut s = fixture_session(&[
        (1, &[(100.0, 100.0), (150.0, 100.0)]),
        (2, &[(500.0, 500.0), (600.0, 500.0)]),
        (3, &[(300.0, 300.0), (350.0, 300.0)]),
    ]);
    let before = s.projected().to_vec();
    assert_eq!(
        changed_bounds(&before, s.projected()),
        None,
        "nothing changed: nothing to frame"
    );

    // a moved node: the box covers where the node was and where it is
    let osm_at = s.source.extract.ways[1].points[1];
    let (lat, lon) = s.source.frame.to_geo(600.0, 560.0).unwrap();
    s.apply_ways(dir, |edits, _| {
        edits.move_node(ElementId::Osm(201), lat, lon, Some(osm_at), By::User)
    })
    .unwrap();
    let moved = changed_bounds(&before, s.projected()).expect("the moved way is framed");
    assert_close(moved.x0, 500.0);
    assert_close(moved.y0, 500.0);
    assert_close(moved.x1, 600.0);
    assert_close(moved.y1, 560.0);
    // unchanged ways are not in it: way 1 is at 100 to 150, way 3 at 300 to 350
    assert!(moved.x0 > 200.0, "{moved:?} holds no unchanged way");

    // a deleted way: its place as it was
    let before = s.projected().to_vec();
    let way = s.original(3).unwrap().clone();
    s.apply_ways(dir, |edits, _| edits.delete_way(&way, By::User))
        .unwrap();
    let deleted = changed_bounds(&before, s.projected()).expect("the deleted way is framed");
    assert_close(deleted.x0, 300.0);
    assert_close(deleted.y0, 300.0);
    assert_close(deleted.x1, 350.0);
    assert_close(deleted.y1, 300.0);

    // an added way: its own place
    let before = s.projected().to_vec();
    s.apply_ways(dir, |edits, source| {
        let tags = [("highway".to_string(), "track".to_string())].into();
        let mut nodes = Vec::new();
        for (x, y) in [(800.0, 800.0), (850.0, 800.0)] {
            let (lat, lon) = source.frame.to_geo(x, y).unwrap();
            nodes.push(edits.new_node(lat, lon, By::User)?);
        }
        edits.add_way(tags, nodes, By::User).map(|_| ())
    })
    .unwrap();
    let added = changed_bounds(&before, s.projected()).expect("the added way is framed");
    assert_close(added.x0, 800.0);
    assert_close(added.y0, 800.0);
    assert_close(added.x1, 850.0);
    assert_close(added.y1, 800.0);
}

/// The box of a place that went through the projection: within a millimetre.
fn assert_close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-3, "{got} is not {want}");
}

#[test]
fn step_ids_count_up_and_survive_redo() {
    use crate::gui::edit::StepId;
    use crate::gui::edit::fixture::session as fixture_session;

    /// Deletes the way `raw` as the user: one step. Answers the id the step got.
    fn delete_and_step(session: &mut EditSession, dir: &Path, raw: i64) -> StepId {
        let way = session.original(raw).unwrap().clone();
        session
            .apply_ways(dir, |edits, _| edits.delete_way(&way, By::User))
            .unwrap();
        session.last_step().expect("an edit is a step")
    }

    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let mut s = fixture_session(&[
        (1, &[(100.0, 100.0), (150.0, 100.0)]),
        (2, &[(500.0, 500.0), (600.0, 500.0)]),
        (3, &[(300.0, 300.0), (350.0, 300.0)]),
    ]);
    assert_eq!(s.last_step(), None, "nothing to undo yet");

    let first = delete_and_step(&mut s, dir, 1);
    let second = delete_and_step(&mut s, dir, 2);
    assert!(second > first, "ids count up: {second:?} after {first:?}");

    // an undo takes the step off the stack; a redo puts it back with the id it had
    assert_eq!(s.undo(dir), Ok(true));
    assert_eq!(s.last_step(), Some(first));
    assert_eq!(s.redo(dir), Ok(true));
    assert_eq!(s.last_step(), Some(second), "a redo keeps the step's id");

    // an edit after an undo is a new step, never an id that was handed out
    assert_eq!(s.undo(dir), Ok(true));
    assert_eq!(s.last_step(), Some(first));
    let third = delete_and_step(&mut s, dir, 3);
    assert!(third > second, "a new step after an undo: {third:?}");
    assert_ne!(third, second);

    // taking in what an agent left counts as a step too
    let taken = s.source.edits.clone();
    s.adopt(dir, Some(&taken), None, None, None);
    let fourth = s.last_step().expect("adopting is a step");
    assert!(
        fourth > third,
        "the adopted edits are a new step: {fourth:?}"
    );
}
