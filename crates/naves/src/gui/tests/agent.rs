// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's MCP host: an rmcp client on one half of a duplex stream calls tools, the GUI answers them.

use egui_kittest::kittest::Queryable;
use naves_core::edits::{By, WayEdits};
use naves_core::osm::OsmWay;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{Peer, RunningService};
use rmcp::{RoleClient, RoleServer, ServiceExt};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::runtime::Runtime;

use super::*;
use crate::gui::agent_server::AgentServer;
use crate::gui::edit::EditState;
use crate::gui::edit::hit::Target;
use crate::gui::levels::Level;
use crate::gui::selection::Selection;
use crate::gui::testing::HANG_GUARD;
use crate::gui::viewport::{ViewFocus, WorldPoint};
use crate::mcp::NavesMcp;
use crate::mcp::editor::{ViewTarget, editor_link};
use crate::mcp::host::Host;

/// The editor, a server for it on one half of a duplex stream and a client on the other.
pub(super) struct Agent {
    pub(super) h: Harness<'static, NavesApp>,
    pub(super) rt: Runtime,
    pub(super) peer: Peer<RoleClient>,
    pub(super) client: RunningService<RoleClient, ()>,
    pub(super) host: crate::mcp::editor::EditorHost,
    pub(super) dir: PathBuf,
    pub(super) _root: TempDir,
}

fn runtime() -> Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// An app on the roads fixture; `ready` waits for the map data first.
pub(super) fn agent(ready: bool) -> Agent {
    agent_with(ready, app)
}

/// The same with an app of the caller's making.
pub(super) fn agent_with(ready: bool, make: impl FnOnce(&Path, &Path) -> NavesApp) -> Agent {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut h = state_harness(make(root.path(), &dir));
    // an answer of the editor is waited for as long as any other background work of a test: under coverage
    // instrumentation on a loaded machine a frame that does real work takes minutes of wall time (`HANG_GUARD`).
    // The two tests that want the wait to run out give their own copy of the host a short deadline.
    let (host, calls) = editor_link(h.ctx.clone());
    let host = host
        .with_ask_deadline(HANG_GUARD)
        .with_edit_deadline(HANG_GUARD);
    h.state_mut().agent_calls = Some(calls);
    let rt = runtime();
    let for_server = host.clone();
    let (client_half, server_half) = tokio::io::duplex(1 << 20);
    let client = rt.block_on(async {
        tokio::spawn(async move {
            let server = NavesMcp::new(Host::Editor(for_server))
                .serve(server_half)
                .await
                .unwrap();
            server.waiting().await.unwrap();
        });
        ().serve(client_half).await.unwrap()
    });
    let peer = client.peer().clone();
    if ready {
        step_until(&mut h, |h| h.state().edit.session().is_some());
    }
    Agent {
        h,
        rt,
        peer,
        client,
        host,
        dir,
        _root: root,
    }
}

impl Agent {
    /// Calls a tool and steps the editor until the answer is there.
    pub(super) fn call(&mut self, tool: &'static str, args: &Value) -> CallToolResult {
        let params =
            CallToolRequestParams::new(tool).with_arguments(args.as_object().unwrap().clone());
        let peer = self.peer.clone();
        let call = self.rt.spawn(async move { peer.call_tool(params).await });
        step_until(&mut self.h, |_| call.is_finished());
        self.rt.block_on(call).unwrap().unwrap()
    }

    pub(super) fn app(&self) -> &NavesApp {
        self.h.state()
    }

    pub(super) fn app_mut(&mut self) -> &mut NavesApp {
        self.h.state_mut()
    }

    /// The raw ids of the first two roads.
    pub(super) fn roads(&self) -> (OsmWay, OsmWay) {
        let session = self.app().edit.session().unwrap();
        let way = |i: usize| {
            let raw = session.projected()[i].id;
            session
                .source
                .extract
                .ways
                .iter()
                .find(|w| w.id == raw)
                .unwrap()
                .clone()
        };
        (way(0), way(1))
    }

    fn saved(&self) -> WayEdits {
        WayEdits::load(&self.dir).unwrap()
    }
}

pub(super) fn text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn json_of(result: &CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "{}", text(result));
    serde_json::from_str(&text(result)).unwrap()
}

#[test]
fn project_get_answers_from_the_editor() {
    let mut a = agent(false);
    // changed in the form, valid, not saved yet
    a.app_mut().form.project.name = "Renamed in the form".to_string();
    let got = json_of(&a.call("project_get", &json!({})));
    assert_eq!(got["name"], "Renamed in the form");
}

#[test]
fn project_set_shows_in_the_settings_panel() {
    let mut a = agent(false);
    let result = a.call(
        "project_set",
        &json!({"path": "scale.height", "value": 0.75}),
    );
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    assert!((a.app().form.project.scale.height - 0.75).abs() < 1e-9);
    assert!((Project::load(&a.dir).unwrap().scale.height - 0.75).abs() < 1e-9);
}

#[test]
fn road_modify_is_one_undo_step() {
    let mut a = agent(true);
    let (way, _) = a.roads();
    let before = way.tags.clone();
    let id = way.id.to_string();
    let args = json!({"id": id, "tags": {"highway": "track", "naves_test": "yes"}});
    json_of(&a.call("road_modify", &args));
    let session = a.app().edit.session().unwrap();
    assert_ne!(session.way(way.id).unwrap().tags, before);
    assert!(session.can_undo());
    let saved = a.saved();
    assert_eq!(saved.ways.len(), 1);
    assert_eq!(saved.ways[0].by, By::Ai);

    a.app_mut().undo();
    let session = a.app().edit.session().unwrap();
    assert_eq!(session.way(way.id).unwrap().tags, before);
    assert_no_edits(&a.saved());
}

#[test]
fn user_and_agent_edits_undo_in_order() {
    let mut a = agent(true);
    let (first, second) = a.roads();
    let user = first.clone();
    a.app_mut()
        .edit_way(|edits, _| edits.delete_way(&user, By::User))
        .unwrap();
    json_of(&a.call("road_delete", &json!({"id": second.id.to_string()})));
    let session = a.app().edit.session().unwrap();
    assert!(session.way(first.id).is_none() && session.way(second.id).is_none());

    a.app_mut().undo();
    let session = a.app().edit.session().unwrap();
    assert!(
        session.way(second.id).is_some(),
        "the agent's edit is undone first"
    );
    assert!(session.way(first.id).is_none());

    a.app_mut().undo();
    let session = a.app().edit.session().unwrap();
    assert!(session.way(first.id).is_some(), "then the user's");
}

#[test]
fn an_agent_edit_keeps_the_users_drawing() {
    let mut a = agent(true);
    a.app_mut().tool = crate::gui::shortcuts::ToolId::LINE;
    let points = [(100.0, 700.0), (160.0, 740.0)];
    a.app_mut().drawing.points = points
        .iter()
        .map(|&(x, y)| (WorldPoint { x, y }, None))
        .collect();
    let args = json!({"points": [[1000, 100], [1100, 150]], "tags": {"highway": "track"}});
    json_of(&a.call("road_add", &args));
    assert_eq!(a.app().drawing.points.len(), 2);
    assert_eq!(a.saved().ways.len(), 1);

    crate::gui::edit::tools::finish_drawing(a.app_mut());
    assert_eq!(a.app().drawing.points.len(), 0);
    assert_eq!(a.saved().ways.len(), 2);
}

#[test]
fn an_agent_delete_clears_a_stale_selection() {
    let mut a = agent(true);
    let (way, _) = a.roads();
    a.app_mut().selection = Some(Selection {
        level: Level::Roads,
        title: "road".into(),
        rows: Vec::new(),
        origin: None,
        at: WorldPoint { x: 1.0, y: 1.0 },
        span_m: None,
        target: Some(Target::Way(way.id)),
    });
    json_of(&a.call("road_delete", &json!({"id": way.id.to_string()})));
    assert!(a.app().selection.is_none());
}

#[test]
fn the_status_line_says_edited_after_an_agent_edit() {
    let mut a = agent(true);
    // an edit during a generation starts it anew and is in it, so nothing is left to rebuild
    step_until_settled(&mut a.h);
    let (way, _) = a.roads();
    json_of(&a.call("road_delete", &json!({"id": way.id.to_string()})));
    assert!(a.app().edit.session().unwrap().dirty);
    a.h.run_steps(2);
    a.h.get_by_label(EDITED_NOTICE);
}

#[test]
fn a_call_after_the_editor_closed_is_an_error() {
    let mut a = agent(true);
    // the editor goes away: its end of the link is dropped with the app's field
    a.app_mut().agent_calls = None;
    let args = json!({"points": [[100, 100], [200, 150]], "tags": {"highway": "track"}});
    let result = a.call("road_add", &args);
    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "The editor has closed.");
}

#[test]
fn a_call_after_access_was_switched_off_says_so() {
    let mut a = agent(true);
    let ctx = a.h.ctx.clone();
    a.app_mut().set_agent_access(&ctx, false);
    let args = json!({"points": [[100, 100], [200, 150]], "tags": {"highway": "track"}});
    let result = a.call("road_add", &args);
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        text(&result),
        "Agent access was switched off in the editor."
    );
}

#[test]
fn dropping_the_server_removes_the_socket_directory_at_once() {
    let (mut h, _root) = served();
    let dir = h.state().agent.as_ref().unwrap().socket_dir().unwrap();
    assert!(dir.is_dir());
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, false);
    assert!(!dir.exists());
}

#[test]
fn a_source_call_waits_for_the_map_data() {
    let mut a = agent(false);
    // the job starts again, so the data is not there when the call comes
    a.app_mut().reload_source();
    assert!(matches!(a.app().edit, EditState::Loading));
    let whole = json!({"x0": 0, "y0": 0, "x1": 1500, "y1": 1500});
    let listed = json_of(&a.call("roads_list", &whole));
    assert_ne!(listed["ways"].as_array().unwrap().len(), 0);
}

#[test]
fn the_editor_explains_itself() {
    let a = agent(false);
    let info = a.client.peer_info().unwrap();
    let instructions = info.instructions.clone().unwrap();
    assert!(instructions.contains("map metres"), "{instructions}");
    // the instructions are short now; the guide has the rest
    assert!(
        instructions.contains("Call the tool `guide` first"),
        "{instructions}"
    );
}

/// The names of the guide's "## Tools" section: one line per tool, a dash, the name in backticks and what
/// the tool is for.
fn guide_tools(guide: &str) -> Vec<String> {
    let mut inside = false;
    let mut names = Vec::new();
    for line in guide.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            inside = heading.trim() == "Tools";
            continue;
        }
        // a bullet names its tools in backticks, after the word that groups them; a continued line goes on
        if inside && (line.starts_with("- ") || line.starts_with("  ")) {
            let without_notes: String = line
                .split('(')
                .enumerate()
                .map(|(i, part)| {
                    if i == 0 {
                        part
                    } else {
                        part.split_once(')').map_or("", |(_, rest)| rest)
                    }
                })
                .collect();
            names.extend(
                without_notes
                    .split('`')
                    .skip(1)
                    .step_by(2)
                    .filter(|name| name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
                    .map(str::to_string),
            );
        }
    }
    names
}

#[test]
fn the_guide_of_the_editor_names_its_view_tools() {
    let mut a = agent(false);
    let result = a.call("guide", &json!({}));
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let guide = text(&result);
    assert!(guide.len() <= 12_000, "the guide is {} bytes", guide.len());
    let mut named = guide_tools(&guide);
    named.sort();
    let mut served: Vec<String> =
        a.rt.block_on(a.client.list_all_tools())
            .unwrap()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
    served.sort();
    assert_eq!(named, served, "{guide}");
    assert!(named.iter().any(|n| n == "view_get"), "{guide}");
    // the editor's paragraph: what the user sees and the undo, and not the standalone one
    assert!(guide.contains("Ctrl+Z"), "{guide}");
    assert!(!guide.contains("<!--"), "{guide}");
    assert!(!guide.contains("There is no undo here"), "{guide}");
}

#[test]
fn a_client_that_leaves_ends_its_session() {
    let rt = runtime();
    rt.block_on(async {
        let ctx = egui::Context::default();
        let (host, _calls) = editor_link(ctx);
        let (client_half, server_half) = tokio::io::duplex(1 << 20);
        let server = tokio::spawn(async move {
            let running: RunningService<RoleServer, NavesMcp> = NavesMcp::new(Host::Editor(host))
                .serve(server_half)
                .await
                .unwrap();
            running.waiting().await.unwrap();
        });
        let (read, mut write) = tokio::io::split(client_half);
        let mut lines = BufReader::new(read);
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-03-26", "capabilities": {},
            "clientInfo": {"name": "t", "version": "0"}}});
        write
            .write_all(format!("{init}\n").as_bytes())
            .await
            .unwrap();
        let mut answer = String::new();
        lines.read_line(&mut answer).await.unwrap();
        assert!(answer.contains("\"result\""), "{answer}");
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        write
            .write_all(format!("{initialized}\n").as_bytes())
            .await
            .unwrap();
        // the client leaves the way the bridge does: it closes its write half and waits
        write.shutdown().await.unwrap();
        let limit = crate::gui::testing::HANG_GUARD;
        tokio::time::timeout(limit, server)
            .await
            .expect("the session ends when the client half-closes")
            .unwrap();
        let mut rest = Vec::new();
        tokio::time::timeout(limit, lines.read_to_end(&mut rest))
            .await
            .expect("the stream is closed on the editor's side")
            .unwrap();
    });
}

#[test]
fn a_refused_agent_edit_is_a_problem_and_no_undo_step() {
    let mut a = agent(true);
    let (way, _) = a.roads();
    // far outside the map
    let args = json!({"id": way.id.to_string(), "points": [[-5000, -5000], [-4000, -4000]]});
    let result = a.call("road_modify", &args);
    assert_eq!(result.is_error, Some(true), "{}", text(&result));
    assert!(
        text(&result).contains("cannot be made"),
        "{}",
        text(&result)
    );
    a.h.run_steps(2);
    assert_ne!(a.app().edit_problems.len(), 0);
    assert!(!a.app().edit.session().unwrap().can_undo());
    assert!(!a.dir.join("edits/ways.toml").exists());
}

#[test]
fn a_held_drag_survives_an_agent_edit() {
    use crate::gui::edit::tools::move_event;
    use crate::gui::viewport::{Pointed, ViewEvent};
    use egui::Modifiers;

    let mut a = agent(true);
    let (_, other) = a.roads();
    let session = a.app().edit.session().unwrap();
    let node = session.projected()[0].points[0].1;
    a.app_mut().tool = crate::gui::shortcuts::ToolId::MOVE;
    move_event(
        a.app_mut(),
        &ViewEvent::Press {
            at: node,
            modifiers: Modifiers::NONE,
            on: Pointed::flat(node),
        },
    );
    let args =
        json!({"id": other.id.to_string(), "tags": {"highway": "track", "naves_test": "yes"}});
    json_of(&a.call("road_modify", &args));
    a.h.run_steps(2);
    let to = WorldPoint {
        x: node.x + 20.0,
        y: node.y + 20.0,
    };
    move_event(
        a.app_mut(),
        &ViewEvent::Release {
            at: to,
            modifiers: Modifiers::NONE,
            on: Pointed::flat(to),
        },
    );
    let saved = a.saved();
    assert_eq!(saved.nodes.len(), 1, "the held drag ended in a move");
    assert_eq!(saved.ways.len(), 1);
}

#[test]
fn the_editor_closes_while_a_call_waits() {
    let mut a = agent(true);
    let args = json!({"points": [[100, 100], [200, 150]], "tags": {"highway": "track"}});
    let peer = a.peer.clone();
    let params =
        CallToolRequestParams::new("road_add").with_arguments(args.as_object().unwrap().clone());
    let call = a.rt.spawn(async move { peer.call_tool(params).await });
    // the editor goes away before it answers anything
    a.app_mut().agent_calls = None;
    let deadline = std::time::Instant::now() + crate::gui::testing::HANG_GUARD;
    while !call.is_finished() {
        assert!(std::time::Instant::now() < deadline, "the call hangs");
        std::thread::yield_now();
    }
    let result = a.rt.block_on(call).unwrap().unwrap();
    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "The editor has closed.");
}

#[test]
fn an_edit_that_timed_out_is_never_applied_later() {
    let mut a = agent(true);
    let host = a
        .host
        .clone()
        .with_edit_deadline(std::time::Duration::from_millis(50));
    let (way, _) = a.roads();
    let way = way.clone();
    // the editor does not step: the wait runs out
    let result = a.rt.block_on(
        host.edit_request("Deleted a way".to_string(), move |edits, _| {
            edits.delete_way(&way, By::Ai)
        }),
    );
    assert_eq!(
        result.err().as_deref(),
        Some("The editor did not answer in time, try again")
    );
    // now the editor steps and finds the request
    a.h.run_steps(3);
    let session = a.app().edit.session().unwrap();
    assert!(!session.can_undo());
    assert!(!a.dir.join("edits/ways.toml").exists());
}

#[test]
fn a_delete_that_timed_out_is_never_made_later() {
    let mut a = agent(true);
    // a model the agent placed, so that there is something to delete
    let args = json!({
        "model": "dz\\structures\\roads\\parts\\asf1_25.p3d",
        "point": [750, 750],
    });
    let id = json_of(&a.call("model_place", &args))["id"]
        .as_u64()
        .unwrap();
    let host = a
        .host
        .clone()
        .with_edit_deadline(std::time::Duration::from_millis(50));
    // the editor does not step: the wait runs out, and nothing may be deleted later
    let result =
        a.rt.block_on(host.delete_request("Deleted object 1".to_string(), id));
    assert_eq!(
        result.err().as_deref(),
        Some("The editor did not answer in time, try again")
    );
    // now the editor steps and finds the request
    a.h.run_steps(3);
    let session = a.app().edit.session().unwrap();
    assert_eq!(
        session.source.objects.models.len(),
        1,
        "the model is still there"
    );
    assert_eq!(
        naves_core::edits::ObjectEdits::load(&a.dir)
            .unwrap()
            .models
            .len(),
        1,
        "the file is untouched"
    );
}

fn image_width(result: &CallToolResult) -> u32 {
    use base64::Engine;
    assert_ne!(result.is_error, Some(true), "{}", text(result));
    let image = result
        .content
        .iter()
        .find_map(|c| c.as_image())
        .expect("image content");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&image.data)
        .unwrap();
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .unwrap()
        .width()
}

#[test]
fn render_topdown_draws_the_editors_map() {
    let mut a = agent(false);
    let args = json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 300, "overlay": "hillshade"});
    assert_eq!(image_width(&a.call("render_topdown", &args)), 300);
}

#[test]
fn heightmap_stats_match_the_editor() {
    let mut a = agent(false);
    let stats = json_of(&a.call("heightmap_stats", &json!({})));
    let HeightmapState::Ready(data) = &a.app().heightmap else {
        panic!("the map is ready after the call");
    };
    let (min, max) = data.heightmap.min_max();
    assert!((stats["min"].as_f64().unwrap() - f64::from(min)).abs() < 1e-3);
    assert!((stats["max"].as_f64().unwrap() - f64::from(max)).abs() < 1e-3);
}

#[test]
fn roads_stats_rebuild_after_an_agent_edit() {
    let mut a = agent(true);
    let before = json_of(&a.call("roads_stats", &json!({})));
    let ids: Vec<String> = a
        .app()
        .edit
        .session()
        .unwrap()
        .projected()
        .iter()
        .map(|w| w.id.to_string())
        .collect();
    for id in ids {
        json_of(&a.call("road_delete", &json!({"id": id})));
    }
    assert!(a.app().edit.session().unwrap().dirty);
    let after = json_of(&a.call("roads_stats", &json!({})));
    assert_ne!(before, after, "the roads were made again from the edit");
    assert!(!a.app().edit.session().unwrap().dirty);
}

#[test]
fn a_build_from_the_agent_shows_in_the_build_tab() {
    let mut a = agent(false);
    let built = json_of(&a.call("build", &json!({})));
    assert!(built["mod_dir"].as_str().unwrap().contains("@naves_test"));
    assert_ne!(built["progress"].as_array().unwrap().len(), 0);
    assert!(
        a.app()
            .log
            .iter()
            .any(|l| matches!(l, Line::Result(t) if t.starts_with("Mod: "))),
        "the log has the result line"
    );
}

#[test]
fn a_second_build_is_refused() {
    let mut a = agent(false);
    a.app_mut().start_build().unwrap();
    let result = a.call("build", &json!({}));
    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "A build is already running");
}

#[test]
fn a_fetch_while_the_editor_fetches_is_refused() {
    let gate = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut a = agent_with(false, |root, dir| {
        fetching_app(root, dir, Some(Arc::clone(&gate)))
    });
    a.app_mut()
        .start_fetch("eox-cloudless-2017", FetchRequest::default())
        .unwrap();
    let result = a.call("imagery_fetch", &json!({"id": "eox-cloudless-2017"}));
    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "A fetch is already running in the editor");
    gate.store(true, std::sync::atomic::Ordering::SeqCst);
    wait_for_the_fetch(a.app_mut());
}

/// The flag of the agent's fetch, as the editor sees it.
fn agent_fetch_flag(a: &Agent) -> Arc<std::sync::atomic::AtomicBool> {
    a.app().agent_calls.as_ref().unwrap().fetch_flag()
}

/// Steps the editor until `done` holds or [`HANG_GUARD`] passes: an import, a fetch or a build of the agent runs
/// on a thread of its own, and under coverage instrumentation on a loaded machine it can take minutes.
fn step_briefly(a: &mut Agent, done: impl Fn(&Agent) -> bool) {
    let deadline = Instant::now() + HANG_GUARD;
    while !done(a) {
        assert!(
            Instant::now() < deadline,
            "the editor did not get there in time"
        );
        a.h.step();
        std::thread::yield_now();
    }
}

#[test]
fn the_editor_starts_no_fetch_while_an_agent_fetches() {
    use std::sync::atomic::Ordering;
    let gate = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut a = agent_with(false, |root, dir| fetching_app(root, dir, Some(gate)));
    agent_fetch_flag(&a).store(true, Ordering::SeqCst);
    let refused = a
        .app_mut()
        .start_fetch("eox-cloudless-2017", FetchRequest::default());
    assert_eq!(
        refused.unwrap_err(),
        "A fetch by an agent is running; wait for it to end"
    );
    assert!(!a.app().fetch_running());
    assert!(log_text(a.app()).contains("A fetch by an agent is running"));
    agent_fetch_flag(&a).store(false, Ordering::SeqCst);
    a.app_mut()
        .start_fetch("eox-cloudless-2017", FetchRequest::default())
        .unwrap();
    step_briefly(&mut a, |a| !a.app().fetch_running());
}

#[test]
fn a_failed_agent_fetch_frees_the_editor_again() {
    use std::sync::atomic::Ordering;
    let mut a = agent(false);
    let result = a.call("imagery_fetch", &json!({"id": "no-such-source"}));
    assert_eq!(result.is_error, Some(true));
    assert!(!agent_fetch_flag(&a).load(Ordering::SeqCst));
}

#[test]
fn a_fetch_whose_ask_ran_out_leaves_the_editor_free() {
    use std::sync::atomic::Ordering;
    let gate = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut a = agent_with(false, |root, dir| fetching_app(root, dir, Some(gate)));
    let host = a
        .host
        .clone()
        .with_ask_deadline(std::time::Duration::from_millis(50));
    // the editor does not step: the ask runs out before it hears of the fetch
    let result = a
        .rt
        .block_on(host.fetch_imagery("eox-cloudless-2017".to_string(), FetchRequest::default()));
    assert_eq!(
        result.err().as_deref(),
        Some("The editor did not answer in time, try again")
    );
    // now the editor finds FetchStarting; nobody listens, so it must not leave the flag set
    a.h.run_steps(3);
    assert!(!agent_fetch_flag(&a).load(Ordering::SeqCst));
    a.app_mut()
        .start_fetch("eox-cloudless-2017", FetchRequest::default())
        .unwrap();
    step_briefly(&mut a, |a| !a.app().fetch_running());
}

fn rect_of(v: &Value) -> [f64; 4] {
    ["x0", "y0", "x1", "y1"].map(|k| v["rect"][k].as_f64().unwrap())
}

#[test]
fn view_get_reports_the_view_and_the_selection() {
    let mut a = agent(true);
    let (way, _) = a.roads();
    a.app_mut().views.active_mut().set_focus(ViewFocus {
        center: WorldPoint { x: 400.0, y: 300.0 },
        span_m: 200.0,
    });
    a.app_mut().panel.active = Level::Roads;
    a.app_mut().selection = Some(Selection {
        level: Level::Roads,
        title: "road".into(),
        rows: Vec::new(),
        origin: None,
        at: WorldPoint { x: 10.126, y: 20.0 },
        span_m: None,
        target: Some(Target::Way(way.id)),
    });
    let got = json_of(&a.call("view_get", &json!({})));
    let [x0, y0, x1, y1] = rect_of(&got);
    assert!(
        (f64::midpoint(x0, x1) - 400.0).abs() < 0.02
            && (f64::midpoint(y0, y1) - 300.0).abs() < 0.02
    );
    assert!(((x1 - x0).min(y1 - y0) - 200.0).abs() < 0.02);
    assert_eq!(got["level"], "level.roads");
    assert_eq!(got["base_map"], "hillshade");
    assert_eq!(got["tool"], "select");
    assert!(got["layers"].is_array());
    // the frame resets the hover, so the pointer is read from the state itself
    a.app_mut().hover = Some(WorldPoint { x: 401.234, y: 2.0 });
    let pointer = a.app().view_state().pointer;
    assert_eq!(pointer, Some([401.23, 2.0]));
    assert_eq!(got["selection"]["level"], "level.roads");
    assert_eq!(got["selection"]["title"], "road");
    assert_eq!(got["selection"]["at"], json!([10.13, 20.0]));
    assert_eq!(got["selection"]["way"], way.id.to_string().as_str());
    assert!(got["selection"]["node"].is_null());
}

#[test]
fn view_get_without_selection_has_nulls() {
    let mut a = agent(false);
    let got = json_of(&a.call("view_get", &json!({})));
    assert!(got["selection"].is_null());
    assert!(got["pointer"].is_null());
}

#[test]
fn view_go_frames_a_rectangle() {
    let mut a = agent(false);
    let args = json!({"x0": 100, "y0": 100, "x1": 300, "y1": 200});
    let got = json_of(&a.call("view_go", &args));
    let [x0, y0, x1, y1] = rect_of(&got);
    assert!(
        x0 <= 100.0 && y0 <= 100.0 && x1 >= 300.0 && y1 >= 200.0,
        "{got}"
    );
    assert!((f64::midpoint(x0, x1) - 200.0).abs() < 0.02);
    assert!((f64::midpoint(y0, y1) - 150.0).abs() < 0.02);
}

#[test]
fn view_go_to_a_point_keeps_the_span() {
    let mut a = agent(false);
    json_of(&a.call(
        "view_go",
        &json!({"x0": 100, "y0": 100, "x1": 300, "y1": 200}),
    ));
    let span = |a: &Agent| a.app().views.active().focus().unwrap().span_m;
    let before = span(&a);
    let got = json_of(&a.call("view_go", &json!({"x": 500, "y": 400})));
    assert!((span(&a) - before).abs() < 1e-9);
    let [x0, y0, x1, y1] = rect_of(&got);
    assert!(
        (f64::midpoint(x0, x1) - 500.0).abs() < 0.02
            && (f64::midpoint(y0, y1) - 400.0).abs() < 0.02
    );
}

#[test]
fn view_go_refuses_half_a_rectangle() {
    let mut a = agent(false);
    let result = a.call("view_go", &json!({"x0": 100}));
    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "give x0, y0, x1, y1 or x, y");
    let result = a.call("view_go", &json!({"x0": 5, "y0": 1, "x1": 5, "y1": 9}));
    assert_eq!(text(&result), "the rectangle is empty or not finite");
}

/// The rectangle the view shows after `view_go` of the rectangle, in a view of `w` by `h` pixels.
fn fitted(w: f32, h: f32, ask: (f64, f64, f64, f64)) -> [f64; 4] {
    let mut a = agent(false);
    a.app_mut().map_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
    let (x0, y0, x1, y1) = ask;
    a.app_mut()
        .view_go(ViewTarget::Rect { x0, y0, x1, y1 })
        .unwrap();
    let r = a.app().view_state().rect;
    [r.x0, r.y0, r.x1, r.y1]
}

#[test]
fn view_go_fits_the_rectangle_at_both_aspects() {
    // wide view (2:1): the rectangle's height decides
    assert_eq!(
        fitted(400.0, 200.0, (100.0, 100.0, 300.0, 200.0)),
        [100.0, 100.0, 300.0, 200.0]
    );
    // wide view: the rectangle's width decides
    assert_eq!(
        fitted(400.0, 200.0, (0.0, 100.0, 400.0, 200.0)),
        [0.0, 50.0, 400.0, 250.0]
    );
    // wide view: a rectangle narrower than the view
    assert_eq!(
        fitted(400.0, 200.0, (75.0, 100.0, 125.0, 300.0)),
        [-100.0, 100.0, 300.0, 300.0]
    );
    // tall view (1:2): the rectangle's width decides
    assert_eq!(
        fitted(200.0, 400.0, (100.0, 100.0, 300.0, 200.0)),
        [100.0, -50.0, 300.0, 350.0]
    );
    // tall view: the rectangle's height decides
    assert_eq!(
        fitted(200.0, 400.0, (100.0, 100.0, 200.0, 500.0)),
        [50.0, 100.0, 250.0, 500.0]
    );
}

#[test]
fn view_go_refuses_a_rectangle_that_overflows() {
    let mut a = agent(false);
    json_of(&a.call(
        "view_go",
        &json!({"x0": 100, "y0": 100, "x1": 300, "y1": 200}),
    ));
    let before = a.app().views.active().focus();
    let args = json!({"x0": -1e308, "y0": 0, "x1": 1e308, "y1": 10});
    let result = a.call("view_go", &args);
    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "the rectangle is empty or not finite");
    assert_eq!(a.app().views.active().focus(), before);
}

#[test]
fn view_go_refuses_what_is_far_outside_the_map() {
    let mut a = agent(false);
    // the view is put on the map when the heightmap is there; the refused calls must leave it where that put it
    step_until(&mut a.h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
    });
    step_until_settled(&mut a.h);
    let size = a.app().form.project.map_size_m();
    let far = size * 11.0;
    let before = a.app().views.active().focus();
    for args in [
        json!({"x0": 0, "y0": 0, "x1": far, "y1": 10}),
        json!({"x0": far, "y0": far, "x1": far + 10.0, "y1": far + 10.0}),
        json!({"x": 1e300, "y": 0}),
        json!({"x0": -1e307, "y0": -1e307, "x1": -1e307 + 1e292, "y1": 1e307}),
    ] {
        let result = a.call("view_go", &args);
        assert_eq!(result.is_error, Some(true), "{args}");
        assert_eq!(text(&result), "the rectangle is far outside the map");
        assert_eq!(a.app().views.active().focus(), before);
    }
    // a rectangle around the whole map, and a point beside it, still work
    json_of(&a.call(
        "view_go",
        &json!({"x0": -size, "y0": -size, "x1": 2.0 * size, "y1": 2.0 * size}),
    ));
    json_of(&a.call("view_go", &json!({"x": -size, "y": 3.0 * size})));
}

/// An editor with the connection on, and its project.
fn served() -> (Harness<'static, NavesApp>, TempDir) {
    let root = tempfile::tempdir().unwrap();
    let dir = with_roads(root.path());
    let mut h = state_harness(app(root.path(), &dir));
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, true);
    (h, root)
}

#[test]
fn the_connection_is_the_bare_entry_without_a_secret() {
    let (h, _root) = served();
    let (name, token) = h.state().agent.as_ref().unwrap().secrets();
    let text = AgentServer::connection_json(None);
    assert!(!text.contains(&name) && !text.contains(&token), "{text}");
    let value: Value = serde_json::from_str(&text).unwrap();
    let entry = &value["mcpServers"]["naves"];
    assert_eq!(entry["args"], json!(["mcp", "--attach"]));
    assert!(entry.get("env").is_none(), "{entry}");
    assert!(entry["command"].as_str().is_some_and(|c| !c.is_empty()));
}

#[cfg(unix)]
#[test]
fn the_connection_says_naves_when_the_path_finds_this_program() {
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(std::env::current_exe().unwrap(), dir.path().join("naves")).unwrap();
    let command = |path: Option<&std::ffi::OsStr>| {
        let value: Value = serde_json::from_str(&AgentServer::connection_json(path)).unwrap();
        value["mcpServers"]["naves"]["command"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(command(Some(dir.path().as_os_str())), "naves");
    // not on the path: the full path of this program, as the Add buttons write it
    assert_eq!(
        command(None),
        std::env::current_exe().unwrap().to_string_lossy()
    );
}

/// The discovery files in the editors folder that name `project`.
fn files_of(
    folder: &std::path::Path,
    project: &std::path::Path,
) -> Vec<(std::path::PathBuf, naves_core::editor_discovery::EditorFile)> {
    let project = project.canonicalize().unwrap();
    std::fs::read_dir(folder)
        .unwrap()
        .filter_map(Result::ok)
        .filter_map(|e| {
            let bytes = std::fs::read(e.path()).ok()?;
            let file = naves_core::editor_discovery::parse(&bytes).ok()?;
            (file.project == project).then(|| (e.path(), file))
        })
        .collect()
}

#[test]
fn the_discovery_file_comes_and_goes() {
    use std::os::unix::fs::PermissionsExt as _;

    let (mut h, _root) = served();
    let project = h.state().form.dir().to_path_buf();
    let folder = h.state().discovery_folder.clone().unwrap();
    let found = files_of(&folder, &project);
    assert_eq!(found.len(), 1, "{found:?}");
    let (path, file) = &found[0];
    let (name, token) = h.state().agent.as_ref().unwrap().secrets();
    assert_eq!((&file.endpoint, &file.token), (&name, &token));
    assert_eq!(
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let folder = path.parent().unwrap();
    assert_eq!(
        std::fs::metadata(folder).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let stem = path.file_stem().unwrap().to_str().unwrap();
    assert!(
        stem.len() == 16 && stem.bytes().all(|b| b.is_ascii_hexdigit()),
        "{stem}"
    );

    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, false);
    assert!(!path.exists());
    assert_eq!(files_of(folder, &project).len(), 0);
}

#[test]
fn a_client_through_the_endpoint_edits_the_map() {
    use crate::mcp::endpoint::connect;
    use naves_core::mcp_token::Token;

    let (mut h, _root) = served();
    let (name, token) = h.state().agent.as_ref().unwrap().secrets();
    step_until(&mut h, |h| h.state().edit.session().is_some());
    let rt = runtime();
    let token = Token::from_hex(&token).unwrap();
    let client = rt.block_on(async {
        let stream = connect(&name, &token).await.unwrap();
        ().serve(stream).await.unwrap()
    });
    let session = h.state().edit.session().unwrap();
    let raw = session.projected()[0].id;
    let peer = client.peer().clone();
    let params = CallToolRequestParams::new("road_delete")
        .with_arguments(json!({"id": raw.to_string()}).as_object().unwrap().clone());
    let call = rt.spawn(async move { peer.call_tool(params).await });
    step_until(&mut h, |_| call.is_finished());
    let result = rt.block_on(call).unwrap().unwrap();
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    assert!(h.state().edit.session().unwrap().way(raw).is_none());
    assert!(h.state().edit.session().unwrap().can_undo());
}

#[test]
fn the_log_never_holds_the_token() {
    use crate::mcp::endpoint::connect;
    use naves_core::mcp_token::Token;

    let (mut h, _root) = served();
    let (name, token) = h.state().agent.as_ref().unwrap().secrets();
    let rt = runtime();
    // a client with a wrong token is refused
    rt.block_on(async {
        let mut stream = connect(&name, &Token::generate().unwrap()).await.unwrap();
        let mut rest = Vec::new();
        tokio::time::timeout(
            crate::gui::testing::HANG_GUARD,
            stream.read_to_end(&mut rest),
        )
        .await
        .unwrap()
        .ok(); // a reset is as good as a close
    });
    h.run_steps(3);
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, false);
    h.run_steps(3);
    for line in &h.state().log {
        let (Line::Info(t) | Line::Warning(t) | Line::Error(t) | Line::Result(t)) = line;
        assert!(!t.contains(&token) && !t.contains(&name), "{t}");
    }
}

#[test]
fn closing_the_connection_removes_the_endpoint() {
    let (mut h, _root) = served();
    let (name, _) = h.state().agent.as_ref().unwrap().secrets();
    let path = std::path::PathBuf::from(&name);
    assert!(path.exists());
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, false);
    let deadline = std::time::Instant::now() + crate::gui::testing::HANG_GUARD;
    while path.exists() {
        assert!(std::time::Instant::now() < deadline, "the socket stays");
        std::thread::yield_now();
    }
}

#[test]
fn switching_off_disconnects_a_connected_client() {
    use crate::mcp::endpoint::connect;
    use naves_core::mcp_token::Token;

    let (mut h, _root) = served();
    let (name, token) = h.state().agent.as_ref().unwrap().secrets();
    let rt = runtime();
    let token = Token::from_hex(&token).unwrap();
    let client = rt.block_on(async {
        let stream = connect(&name, &token).await.unwrap();
        ().serve(stream).await.unwrap()
    });
    let peer = client.peer().clone();
    let params = CallToolRequestParams::new("project_get");
    let call = rt.spawn(async move { peer.call_tool(params).await });
    step_until(&mut h, |_| call.is_finished());
    let result = rt.block_on(call).unwrap().unwrap();
    assert_ne!(result.is_error, Some(true), "{}", text(&result));

    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, false);
    // the connection ends: the client's service finishes (EOF or an error), it does not hang
    rt.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(30), client.waiting())
            .await
            .expect("the client stays connected")
            .ok(); // how it ended does not matter
    });
}

#[test]
fn switching_on_again_makes_a_new_endpoint_and_token() {
    let (mut h, _root) = served();
    let before = h.state().agent.as_ref().unwrap().secrets();
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, false);
    h.state_mut().set_agent_access(&ctx, true);
    let after = h.state().agent.as_ref().unwrap().secrets();
    assert_ne!(before.0, after.0, "the endpoint name");
    assert_ne!(before.1, after.1, "the token");
}

/// The id a user's new node gets after the agent's `road_add` was undone (`redo` too).
fn id_after_undo_of_an_agent_road(redo_first: bool) -> (u64, u64) {
    let mut a = agent(true);
    let args = json!({"points": [[1000, 100], [1100, 150]], "tags": {"highway": "track"}});
    json_of(&a.call("road_add", &args));
    let handed_out = a.saved().next_id;
    a.app_mut().undo();
    if redo_first {
        a.app_mut().redo();
        a.app_mut().undo();
    }
    let mut got = None;
    a.app_mut()
        .edit_way(|edits, _| {
            got = Some(edits.new_node(47.5, 12.9, By::User)?);
            Ok(())
        })
        .unwrap();
    let Some(naves_core::edits::ElementId::User(id)) = got else {
        panic!("a user id")
    };
    (id, handed_out)
}

#[test]
fn undo_never_hands_out_an_agents_road_id_again() {
    let (id, handed_out) = id_after_undo_of_an_agent_road(false);
    assert!(
        id >= handed_out,
        "{id} was handed out before ({handed_out})"
    );
}

#[test]
fn undo_after_redo_never_hands_out_an_id_again() {
    let (id, handed_out) = id_after_undo_of_an_agent_road(true);
    assert!(
        id >= handed_out,
        "{id} was handed out before ({handed_out})"
    );
}

#[test]
fn the_runtime_outlives_the_server() {
    let (mut h, _root) = served();
    let ctx = h.ctx.clone();
    h.state_mut().set_agent_access(&ctx, false);
    assert!(h.state().agent.is_none());
    let handle = h.state_mut().agent_runtime.handle().unwrap();
    assert_eq!(handle.block_on(async { 7 }), 7);
    let task = handle.spawn(async { 8 });
    assert_eq!(handle.block_on(task).unwrap(), 8);
}

#[test]
fn the_bridge_entry_names_the_running_editor() {
    let (h, _root) = served();
    let server = h.state().agent.as_ref().unwrap();
    let (name, token) = server.secrets();
    let entry = server.bridge_entry();
    assert_eq!(entry.args, ["mcp", "--attach", name.as_str()]);
    assert_eq!(
        entry.env,
        [("NAVES_MCP_TOKEN".to_string(), token)],
        "the token, and nothing else"
    );
    assert!(!entry.command.as_os_str().is_empty());
    // the agent is told the guide of the editor (`Host::guide`), filled in, not the standalone one
    assert_eq!(entry.guide, crate::mcp::host::editor_guide());
    assert!(
        entry.guide.contains("## Tools"),
        "the guide, not an empty text"
    );
}

#[test]
fn a_dropped_edit_call_is_never_applied() {
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    let mut a = agent(true);
    let (way, _) = a.roads();
    let way = way.clone();
    let host = a.host.clone();
    {
        let _in_runtime = a.rt.enter();
        let mut call = Box::pin(
            host.edit_request("Deleted a way".to_string(), move |edits, _| {
                edits.delete_way(&way, By::Ai)
            }),
        );
        // one poll queues the request; then the call is dropped, as when the agent hangs up
        let mut cx = Context::from_waker(Waker::noop());
        assert!(matches!(call.as_mut().poll(&mut cx), Poll::Pending));
    }
    a.h.run_steps(3);
    let session = a.app().edit.session().unwrap();
    assert!(!session.can_undo());
    assert!(!a.dir.join("edits/ways.toml").exists());
}

// ---- the project's OSM copy ----

#[test]
fn osm_import_through_the_editor_runs_once_and_the_editor_reloads() {
    let mut a = agent(true);
    let up_to_date =
        serde_json::from_str::<Value>(&text(&a.call("osm_import", &json!({})))).unwrap();
    assert_eq!(up_to_date["outcome"], "up_to_date", "{up_to_date}");
    // the button's import is running: the agent's is refused, not queued
    a.app_mut().start_osm_import(true).unwrap();
    // no frame runs between the two calls, so the import cannot have ended
    let (reply, mut refused) = tokio::sync::oneshot::channel();
    a.app_mut().osm_import_for_agent(true, reply);
    assert_eq!(
        refused.try_recv().unwrap().unwrap_err(),
        "An import is already running in the editor"
    );
    step_briefly(&mut a, |a| !a.app().osm_import_running());
    // an agent's refresh runs as the button's and the editor reads its map data again
    let refreshed =
        serde_json::from_str::<Value>(&text(&a.call("osm_import", &json!({"refresh": true}))))
            .unwrap();
    assert_eq!(refreshed["outcome"], "refreshed", "{refreshed}");
    assert!(refreshed["nodes"].as_u64().unwrap() > 0);
    assert!(
        a.app()
            .osm
            .status
            .as_ref()
            .is_some_and(|(failed, t)| !failed && t.starts_with("Refreshed"))
    );
    step_until(&mut a.h, |h| h.state().edit.session().is_some());
}

#[test]
fn the_editor_answers_the_osm_tools() {
    let mut a = agent(true);
    let counts = serde_json::from_str::<Value>(&text(&a.call("osm_kinds", &json!({})))).unwrap();
    assert!(counts["road"].as_u64().unwrap() > 0, "{counts}");
    let features = a.call(
        "osm_features",
        &json!({"kind": "road", "x0": 0, "y0": 0, "x1": 1500, "y1": 1500}),
    );
    let features = serde_json::from_str::<Value>(&text(&features)).unwrap();
    assert_ne!(features["features"].as_array().unwrap().len(), 0);
    // without a manifest there is no copy
    std::fs::remove_file(a.dir.join("osm/copy.toml")).unwrap();
    let gone = a.call("osm_kinds", &json!({}));
    assert_eq!(gone.is_error, Some(true));
    assert!(text(&gone).contains("osm_import"));
}

#[test]
fn an_agent_build_during_an_import_is_answered_at_once() {
    let mut a = agent(true);
    a.app_mut().start_osm_import(true).unwrap();
    // no frame runs in between, so the import still runs; the call must not wait for a later build
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    a.app_mut().build_for_agent(reply);
    assert_eq!(
        answer.try_recv().unwrap().unwrap_err(),
        "An import is running; wait for it to end"
    );
    assert!(a.app().build_replies.is_empty());
    assert!(!a.app().building());
    step_briefly(&mut a, |a| !a.app().osm_import_running());
}

/// The id a stroke gets after an earlier stroke was undone: ids of the terrain edits are never given again either.
#[test]
fn undo_never_hands_out_a_terrain_id_again() {
    use naves_core::edits::{BrushTool, NewStroke, Stage};
    let stroke = || NewStroke {
        tool: BrushTool::Raise,
        points: vec![(47.5, 12.9), (47.5, 12.91)],
        radius_m: 10.0,
        strength: 1.0,
        stage: Stage::Ground,
        by: By::User,
    };
    let mut a = agent(true);
    let mut first = 0;
    a.app_mut()
        .edit_terrain(|edits, _| {
            first = edits.add_stroke(stroke())?;
            Ok(())
        })
        .unwrap();
    a.app_mut().undo();
    let mut second = 0;
    a.app_mut()
        .edit_terrain(|edits, _| {
            second = edits.add_stroke(stroke())?;
            Ok(())
        })
        .unwrap();
    assert!(second > first, "{second} was handed out before ({first})");
}

#[test]
fn an_agent_object_edit_is_one_undo_step() {
    use naves_core::edits::ObjectEdits;

    let mut a = agent(true);
    let args = json!({
        "model": "dz\\structures\\roads\\parts\\asf1_25.p3d",
        "point": [750, 750],
        "yaw_deg": 30,
    });
    let placed = json_of(&a.call("model_place", &args));
    assert_eq!(placed["by"], "ai");
    // on the map at once: the editor draws the models of its session
    assert_eq!(a.app().model_shapes().len(), 1);
    {
        let session = a.app().edit.session().unwrap();
        assert_eq!(session.source.objects.models.len(), 1);
        assert_eq!(session.source.objects.models[0].scale, 1.0);
        assert!(session.can_undo(), "one edit, one undo step");
    }
    let saved = ObjectEdits::load(&a.dir).unwrap();
    assert_eq!(saved.models.len(), 1);
    assert_eq!(saved.models[0].by, By::Ai);

    a.app_mut().undo();
    assert!(a.app().model_shapes().is_empty(), "the undo takes it away");
    assert_eq!(ObjectEdits::load(&a.dir).unwrap().models.len(), 0);
}

#[test]
fn an_agent_terrain_edit_shows_at_once_and_is_one_undo_step() {
    use naves_core::edits::{By, TerrainEdits};

    let mut a = agent(true);
    let args = json!({
        "kind": "pad",
        "points": [[700, 700], [760, 700], [760, 760], [700, 760]],
        "target": {"offset": 0.0},
    });
    let added = json_of(&a.call("terrain_shape_add", &args));
    assert_eq!(added["by"], "ai");
    let id = added["id"].as_u64().unwrap();
    {
        let session = a.app().edit.session().unwrap();
        assert!(
            session.source.terrain.shapes.iter().any(|s| s.id == id),
            "the editor holds the shape"
        );
        assert!(session.can_undo());
    }
    assert_eq!(TerrainEdits::load(&a.dir).unwrap().shapes.len(), 1);

    // the delete of the shape is one step of its own
    let deleted = json_of(&a.call("terrain_delete", &json!({ "id": id })));
    assert_eq!(deleted, json!({ "deleted": id }));
    assert_eq!(
        a.app().edit.session().unwrap().source.terrain.shapes.len(),
        0,
        "the delete took the shape away"
    );
    a.app_mut().undo();
    assert_eq!(
        a.app().edit.session().unwrap().source.terrain.shapes.len(),
        1,
        "the undo brings it back"
    );
    assert_eq!(TerrainEdits::load(&a.dir).unwrap().shapes[0].by, By::Ai);
}

#[test]
fn an_agent_object_delete_takes_its_earthwork_with_it() {
    use naves_core::edits::{Attached, Height, NewShape, ObjectEdits, ShapeKind, Stage};

    let mut a = agent(true);
    let args = json!({
        "model": "dz\\structures\\roads\\parts\\asf1_25.p3d",
        "point": [750, 750],
    });
    let id = json_of(&a.call("model_place", &args))["id"]
        .as_u64()
        .unwrap();
    // the earthwork the build makes for a placed piece: a pad attached to the model
    a.app_mut()
        .edit_snapshot(|snapshot, _| {
            snapshot
                .terrain
                .add_shape(NewShape {
                    kind: ShapeKind::Pad,
                    ring: vec![
                        (47.55, 12.97),
                        (47.551, 12.97),
                        (47.551, 12.971),
                        (47.55, 12.971),
                    ],
                    line: Vec::new(),
                    width_m: None,
                    target: Some(Height::Offset(0.0)),
                    from: None,
                    to: None,
                    height_m: None,
                    blend_m: 4.0,
                    stage: Stage::Ground,
                    attached: Some(Attached::Model(id)),
                    by: By::User,
                })
                .map(|_| ())
        })
        .unwrap();

    let deleted = json_of(&a.call("object_delete", &json!({ "id": id })));
    assert_eq!(deleted, json!({ "deleted": id }));
    {
        let session = a.app().edit.session().unwrap();
        assert_eq!(session.source.objects.models.len(), 0, "the model went");
        assert_eq!(
            session.source.terrain.shapes.len(),
            0,
            "its earthwork went with it"
        );
    }
    assert_eq!(ObjectEdits::load(&a.dir).unwrap().models.len(), 0);
    // one undo step puts both back
    a.app_mut().undo();
    let session = a.app().edit.session().unwrap();
    assert_eq!(session.source.objects.models.len(), 1);
    assert_eq!(session.source.terrain.shapes.len(), 1);
}

#[test]
fn an_agent_asking_for_the_surfaces_without_the_copy_is_refused() {
    let mut a = agent(true);
    // the copy goes; the editor reads its map again and draws it without the OpenStreetMap ground
    std::fs::remove_file(a.dir.join("osm/copy.toml")).unwrap();
    a.app_mut().reload_heightmap();
    step_until(
        &mut a.h,
        |h| matches!(&h.state().heightmap, HeightmapState::Ready(d) if d.copy_problem.is_some()),
    );
    let args = json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 100, "overlay": "surface"});
    let refused = a.call("render_topdown", &args);
    assert_eq!(refused.is_error, Some(true));
    let why = text(&refused);
    assert!(why.contains("OpenStreetMap copy"), "{why}");
    assert!(why.contains("osm_import tool"), "{why}");
    // the heights do not need the copy
    let args = json!({"x0": 0, "y0": 0, "x1": 750, "y1": 750, "px": 100, "overlay": "hillshade"});
    assert_eq!(image_width(&a.call("render_topdown", &args)), 100);
}
