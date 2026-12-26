// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One generation of the roads runs at a time: what asks for new roads while one runs stops it, and one new one starts
//! when it is over. The generation that runs is one the test feeds, so nothing here depends on how long one takes.

use std::sync::mpsc::{Sender, channel};

use egui_kittest::kittest::Queryable;
use naves_core::edits::{BrushTool, By, ClassSet, NewStroke, Stage};
use naves_core::surface::SurfaceClass;
use rmcp::model::{CallToolRequest, CallToolRequestParams, ClientRequest};
use rmcp::service::PeerRequestOptions;
use serde_json::json;

use super::agent::{Agent, agent, json_of, text};
use super::edit::wait_for_the_session;
use super::*;
use crate::gui::RoadsEdits;
use crate::gui::levels::Level;
use crate::gui::progress::LevelWork;
use crate::gui::worker::{BuildMsg, BuildWorker, RoadJob, RoadsMsg};
use crate::mcp::host::{Host, MapNeeds};

/// Puts a generation that the test feeds where one started now would be, made from the edits of the session.
fn hold(app: &mut NavesApp) -> Sender<RoadsMsg> {
    let (tx, rx) = channel();
    let session = app.edit.session().unwrap();
    let seen = (app.sources_read, session.revision());
    app.roads_edits = Some(RoadsEdits::of(&session.source, seen));
    app.roads = RoadsState::Generating;
    app.roads_job = Some(RoadJob::from_channel(rx));
    tx
}

/// An app whose roads are there, and then a generation of the test's.
fn held(root: &Path) -> (NavesApp, Sender<RoadsMsg>) {
    let dir = with_roads(root);
    let mut app = app(root, &dir);
    wait_for_the_session(&mut app);
    wait_for_the_roads(&mut app);
    let tx = hold(&mut app);
    (app, tx)
}

/// Whether the generation of the test was asked to stop.
fn is_stopping(app: &NavesApp) -> bool {
    app.roads_stopping.as_ref().is_some_and(RoadJob::stopped) && app.roads_job.is_none()
}

fn delete_a_way(app: &mut NavesApp, i: usize) {
    let way = app.edit.session().unwrap().source.extract.ways[i].clone();
    app.edit_way(|edits, _| edits.delete_way(&way, By::User))
        .unwrap();
}

#[test]
fn requests_while_a_generation_runs_become_one() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, tx) = held(root.path());
    let starts = app.road_starts;
    for i in 0..3 {
        delete_a_way(&mut app, i);
        app.regenerate();
        app.poll_background();
    }
    assert!(
        is_stopping(&app),
        "the old one is stopped, and none runs beside it"
    );
    assert_eq!(app.road_starts, starts);
    assert!(
        app.busy(),
        "the window is repainted until the next one starts"
    );
    assert_eq!(
        app.level_work(Level::Roads),
        LevelWork::Working("Stopping the last generation".to_string())
    );
    // the old one ends with something to say all the same: nobody hears it
    tx.send(RoadsMsg::Progress("Checking the roads".into()))
        .unwrap();
    tx.send(RoadsMsg::Failed("the old one".into())).unwrap();
    app.poll_background();
    assert_eq!(app.road_starts, starts + 1);
    assert!(app.roads_stopping.is_none() && app.roads_job.is_some());
    assert!(matches!(app.roads, RoadsState::Generating));
    wait_for_the_roads(&mut app);
    assert_eq!(app.road_starts, starts + 1, "one for all of them");
    let RoadsState::Ready(generated) = &app.roads else {
        panic!("the roads are there");
    };
    let deleted = &app.edit.session().unwrap().source.extract.ways[..3];
    assert!(
        generated
            .features
            .iter()
            .all(|f| deleted.iter().all(|way| way.id != f.way_id)),
        "with every edit in it"
    );
    assert!(!app.edit.session().unwrap().dirty);
}

#[test]
fn an_edit_of_the_roads_starts_the_generation_anew_and_one_of_the_ground_does_not() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, tx) = held(root.path());
    let starts = app.road_starts;
    app.edit_ground(|edits, _| {
        edits
            .add_stroke(naves_core::edits::NewGroundStroke {
                class: Some(ClassSet::Class(SurfaceClass::Tarmac)),
                edge_m: None,
                points: vec![(47.55, 12.975), (47.55, 12.976)],
                radius_m: 10.0,
                by: By::User,
            })
            .map(|_| ())
    })
    .unwrap();
    app.poll_background();
    assert!(app.roads_job.is_some(), "the ground moves no road");
    app.edit_terrain(|edits, _| {
        edits
            .add_stroke(NewStroke {
                tool: BrushTool::Raise,
                points: vec![(47.55, 12.975), (47.55, 12.976)],
                radius_m: 10.0,
                strength: 1.0,
                stage: Stage::Ground,
                by: By::User,
            })
            .map(|_| ())
    })
    .unwrap();
    app.poll_background();
    assert!(is_stopping(&app));
    delete_a_way(&mut app, 0);
    app.poll_background();
    // the thread of the old one is gone without a word: that is an end as well
    drop(tx);
    app.poll_background();
    assert_eq!(app.road_starts, starts + 1);
    wait_for_the_roads(&mut app);
    app.poll_background();
    assert_eq!(app.road_starts, starts + 1, "the edits are in it");
}

#[test]
fn the_switches_of_the_water_and_the_railways_start_a_generation() {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    step_until_settled(&mut h);
    let starts = h.state().road_starts;
    let switch = |h: &mut Harness<'_, NavesApp>, label: &str| {
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
            .click();
        h.run_steps(3);
        step_until_settled(h);
    };
    switch(&mut h, "Build rivers, streams and lakes");
    let saved = Project::load(&dir).unwrap();
    assert!(!saved.water.build && saved.rail.build);
    assert_eq!(h.state().road_starts, starts + 1);
    switch(&mut h, "Build railways");
    let saved = Project::load(&dir).unwrap();
    assert!(!saved.water.build && !saved.rail.build);
    assert_eq!(h.state().road_starts, starts + 2);
    assert!(matches!(h.state().roads, RoadsState::Ready(_)));
    // a setting the roads do not depend on
    h.state_mut().form.project.name = "Renamed".to_string();
    h.state_mut().settings_changed();
    assert_eq!(h.state().road_starts, starts + 2);
    assert!(h.state().roads_job.is_none());
}

#[test]
fn project_set_of_the_water_and_the_railways_starts_a_generation() {
    let mut a = agent(true);
    step_until_settled(&mut a.h);
    for (path, value) in [
        ("water.lake_depth_m", json!(5.0)),
        ("water.build", json!(false)),
        ("rail.build", json!(false)),
    ] {
        let starts = a.app().road_starts;
        let set = a.call("project_set", &json!({"path": path, "value": value}));
        assert_ne!(set.is_error, Some(true), "{path}: {}", text(&set));
        assert_eq!(a.app().road_starts, starts + 1, "{path}");
        step_until_settled(&mut a.h);
    }
}

/// The agent's app with its roads, edited, and a stopped generation that has not ended: a new one has to wait for it.
fn edited_behind_a_stopping_one() -> (Agent, Sender<RoadsMsg>) {
    let mut a = agent(true);
    step_until_settled(&mut a.h);
    delete_a_way(a.app_mut(), 0);
    let (tx, rx) = channel();
    a.app_mut().roads_stopping = Some(RoadJob::from_channel(rx));
    (a, tx)
}

#[test]
fn a_cancelled_call_leaves_no_generation_behind() {
    let (mut a, tx) = edited_behind_a_stopping_one();
    let starts = a.app().road_starts;
    let RoadsState::Ready(before) = &a.app().roads else {
        panic!("the roads are there");
    };
    let before = Arc::clone(before);
    let peer = a.peer.clone();
    let request = ClientRequest::CallToolRequest(CallToolRequest::new(CallToolRequestParams::new(
        "roads_stats",
    )));
    let call =
        a.rt.block_on(peer.send_cancellable_request(request, PeerRequestOptions::default()))
            .unwrap();
    step_until(&mut a.h, |h| h.state().roads_before_agent.is_some());
    assert!(a.app().roads_due);
    a.rt.block_on(call.cancel(None)).unwrap();
    step_until(&mut a.h, |h| h.state().roads_before_agent.is_none());
    drop(tx);
    step_until(&mut a.h, |h| h.state().roads_stopping.is_none());
    a.h.run_steps(3);
    assert_eq!(a.app().road_starts, starts, "nobody wants it any more");
    assert!(
        matches!(&a.app().roads, RoadsState::Ready(now) if Arc::ptr_eq(now, &before)),
        "the roads there were are back"
    );
    assert!(a.app().edit.session().unwrap().dirty, "older than the edit");
}

#[test]
fn the_roads_a_cancelled_call_brings_back_are_not_taken_for_those_of_the_edits() {
    let mut a = agent(true);
    step_until_settled(&mut a.h);
    let built = a.app().roads_edits.as_ref().map(|e| e.ways.clone());
    delete_a_way(a.app_mut(), 0);
    let request = ClientRequest::CallToolRequest(CallToolRequest::new(CallToolRequestParams::new(
        "roads_stats",
    )));
    let peer = a.peer.clone();
    let call =
        a.rt.block_on(peer.send_cancellable_request(request, PeerRequestOptions::default()))
            .unwrap();
    // the generation starts at once, from the edits of now; the test's own goes in its place, which does not end by itself
    step_until(&mut a.h, |h| h.state().roads_before_agent.is_some());
    let held = hold(a.app_mut());
    a.rt.block_on(call.cancel(None)).unwrap();
    step_until(&mut a.h, |h| h.state().roads_before_agent.is_none());
    drop(held);
    step_until(&mut a.h, |h| h.state().roads_stopping.is_none());
    assert!(matches!(&a.app().roads, RoadsState::Ready(_)));
    assert_eq!(
        a.app().roads_edits.as_ref().map(|e| e.ways.clone()),
        built,
        "the edits the old roads were made from"
    );
    let whole = json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500});
    let listed = json_of(&a.call("objects_list", &whole));
    assert_eq!(listed["note"], "build the roads to list the bridges");
    let edit = json!({"object": "road/1:1-2/1", "action": "deleted"});
    let refused = a.call("object_edit", &edit);
    assert_eq!(refused.is_error, Some(true));
    // and they are asked for as after any edit
    assert!(a.app().edit.session().unwrap().dirty);
}

#[test]
fn a_call_that_finds_nothing_to_generate_keeps_no_roads_to_go_back_to() {
    let mut a = agent(true);
    step_until_settled(&mut a.h);
    // no OpenStreetMap file and no drawn way any more: there is nothing to generate
    a.app_mut().form.project.sources.osm.clear();
    a.app_mut().edit.session_mut().unwrap().dirty = true;
    a.call("roads_stats", &json!({}));
    assert!(a.app().roads_before_agent.is_none());
    assert!(matches!(a.app().roads, RoadsState::NoOsm));
}

#[test]
fn a_call_that_was_cancelled_before_the_editor_heard_it_starts_nothing() {
    let mut a = agent(true);
    step_until_settled(&mut a.h);
    delete_a_way(a.app_mut(), 0);
    let starts = a.app().road_starts;
    let host = Host::Editor(a.host.clone());
    let needs = MapNeeds {
        roads: true,
        ..Default::default()
    };
    a.rt.block_on(async {
        let call = host.map(needs);
        tokio::select! {
            biased;
            _ = call => panic!("nobody has answered"),
            // the call has been polled once: its request is on the way
            () = std::future::ready(()) => {}
        }
    });
    // the frame that hears of the cancelled call is one before the one that takes its request
    assert!(a.app().agent_calls.as_ref().unwrap().take_roads_given_up());
    a.h.run_steps(3);
    assert_eq!(a.app().road_starts, starts);
    assert!(a.app().edit.session().unwrap().dirty);
}

#[test]
fn a_cancelled_call_leaves_a_generation_alone_that_the_user_asked_for() {
    let (mut a, tx) = edited_behind_a_stopping_one();
    let starts = a.app().road_starts;
    a.app_mut().regenerate();
    let host = Host::Editor(a.host.clone());
    let needs = MapNeeds {
        roads: true,
        ..Default::default()
    };
    // the first poll of the call is in the spawn; it waits until it is aborted, whenever that is
    let call = a.rt.spawn(async move { host.map(needs).await.is_ok() });
    a.h.run_steps(3);
    call.abort();
    step_until(&mut a.h, |_| call.is_finished());
    a.h.run_steps(3);
    drop(tx);
    step_until_settled(&mut a.h);
    assert_eq!(a.app().road_starts, starts + 1);
    assert!(!a.app().edit.session().unwrap().dirty);
}

#[test]
fn a_call_that_needs_what_was_built_says_that_it_is_being_made_and_starts_nothing() {
    let mut a = agent(true);
    step_until_settled(&mut a.h);
    let tx = hold(a.app_mut());
    tx.send(RoadsMsg::Progress("Placing the roads".into()))
        .unwrap();
    let starts = a.app().road_starts;
    let whole = json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500});
    let listed = json_of(&a.call("objects_list", &whole));
    let note = listed["note"].as_str().unwrap();
    assert!(
        note.contains("The roads are being generated (Placing the roads, 3 of 6 stages)")
            && note.contains("call again"),
        "{note}"
    );
    let edit = json!({"object": "road/1:1-2/1", "action": "deleted"});
    let refused = a.call("object_edit", &edit);
    assert_eq!(refused.is_error, Some(true));
    assert!(text(&refused).contains("call again"), "{}", text(&refused));
    assert!(a.app().roads_job.as_ref().is_some_and(|job| !job.stopped()));
    // the roads fit an edit of the ways no more; that alone generates nothing either
    drop(tx);
    a.h.run_steps(3);
    a.app_mut().roads_job = None;
    delete_a_way(a.app_mut(), 0);
    let listed = json_of(&a.call("objects_list", &whole));
    assert_eq!(listed["note"], "build the roads to list the bridges");
    assert_eq!(a.app().road_starts, starts);
}

#[test]
fn a_build_nobody_waits_for_is_stopped() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut app = app(root.path(), &dir);
    let (tx, rx) = channel();
    app.worker = Some(BuildWorker::from_channel(rx));
    let ((first, waits), (second, gone)) = (
        tokio::sync::oneshot::channel(),
        tokio::sync::oneshot::channel(),
    );
    app.build_replies = vec![first, second];
    drop(gone);
    app.tick();
    assert!(!app.worker.as_ref().unwrap().stopped(), "one still waits");
    drop(waits);
    app.tick();
    assert!(app.worker.as_ref().unwrap().stopped());
    tx.send(BuildMsg::Failed {
        error: "stopped before it was done".to_string(),
        needs_osm_copy: false,
    })
    .unwrap();
    app.tick();
    assert!(!app.building() && app.build_replies.is_empty());
}
