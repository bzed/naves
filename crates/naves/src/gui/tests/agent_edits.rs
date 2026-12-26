// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The map edit rows of the chat: what an agent changed, where the place is, and the undo step that has it.

use naves_core::edits::{By, ObjectAction, ObjectEdit};
use naves_core::objects::ObjectId;
use naves_core::power::POWER_PRESET;
use naves_core::surface::SurfaceClass;
use serde_json::json;

use super::agent::{Agent, agent, json_of};
use super::objects::{STAND, inject_forest, inject_pole};
use super::*;
use crate::gui::conversation::Entry;
use crate::gui::edit::overlay::{LineStyle, OverlayShape};
use crate::gui::levels::Level;
use crate::mcp::editor::ViewRect;

/// The only map edit row of the chat: its label, its step and its place.
fn map_edit_row(a: &Agent) -> (String, crate::gui::edit::StepId, Option<ViewRect>) {
    let mut rows: Vec<(String, crate::gui::edit::StepId, Option<ViewRect>)> = a
        .app()
        .chat
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::MapEdit { label, step, at } => Some((label.clone(), *step, *at)),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 1, "one row per edit of the agent");
    rows.remove(0)
}

#[test]
fn an_agent_edit_adds_a_map_edit_row() {
    let mut a = agent(true);
    let (way, _) = a.roads();
    let id = way.id.to_string();
    // the line the editor shows, with its last point 20 m further north
    let mut line: Vec<[f64; 2]> = {
        let session = a.app().edit.session().unwrap();
        let projected = session
            .projected()
            .iter()
            .find(|w| w.id == way.id)
            .expect("the way is on the map");
        projected.points.iter().map(|&(_, p)| [p.x, p.y]).collect()
    };
    let last = line.last_mut().expect("a way has points");
    last[1] += 20.0;
    let changed = json_of(&a.call("road_modify", &json!({"id": id, "points": line})));
    assert_eq!(changed["id"], id);

    let (label, step, at) = map_edit_row(&a);
    assert_eq!(label, format!("Changed way {id}"));
    assert_eq!(
        Some(step),
        a.app().edit.session().unwrap().last_step(),
        "the row names the undo step the edit made"
    );
    let at = at.expect("a changed line has a place");
    // the box holds the line where it was and where it is now, and nothing else
    let now: Vec<[f64; 2]> = {
        let session = a.app().edit.session().unwrap();
        let projected = session
            .projected()
            .iter()
            .find(|w| w.id == way.id)
            .expect("the way is still on the map");
        projected.points.iter().map(|&(_, p)| [p.x, p.y]).collect()
    };
    let corners = line.iter().chain(now.iter());
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &[x, y] in corners {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    for (got, want) in [(at.x0, x0), (at.y0, y0), (at.x1, x1), (at.y1, y1)] {
        assert!((got - want).abs() < 1e-2, "{got} is not {want}: {at:?}");
    }

    // an edit the editor refuses is no change on the map and no row
    let refused = a.call(
        "road_modify",
        &json!({"id": "999999999", "tags": {"highway": "track"}}),
    );
    assert_eq!(refused.is_error, Some(true));
    let (label, again, _) = map_edit_row(&a);
    assert_eq!(label, format!("Changed way {id}"));
    assert_eq!(again, step, "the refused call left the newest edit alone");
    assert_eq!(a.app().edit.session().unwrap().last_step(), Some(step));
}

/// The rows of the chat's map edits, oldest first.
fn map_edit_rows(a: &Agent) -> Vec<(String, Option<ViewRect>)> {
    a.app()
        .chat
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::MapEdit { label, at, .. } => Some((label.clone(), *at)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_agent_terrain_edit_adds_a_row_without_a_place() {
    let mut a = agent(true);
    let args = json!({
        "tool": "raise",
        "points": [[700, 700], [720, 710]],
        "radius_m": 12.0,
        "strength": 1.5,
    });
    let added = json_of(&a.call("terrain_stroke_add", &args));
    assert_eq!(added["by"], "ai");

    let rows = map_edit_rows(&a);
    assert_eq!(rows.len(), 1, "one row for the agent's stroke: {rows:?}");
    let (label, at) = rows.first().expect("one row");
    assert_eq!(label, "Added a brush stroke");
    assert_eq!(*at, None, "the roads do not frame a terrain edit");
    assert!(
        a.app().edit.session().unwrap().last_step().is_some(),
        "the row names the undo step the edit made"
    );
}

#[test]
fn ground_stroke_add_through_editor() {
    let mut a = agent(true);
    let args = json!({
        "points": [[700, 700], [720, 700]],
        "radius_m": 8.0,
        "class": "tarmac",
        "edge_m": 0.0,
    });
    let added = json_of(&a.call("ground_stroke_add", &args));
    assert_eq!(added["by"], "ai");
    assert_eq!(added["class"], "tarmac");

    // the row of the chat, and the undo step it names
    let rows = map_edit_rows(&a);
    assert_eq!(rows.len(), 1, "one row for the agent's stroke: {rows:?}");
    let (label, at) = rows.first().expect("one row");
    assert_eq!(label, "Painted a ground stroke");
    assert_eq!(*at, None, "the roads do not frame a ground edit");
    let step = a.app().edit.session().unwrap().last_step();
    assert!(step.is_some(), "the row names the undo step the edit made");

    // the file has the stroke, and the map shows the class where it was painted
    assert_eq!(
        a.app().edit.session().unwrap().source.ground.strokes.len(),
        1
    );
    step_until(&mut a.h, |h| {
        h.state().job.is_none()
            && matches!(&h.state().heightmap, HeightmapState::Ready(data) if data.surfaces.at(710.0, 700.0) == SurfaceClass::Tarmac)
    });
    let HeightmapState::Ready(data) = &a.app().heightmap else {
        panic!("the map is not read");
    };
    assert_eq!(
        data.surfaces.at(710.0, 700.0),
        SurfaceClass::Tarmac,
        "the agent's stroke is on the ground of the editor"
    );

    // and Ctrl+Z takes it back out of the file and off the map
    a.app_mut().agent_undo(step.expect("a step"));
    assert_eq!(
        a.app().edit.session().unwrap().source.ground.strokes.len(),
        0
    );
    step_until(&mut a.h, |h| {
        h.state().job.is_none()
            && matches!(&h.state().heightmap, HeightmapState::Ready(data) if data.surfaces.at(710.0, 700.0) != SurfaceClass::Tarmac)
    });
}

#[test]
fn an_agent_object_edit_adds_a_row_without_a_place() {
    let mut a = agent(true);
    let args = json!({
        "model": "dz\\structures\\roads\\parts\\asf1_25.p3d",
        "point": [750, 750],
        "yaw_deg": 30,
    });
    let placed = json_of(&a.call("model_place", &args));
    let id = placed["id"].clone();
    {
        let rows = map_edit_rows(&a);
        assert_eq!(rows.len(), 1, "one row for the placed model: {rows:?}");
        let (label, at) = rows.first().expect("one row");
        assert_eq!(label, "Placed a model");
        assert_eq!(*at, None, "the roads do not frame a placed model");
    }

    // a refused tool call leaves the rows as they are
    let refused = a.call("object_delete", &json!({ "id": 999_999 }));
    assert_eq!(refused.is_error, Some(true));
    assert_eq!(map_edit_rows(&a).len(), 1, "the refused call added no row");

    // the delete of the model is a row of its own, and its step undoes it
    let step = a.app().edit.session().unwrap().last_step();
    let deleted = json_of(&a.call("object_delete", &json!({ "id": id })));
    assert_eq!(deleted["deleted"], id);
    let rows = map_edit_rows(&a);
    assert_eq!(rows.len(), 2, "the delete adds its own row: {rows:?}");
    let (label, at) = rows.last().expect("two rows");
    assert_eq!(
        label.as_str(),
        format!("Deleted object {}", id.as_u64().unwrap_or_default())
    );
    assert_eq!(*at, None);
    let last = a
        .app()
        .edit
        .session()
        .unwrap()
        .last_step()
        .expect("the delete is a step");
    assert_ne!(Some(last), step, "a new step for the delete");
    assert!(a.app_mut().agent_undo(last), "its row takes it back");
}

#[test]
fn go_to_frames_the_place() {
    let mut a = agent(true);
    step_until(&mut a.h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
    });

    // ten per cent around the place
    let at = ViewRect {
        x0: 400.0,
        y0: 400.0,
        x1: 460.0,
        y1: 440.0,
    };
    a.app_mut().agent_go_to(at);
    let seen = a.app().view_state().rect;
    assert!(
        seen.x0 <= 397.0 && seen.y0 <= 398.0 && seen.x1 >= 463.0 && seen.y1 >= 442.0,
        "the place is framed with a margin: {seen:?}"
    );

    // a small place is framed at least 50 m across
    let small = ViewRect {
        x0: 700.0,
        y0: 700.0,
        x1: 701.0,
        y1: 701.0,
    };
    a.app_mut().agent_go_to(small);
    let seen = a.app().view_state().rect;
    assert!(
        seen.x1 - seen.x0 >= 50.0 && seen.y1 - seen.y0 >= 50.0,
        "a small place is framed widely: {seen:?}"
    );
    assert!(
        (f64::midpoint(seen.x0, seen.x1) - 700.5).abs() < 1.0
            && (f64::midpoint(seen.y0, seen.y1) - 700.5).abs() < 1.0,
        "the place stays in the middle: {seen:?}"
    );
}

#[test]
fn undo_is_offered_only_for_the_last_step() {
    let mut a = agent(true);
    let (way, second) = a.roads();
    // the tags the way has before any edit (a session's ways carry the bookkeeping tags too)
    let before = {
        let session = a.app().edit.session().unwrap();
        session.way(way.id).unwrap().tags.clone()
    };
    // the agent changes the first way, then the user edits: two steps, the user's on top
    json_of(&a.call(
        "road_modify",
        &json!({"id": way.id.to_string(), "tags": {"highway": "track", "naves_test": "yes"}}),
    ));
    let (agent_step, edited) = {
        let session = a.app().edit.session().unwrap();
        let step = session.last_step().expect("the agent's edit is a step");
        (step, session.way(way.id).unwrap().tags.clone())
    };
    assert_ne!(edited, before, "the agent's edit changed the tags");
    a.app_mut()
        .edit_way(|edits, _| edits.delete_way(&second, By::User))
        .unwrap();
    let user_step = a
        .app()
        .edit
        .session()
        .unwrap()
        .last_step()
        .expect("the user's edit is a step");
    assert_ne!(user_step, agent_step);

    // the agent's step is not the newest: undo from its row does nothing
    assert!(
        !a.app_mut().agent_undo(agent_step),
        "the user's edit is not undone by a row"
    );
    let session = a.app().edit.session().unwrap();
    assert_eq!(session.last_step(), Some(user_step));
    assert_eq!(session.way(way.id).unwrap().tags, edited, "nothing moved");

    // after a Ctrl+Z the agent's step is the newest, and its row undoes it
    a.app_mut().undo();
    assert_eq!(
        a.app().edit.session().unwrap().last_step(),
        Some(agent_step)
    );
    assert!(a.app_mut().agent_undo(agent_step));
    let session = a.app().edit.session().unwrap();
    assert_eq!(session.way(way.id).unwrap().tags, before, "the way is back");
}

#[test]
fn the_highlight_is_drawn_on_every_level() {
    let mut a = agent(true);
    let at = ViewRect {
        x0: 100.0,
        y0: 200.0,
        x1: 300.0,
        y1: 260.0,
    };
    a.app_mut().chat_highlight = Some(at);
    for level in [Level::Terrain, Level::Roads] {
        a.app_mut().panel.active = level;
        let shapes = a.app().overlay_shapes();
        let lines: Vec<&OverlayShape> = shapes
            .iter()
            .filter(|s| {
                matches!(
                    s,
                    OverlayShape::Line {
                        style: LineStyle::Highlight,
                        ..
                    }
                )
            })
            .collect();
        assert_eq!(lines.len(), 1, "one outline on {level:?}");
        let OverlayShape::Line { points, .. } = lines[0] else {
            unreachable!("it is a line");
        };
        assert_eq!(points.len(), 5, "the outline is closed: {points:?}");
        let first = points.first().expect("five points");
        let last = points.last().expect("five points");
        assert!(
            first.x.total_cmp(&last.x).is_eq() && first.y.total_cmp(&last.y).is_eq(),
            "the last point closes the outline"
        );
        for point in &points[1..4] {
            let inside = (point.x - at.x0).abs() < 1e-9
                || (point.x - at.x1).abs() < 1e-9
                || (point.y - at.y0).abs() < 1e-9
                || (point.y - at.y1).abs() < 1e-9;
            assert!(inside, "{point:?} is a corner of {at:?}");
        }
    }

    // without a row under the pointer there is no outline
    a.app_mut().chat_highlight = None;
    assert!(
        !a.app().overlay_shapes().iter().any(|s| matches!(
            s,
            OverlayShape::Line {
                style: LineStyle::Highlight,
                ..
            }
        )),
        "the outline goes with the row"
    );
}

/// An agent moves, moves again, turns and moves a pole; each build in between holds it where it was put, facing its
/// lines, not as it was edited.
#[test]
fn an_agent_edits_a_pole_again_and_again() {
    let mut a = agent(true);
    let id = ObjectId {
        preset: POWER_PRESET.to_string(),
        feature: "way/10/after/5".to_string(),
        slot: 1,
    };
    let settle = |a: &mut Agent, at: (f64, f64), yaw: f64| {
        // an edit leaves the roads of the session outdated; the next build of them is the one to stand in for
        if a.app().edit.session().is_some_and(|s| s.dirty) {
            a.app_mut().regenerate();
        }
        step_until(&mut a.h, |h| {
            matches!(h.state().heightmap, HeightmapState::Ready(_))
                && !matches!(h.state().roads, RoadsState::Generating)
        });
        inject_pole(a.app_mut(), &id, at, yaw);
    };
    let entry = |a: &mut Agent| {
        let session = a.app().edit.session().unwrap();
        assert_eq!(session.source.objects.objects.len(), 1);
        session.source.objects.objects[0].clone()
    };
    let moved = |entry: &ObjectEdit| {
        let ObjectAction::Moved { at, yaw_deg } = entry.edit.clone() else {
            panic!("a move: {entry:?}");
        };
        (at, yaw_deg)
    };
    let name = id.to_string();
    settle(&mut a, (750.0, 750.0), 0.0);
    let args = json!({ "object": name, "action": "moved", "point": [756, 750] });
    let done = a.call("object_edit", &args);
    assert_ne!(done.is_error, Some(true), "{}", json_of(&done));
    let first = entry(&mut a);

    settle(&mut a, (756.0, 750.0), 1.36);
    let args = json!({ "object": name, "action": "moved", "point": [762, 750] });
    let done = a.call("object_edit", &args);
    assert_ne!(done.is_error, Some(true), "{}", json_of(&done));
    let second = entry(&mut a);
    assert_eq!(second.generated_at, first.generated_at);
    assert_eq!(second.generated_yaw_deg, 0.0);
    assert_eq!(
        moved(&second).1,
        0.0,
        "only moved: it goes on facing its lines"
    );

    settle(&mut a, (762.0, 750.0), 1.36);
    let args = json!({ "object": name, "action": "moved", "point": [762, 750], "yaw_deg": 30 });
    let done = a.call("object_edit", &args);
    assert_ne!(done.is_error, Some(true), "{}", json_of(&done));
    let turned = entry(&mut a);
    assert_eq!(turned.generated_at, first.generated_at);
    assert_eq!(turned.generated_yaw_deg, 0.0);
    assert_eq!(moved(&turned), (moved(&second).0, 30.0));

    settle(&mut a, (762.0, 750.0), 30_f64.to_radians());
    let args = json!({ "object": name, "action": "moved", "point": [768, 750] });
    let done = a.call("object_edit", &args);
    assert_ne!(done.is_error, Some(true), "{}", json_of(&done));
    let last = entry(&mut a);
    assert_eq!(last.generated_at, first.generated_at);
    assert_eq!(moved(&last).1, 30.0, "a turned pole stays turned");
}

/// `object_edit` knows the forest objects of the build. The editors of these tests run without
/// that stage, so the test puts one into the build the editor holds.
#[test]
fn an_agent_edits_a_forest_object() {
    let mut a = agent(true);
    let id = ObjectId {
        preset: naves_core::forestry::FOREST_PRESET.to_string(),
        feature: "way/70".to_string(),
        slot: 0,
    };
    step_until(&mut a.h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
            && !matches!(h.state().roads, RoadsState::Generating)
    });
    inject_forest(a.app_mut(), &id, (750.0, 750.0));
    let args = json!({ "object": id.to_string(), "action": "deleted" });
    let done = a.call("object_edit", &args);
    assert_ne!(done.is_error, Some(true), "{}", json_of(&done));
    let session = a.app().edit.session().unwrap();
    assert_eq!(session.source.objects.objects.len(), 1);
    assert_eq!(session.source.objects.objects[0].object, id);
    assert_eq!(session.source.objects.objects[0].generated_model, STAND);
}

/// `object_edit` knows the rocks of the build too.
#[test]
fn an_agent_edits_a_rock() {
    let mut a = agent(true);
    let id = ObjectId {
        preset: naves_core::rocks::ROCK_PRESET.to_string(),
        feature: "stone:23:23".to_string(),
        slot: 0,
    };
    step_until(&mut a.h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
            && !matches!(h.state().roads, RoadsState::Generating)
    });
    let mut changed = (*a.app().generated_roads().unwrap()).clone();
    changed
        .rocks
        .objects
        .push(naves_core::objects::PlacedObject {
            id: Some(id.clone()),
            model: STAND.to_string(),
            x: 750.0,
            y: 750.0,
            yaw: 0.0,
            scale: 1.0,
        });
    changed.rocks.zeros_m.push(0.0);
    changed
        .rocks
        .tilts
        .push(naves_core::objects::Tilt::default());
    a.app_mut().roads = RoadsState::Ready(std::sync::Arc::new(changed));
    let args = json!({ "object": id.to_string(), "action": "deleted" });
    let done = a.call("object_edit", &args);
    assert_ne!(done.is_error, Some(true), "{}", json_of(&done));
    let session = a.app().edit.session().unwrap();
    assert_eq!(session.source.objects.objects.len(), 1);
    assert_eq!(session.source.objects.objects[0].object, id);
}
