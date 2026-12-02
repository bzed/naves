// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The edit session holds the road and the terrain edits as one snapshot: one gesture is one undo step across
//! both files, a change made outside Náves is not overwritten, and the map previews terrain edits.

use naves_core::edits::{
    Attached, By, ElementId, Height, NewShape, ShapeKind, Stage, TerrainEdits, WayEdits,
};
use naves_core::heightmap::MapGeo;
use naves_core::osm::OsmWay;
use naves_core::surface::SurfaceClass;

use super::*;
use crate::gui::edit::{EditSession, EditState};
use crate::gui::worker::HeightmapState;

fn pad(frame: &MapGeo, attached: Option<ElementId>, offset: f64) -> NewShape {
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
        target: Some(Height::Offset(offset)),
        from: None,
        to: None,
        height_m: None,
        blend_m: 10.0,
        stage: Stage::Ground,
        attached: attached.map(Attached::Way),
        by: By::User,
    }
}

fn session(root: &Path) -> (EditSession, PathBuf) {
    let dir = with_roads(root);
    let project = Project::load(&dir).unwrap();
    let source = naves_export::generate::read_source(&dir, &project).unwrap();
    let mut session = EditSession::new(source);
    session.watch(&dir);
    (session, dir)
}

/// Draws a way with a pad attached to it; returns the way.
fn draw_with_pad(session: &mut EditSession, dir: &Path) -> OsmWay {
    let mut added = None;
    session
        .apply(dir, |snap, source| {
            let a = snap.ways.new_node(47.55, 12.97, By::User)?;
            let b = snap.ways.new_node(47.551, 12.97, By::User)?;
            let tags = [("highway".to_string(), "track".to_string())].into();
            let id = snap.ways.add_way(tags, vec![a, b], By::User)?;
            snap.terrain.add_shape(pad(&source.frame, Some(id), 5.0))?;
            added = Some(id);
            Ok(())
        })
        .unwrap();
    session
        .way(added.and_then(ElementId::raw).unwrap())
        .unwrap()
        .clone()
}

fn delete_with_shapes(session: &mut EditSession, dir: &Path, way: &OsmWay) -> Result<(), String> {
    session.apply(dir, |snap, _| {
        snap.ways.delete_way(way, By::User)?;
        snap.terrain
            .delete_attached(ElementId::from_raw(way.id).unwrap());
        Ok(())
    })
}

#[test]
fn undo_restores_a_way_and_its_shape() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    let way = draw_with_pad(&mut session, &dir);
    let ways = std::fs::read(dir.join("edits/ways.toml")).unwrap();
    let terrain = std::fs::read(dir.join("edits/terrain.toml")).unwrap();
    delete_with_shapes(&mut session, &dir, &way).unwrap();
    assert_eq!(WayEdits::load(&dir).unwrap().ways.len(), 0);
    assert_eq!(TerrainEdits::load(&dir).unwrap().shapes.len(), 0);
    assert!(session.undo(&dir).unwrap());
    assert_eq!(std::fs::read(dir.join("edits/ways.toml")).unwrap(), ways);
    assert_eq!(
        std::fs::read(dir.join("edits/terrain.toml")).unwrap(),
        terrain
    );
    assert!(session.way(way.id).is_some());
    assert!(session.redo(&dir).unwrap());
    assert_eq!(session.source.terrain.shapes.len(), 0);
}

#[test]
fn a_failed_second_save_restores_the_first_file() {
    let root = tempfile::tempdir().unwrap();
    let (mut session, dir) = session(root.path());
    let way = draw_with_pad(&mut session, &dir);
    let ways = std::fs::read(dir.join("edits/ways.toml")).unwrap();
    // the terrain file cannot be replaced: it is a directory now
    std::fs::remove_file(dir.join("edits/terrain.toml")).unwrap();
    std::fs::create_dir(dir.join("edits/terrain.toml")).unwrap();
    session.watch(&dir);
    let before = session.source.edits.clone();
    let error = delete_with_shapes(&mut session, &dir, &way).unwrap_err();
    assert!(error.starts_with("Could not save the edit: "), "{error}");
    assert_eq!(std::fs::read(dir.join("edits/ways.toml")).unwrap(), ways);
    assert_eq!(session.source.edits, before);
    assert!(session.way(way.id).is_some());
}

#[test]
fn an_outside_change_is_not_overwritten() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    super::edit::wait_for_the_session(&mut app);
    let way = app.edit.session().unwrap().source.extract.ways[0].clone();
    app.edit_way(|edits, _| edits.delete_way(&way, By::User))
        .unwrap();
    // somebody else removes the edit
    std::fs::write(dir.join("edits/ways.toml"), "").unwrap();
    let other = app.edit.session().unwrap().source.extract.ways[1].clone();
    let result = app.edit_way(|edits, _| edits.delete_way(&other, By::User));
    let error = result.unwrap_err();
    assert!(
        error.contains("edits/ways.toml was changed outside Náves; it is read again"),
        "{error}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("edits/ways.toml")).unwrap(),
        ""
    );
    assert!(matches!(app.edit, EditState::Loading));
    super::edit::wait_for_the_session(&mut app);
    assert_eq!(app.edit.session().unwrap().source.edits.ways.len(), 0);
    app.refresh_problems();
    assert!(
        app.problems
            .rows
            .iter()
            .any(|p| p.message.contains("edits/ways.toml was changed outside"))
    );
}

#[test]
fn a_terrain_edit_previews_on_the_map() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    super::edit::wait_for_the_session(&mut app);
    super::wait_for_the_job(&mut app);
    let before = {
        let HeightmapState::Ready(data) = &app.heightmap else {
            panic!("no heightmap");
        };
        f64::from(data.heightmap.sample(750.0, 750.0).height)
    };
    let frame = app.edit.session().unwrap().source.frame.clone();
    app.edit_terrain(|terrain, _| terrain.add_shape(pad(&frame, None, 30.0)).map(|_| ()))
        .unwrap();
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    loop {
        app.poll_background();
        let HeightmapState::Ready(data) = &app.heightmap else {
            panic!("no heightmap");
        };
        let dem = f64::from(data.dem.sample(750.0, 750.0).height);
        let shown = f64::from(data.heightmap.sample(750.0, 750.0).height);
        assert!((dem - before).abs() < 1e-3, "the DEM stays as it is");
        if (shown - dem - 30.0 * 2.0).abs() < 0.5 {
            break; // height scale 2.0 in the project
        }
        assert!(Instant::now() < deadline, "the preview did not arrive");
        std::thread::yield_now();
    }
}

/// The ground colours follow a terrain edit: the ground is decided from the heights, and a pad that steep turns the
/// procedural ground to rock in its soft edge.
#[test]
fn a_terrain_preview_paints_the_ground_again() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut app = app(root.path(), &dir);
    super::edit::wait_for_the_session(&mut app);
    super::wait_for_the_job(&mut app);
    // the pad's footprint (700 m to 800 m) and its soft edge, every metre
    let points: Vec<(f64, f64)> = (0..=130)
        .flat_map(|i| (0..=130).map(move |j| (685.0 + f64::from(i), 685.0 + f64::from(j))))
        .collect();
    let ground = |app: &NavesApp| -> Vec<SurfaceClass> {
        let HeightmapState::Ready(data) = &app.heightmap else {
            panic!("no heightmap");
        };
        points
            .iter()
            .map(|&(x, y)| data.surfaces.at(x, y))
            .collect()
    };
    let before = ground(&app);
    let frame = app.edit.session().unwrap().source.frame.clone();
    app.edit_terrain(|terrain, _| terrain.add_shape(pad(&frame, None, 30.0)).map(|_| ()))
        .unwrap();
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    loop {
        app.poll_background();
        let shown = ground(&app);
        if before.iter().zip(&shown).any(|(a, b)| a != b) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the ground did not follow the edit"
        );
        std::thread::yield_now();
    }
}

#[test]
fn a_damaged_terrain_file_leaves_the_map_on_the_dem() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    std::fs::create_dir_all(dir.join("edits")).unwrap();
    std::fs::write(dir.join("edits/terrain.toml"), "format = 99\n").unwrap();
    let mut app = app(root.path(), &dir);
    super::wait_for_the_job(&mut app);
    let deadline = Instant::now() + crate::gui::testing::HANG_GUARD;
    while matches!(app.edit, EditState::Loading) {
        assert!(Instant::now() < deadline, "timed out");
        app.poll_background();
        std::thread::yield_now();
    }
    let HeightmapState::Ready(data) = &app.heightmap else {
        panic!("the map must load");
    };
    assert_eq!(data.heightmap, data.dem);
    app.refresh_problems();
    assert!(
        app.problems
            .rows
            .iter()
            .any(|p| p.message.contains("terrain.toml")),
        "{:?}",
        app.problems
            .rows
            .iter()
            .map(|p| &p.message)
            .collect::<Vec<_>>()
    );
}
