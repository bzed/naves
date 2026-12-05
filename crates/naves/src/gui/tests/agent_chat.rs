// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The agent chat in the editor: the conversation, the first message that starts the agent, and the project files
//! that the agent changed during a turn. The agent is an in-process fake behind `AgentClient::start_in_process`.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_client_protocol::Agent;
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema as v1;
use naves_core::edits::{By, HeightMode, NewModel, ObjectEdits, WayEdits};
use naves_core::heightmap::MapGeo;
use naves_core::prefs::AgentCommand;
use tempfile::TempDir;
use tokio::io::DuplexStream;
use tokio::runtime::Runtime;

use super::*;
use crate::agent::client::{EDITOR_FAILED_NOTE, NO_EDITOR_NOTE};
use crate::agent::events::{AgentState, Event, ToolCallView, ToolContentView};
use crate::gui::agent_panel;
use crate::gui::conversation::{Conversation, Entry};
use crate::gui::edit::hit::Target;
use crate::gui::levels::Level;
use crate::gui::selection::Selection;
use crate::gui::viewport::{ViewFocus, WorldPoint};

/// The fake agent: it answers every prompt with "done" after it ran `on_prompt`.
pub(super) struct Fake {
    _rt: Runtime,
    /// The text blocks of each prompt it got.
    pub(super) prompts: Arc<Mutex<Vec<Vec<String>>>>,
    /// The settings it was asked to change, by option id.
    pub(super) sets: Arc<Mutex<Vec<(String, v1::SessionConfigOptionValue)>>>,
    /// Gets a message when the fake sees its input end.
    ended: Receiver<()>,
}

fn fake(on_prompt: impl Fn() + Send + Sync + 'static) -> (Fake, DuplexStream) {
    fake_with(true, Vec::new(), on_prompt)
}

/// The fake agent of `fake()`; without `answer` it never answers a prompt, so that it is still working when the
/// test stops it. `options` is what it answers `session/new` with as its settings (spec 5.9).
fn fake_with(
    answer: bool,
    options: Vec<v1::SessionConfigOption>,
    on_prompt: impl Fn() + Send + Sync + 'static,
) -> (Fake, DuplexStream) {
    fake_named("fake", answer, options, on_prompt)
}

/// [`fake_with`], calling itself `name` when the editor asks who it is: the header shows that name.
pub(super) fn fake_named(
    name: &str,
    answer: bool,
    options: Vec<v1::SessionConfigOption>,
    on_prompt: impl Fn() + Send + Sync + 'static,
) -> (Fake, DuplexStream) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (client_end, agent_end) = tokio::io::duplex(64 * 1024);
    let (read, write) = tokio::io::split(agent_end);
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&prompts);
    let sets: Arc<Mutex<Vec<(String, v1::SessionConfigOptionValue)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let changed = Arc::clone(&sets);
    let on_prompt = Arc::new(on_prompt);
    let (ended_tx, ended) = channel();
    // the reply the fake gives `initialize`, cloned per call: an agent answers it once per connection
    let who = name.to_owned();
    rt.spawn(async move {
        let for_session = options.clone();
        let for_set = (options, Arc::clone(&changed));
        let _ended = Agent
            .v1()
            .on_receive_request(
                async move |_: v1::InitializeRequest, responder, _cx| {
                    responder.respond(
                        v1::InitializeResponse::new(ProtocolVersion::V1)
                            .agent_info(v1::Implementation::new(who.clone(), "1")),
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |_: v1::NewSessionRequest, responder, _cx| {
                    responder.respond(
                        v1::NewSessionResponse::new("s1").config_options(for_session.clone()),
                    )
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: v1::SetSessionConfigOptionRequest, responder, _cx| {
                    let (options, changed) = &for_set;
                    changed
                        .lock()
                        .unwrap()
                        .push((request.config_id.to_string(), request.value.clone()));
                    responder.respond(v1::SetSessionConfigOptionResponse::new(with_current(
                        options, &request,
                    )))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: v1::PromptRequest, responder, cx| {
                    let blocks = request
                        .prompt
                        .iter()
                        .filter_map(|b| match b {
                            v1::ContentBlock::Text(t) => Some(t.text.clone()),
                            _ => None,
                        })
                        .collect();
                    seen.lock().unwrap().push(blocks);
                    on_prompt();
                    if !answer {
                        // still working: the test stops the agent in the middle of the turn
                        return std::future::pending().await;
                    }
                    cx.send_notification(v1::SessionNotification::new(
                        "s1",
                        v1::SessionUpdate::AgentMessageChunk(
                            v1::ContentChunk::new("done".into())
                                .message_id(v1::MessageId::new("m1")),
                        ),
                    ))?;
                    responder.respond(v1::PromptResponse::new(v1::StopReason::EndTurn))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_to(crate::agent::transport::lines(read, write))
            .await;
        // the connection ended: its input is closed
        ended_tx.send(()).ok();
    });
    (
        Fake {
            _rt: rt,
            prompts,
            sets,
            ended,
        },
        client_end,
    )
}

/// The settings of the fake after it was asked to change one: the option that was named carries the new value.
fn with_current(
    options: &[v1::SessionConfigOption],
    request: &v1::SetSessionConfigOptionRequest,
) -> Vec<v1::SessionConfigOption> {
    let current = request
        .value
        .as_value_id()
        .map(ToString::to_string)
        .unwrap_or_default();
    options
        .iter()
        .map(|option| {
            let mut option = option.clone();
            if option.id == request.config_id
                && let v1::SessionConfigKind::Select(select) = &option.kind
            {
                option.kind = v1::SessionConfigKind::Select(v1::SessionConfigSelect::new(
                    current.clone(),
                    select.options.clone(),
                ));
            }
            option
        })
        .collect()
}

/// An app whose agent is the fake.
pub(super) struct Chat {
    pub(super) h: Harness<'static, NavesApp>,
    pub(super) fake: Fake,
    pub(super) dir: PathBuf,
    _root: TempDir,
}

fn chat(roads: bool, on_prompt: impl Fn(&Path) + Send + Sync + 'static) -> Chat {
    chat_with(roads, |dir| fake(move || on_prompt(&dir)))
}

/// The app of `chat()`, whose agent answers `session/new` with `options` as its settings (spec 5.9).
fn chat_with_settings(
    options: Vec<v1::SessionConfigOption>,
    on_prompt: impl Fn(&Path) + Send + Sync + 'static,
) -> Chat {
    chat_with(false, move |dir| {
        fake_with(true, options, move || on_prompt(&dir))
    })
}

/// The app of `chat()`, with the fake the test builds.
pub(super) fn chat_with(roads: bool, make: impl FnOnce(PathBuf) -> (Fake, DuplexStream)) -> Chat {
    let root = tempfile::tempdir().unwrap();
    let dir = if roads {
        with_roads(root.path())
    } else {
        project(root.path())
    };
    let mut app = app(root.path(), &dir);
    app.prefs.agent.use_agent = Some("fake".into());
    app.prefs.agent.agents = vec![AgentCommand {
        id: "fake".into(),
        name: "Fake".into(),
        command: "fake-agent".into(),
        args: Vec::new(),
        chosen: BTreeMap::default(),
        models: Vec::new(),
    }];
    let (fake, stream) = make(dir.clone());
    app.agent_fake = Some(stream);
    let mut h = state_harness(app);
    if roads {
        step_until(&mut h, |h| h.state().edit.session().is_some());
    }
    Chat {
        h,
        fake,
        dir,
        _root: root,
    }
}

impl Chat {
    pub(super) fn app(&self) -> &NavesApp {
        self.h.state()
    }

    pub(super) fn app_mut(&mut self) -> &mut NavesApp {
        self.h.state_mut()
    }

    /// Sends a message and steps until the fake answered and the turn is over.
    pub(super) fn say(&mut self, text: &str) {
        let ctx = self.h.ctx.clone();
        assert!(self.app_mut().agent_send(&ctx, text));
        step_until(&mut self.h, |h| {
            let chat = &h.state().chat;
            chat.state == AgentState::Ready
                && chat
                    .entries
                    .iter()
                    .any(|e| matches!(e, Entry::Agent { text, .. } if text == "done"))
        });
    }
}

fn note(text: &str) -> Event {
    Event::Note(text.to_string())
}

#[test]
fn the_first_message_starts_the_agent() {
    let mut c = chat(false, |_| {});
    assert!(c.app().agent_client.is_none());
    let ctx = c.h.ctx.clone();
    assert!(c.app_mut().agent_send(&ctx, "hello"));
    assert!(c.app().agent_client.is_some());
    assert_eq!(c.app().chat.state, AgentState::Starting);
    assert_eq!(c.app().chat.agent_name, "Fake");
    step_until(&mut c.h, |h| {
        h.state().chat.state == AgentState::Ready
            && h.state()
                .chat
                .entries
                .iter()
                .any(|e| matches!(e, Entry::Agent { .. }))
    });
    let prompts = c.fake.prompts.lock().unwrap();
    let blocks = prompts.first().unwrap();
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    assert!(blocks[0].contains("Project: Test"), "{blocks:?}");
    assert_eq!(blocks[1], "hello");
    let entries = &c.app().chat.entries;
    assert!(matches!(entries.front(), Some(Entry::User { text, .. }) if text == "hello"));
}

/// The notes of the conversation after the agent started and answered.
fn notes_after_start(c: &mut Chat) -> Vec<String> {
    let ctx = c.h.ctx.clone();
    assert!(c.app_mut().agent_send(&ctx, "hello"));
    step_until(&mut c.h, |h| {
        h.state().chat.state == AgentState::Ready
            && h.state()
                .chat
                .entries
                .iter()
                .any(|e| matches!(e, Entry::Agent { .. }))
    });
    c.app()
        .chat
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Note(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_agent_is_told_when_editor_access_is_off() {
    let mut c = chat(false, |_| {});
    c.app_mut().prefs.agent.editor_access = false;
    let notes = notes_after_start(&mut c);
    assert_eq!(notes, [NO_EDITOR_NOTE]);
    assert!(notes[0].ends_with("is off."), "{notes:?}");
}

#[test]
fn the_agent_is_told_when_the_editors_connection_did_not_start() {
    let mut c = chat(false, |_| {});
    c.app_mut().prefs.agent.editor_access = true;
    c.app_mut().agent = None;
    c.app_mut().agent_error = Some("no socket".into());
    let notes = notes_after_start(&mut c);
    assert_eq!(notes, [EDITOR_FAILED_NOTE]);
    assert!(!notes[0].contains("is off"), "{notes:?}");
}

#[test]
fn no_agent_set_up_says_where() {
    let mut c = chat(false, |_| {});
    c.app_mut().prefs.agent.agents.clear();
    let ctx = c.h.ctx.clone();
    assert!(!c.app_mut().agent_send(&ctx, "hello"));
    assert!(c.app().agent_client.is_none());
    assert!(c.app().agent_fake.is_some(), "no agent was started");
    assert_eq!(
        c.app().chat.entries,
        [Entry::Note(
            "No agent is set up. Choose one in Settings → Agent.".to_string()
        )]
    );
    // the same when the chosen id names no agent of the list
    c.app_mut().prefs.agent.use_agent = Some("gone".into());
    assert!(!c.app_mut().agent_send(&ctx, "hello"));
}

/// The example binary of the fake ACP agent, which `cargo test --all-targets` builds next to the test executable.
fn fake_acp_agent() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let name = format!("fake_acp_agent{}", std::env::consts::EXE_SUFFIX);
    let path = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples")
        .join(name);
    assert!(
        path.exists(),
        "{} is missing; run `cargo build --examples`",
        path.display()
    );
    path
}

#[test]
fn an_agent_that_exits_at_start_shows_its_error() {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut app = app(root.path(), &dir);
    // a real program, not the in-process fake: it says what it did not take and ends before it answers anything
    app.prefs.agent.use_agent = Some("fake".into());
    app.prefs.agent.agents = vec![AgentCommand {
        id: "fake".into(),
        name: "Fake".into(),
        command: fake_acp_agent(),
        args: vec!["exit-at-start".into()],
        chosen: BTreeMap::default(),
        models: Vec::new(),
    }];
    let mut h = state_harness(app);
    // the agent of the settings starts as the panel opens, so the reason it could not run comes without a message
    h.state_mut().toggle_chat();
    let deadline = Instant::now() + Duration::from_secs(30);
    while h.state().chat.stderr_tail.is_none() || h.state().chat.state != AgentState::Stopped {
        assert!(
            Instant::now() < deadline,
            "the agent of the settings did not start and end: {:?}",
            h.state().chat.entries
        );
        h.step();
        std::thread::yield_now();
    }
    let rows: Vec<String> = h
        .state()
        .chat
        .entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Note(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(
        rows.iter()
            .any(|row| row.contains("unrecognized arguments")),
        "the conversation says why the agent ended: {rows:?}"
    );
    // the panel says only that it is open; the header offers to start the agent again
    assert_eq!(agent_panel::toggle_state(h.state()).0, "Agent");
    assert_eq!(agent_panel::restart_word(h.state()), "Start again");
}

#[test]
fn the_context_block_says_what_is_shown() {
    let mut c = chat(false, |_| {});
    c.app_mut().views.active_mut().set_focus(ViewFocus {
        center: WorldPoint { x: 400.0, y: 300.0 },
        span_m: 200.0,
    });
    c.app_mut().panel.active = Level::Roads;
    c.app_mut().selection = Some(Selection {
        level: Level::Roads,
        title: "road".into(),
        rows: Vec::new(),
        origin: None,
        at: WorldPoint { x: 10.126, y: 20.0 },
        span_m: None,
        target: Some(Target::Way(4_000_000_001)),
    });
    c.app_mut().hover = Some(WorldPoint { x: 401.234, y: 2.0 });
    let block = c.app().agent_context();
    let lines: Vec<&str> = block.lines().collect();
    assert_eq!(lines.len(), 5, "{block}");
    assert_eq!(lines[0], "Project: Test");
    assert!(lines[1].starts_with("View: "), "{block}");
    assert_eq!(lines[2], "Level: level.roads");
    assert!(
        lines[3].starts_with("Selection: road at 10.13, 20"),
        "{block}"
    );
    assert!(lines[3].contains("level.roads"), "{block}");
    assert_eq!(lines[4], "Pointer: 401.23, 2");
    c.app_mut().selection = None;
    c.app_mut().hover = None;
    let block = c.app().agent_context();
    assert!(block.contains("Selection: none"), "{block}");
    assert!(block.contains("Pointer: not over the map"), "{block}");
}

#[test]
fn the_conversation_keeps_its_cap() {
    let mut conversation = Conversation::default();
    for i in 0..4001 {
        conversation.apply(note(&format!("note {i}")));
    }
    assert_eq!(conversation.entries.len(), 4000);
    assert_eq!(conversation.dropped, 1);
    assert_eq!(
        conversation.entries.front(),
        Some(&Entry::Note("note 1".into()))
    );
}

#[test]
fn the_conversation_keeps_its_byte_budget() {
    use crate::gui::conversation::MAX_BYTES;
    let mut conversation = Conversation::default();
    let mib = 1024 * 1024;
    // far more than the budget, in messages of 1 MiB
    for message in 0..(2 * MAX_BYTES / mib) as u64 {
        conversation.apply(Event::Text {
            message,
            text: "x".repeat(mib),
        });
    }
    assert!(
        conversation.bytes() <= MAX_BYTES,
        "{}",
        conversation.bytes()
    );
    assert!(conversation.dropped > 0);
    // the newest message is the one that is kept
    let Some(Entry::Agent { message, .. }) = conversation.entries.back() else {
        panic!("{:?}", conversation.entries.back());
    };
    assert_eq!(*message, (2 * MAX_BYTES / mib) as u64 - 1);
    // text that is added to a message counts too
    let before = conversation.bytes();
    conversation.apply(Event::Text {
        message: *message,
        text: "y".repeat(mib),
    });
    assert!(conversation.bytes() >= before.min(MAX_BYTES - mib));
    assert!(conversation.bytes() <= MAX_BYTES);
    // and starting over resets it
    conversation.clear();
    assert_eq!(conversation.bytes(), 0);
}

#[test]
fn chunks_of_one_message_are_joined() {
    let mut conversation = Conversation::default();
    for (message, text) in [(1, "Hel"), (1, "lo"), (2, "again")] {
        conversation.apply(Event::Text {
            message,
            text: text.into(),
        });
    }
    let texts: Vec<_> = conversation
        .entries
        .iter()
        .map(|e| match e {
            Entry::Agent { text, .. } => text.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(texts, ["Hello", "again"]);
}

#[test]
fn a_tool_update_keeps_its_content_unless_it_brings_new() {
    let call = |status: &str, content: Vec<ToolContentView>| {
        Event::ToolCall(ToolCallView {
            id: "t1".into(),
            title: "Run".into(),
            kind: "other".into(),
            status: status.into(),
            content,
        })
    };
    let mut conversation = Conversation::default();
    conversation.apply(call("pending", vec![ToolContentView::Text("one".into())]));
    conversation.apply(call("in_progress", Vec::new()));
    let Some(Entry::Tool(view)) = conversation.entries.front() else {
        panic!("{:?}", conversation.entries);
    };
    assert_eq!(
        (view.status.as_str(), view.content.len()),
        ("in_progress", 1)
    );
    conversation.apply(call("completed", vec![ToolContentView::Text("two".into())]));
    let Some(Entry::Tool(view)) = conversation.entries.front() else {
        panic!();
    };
    assert_eq!(view.content, [ToolContentView::Text("two".into())]);
    assert_eq!(conversation.entries.len(), 1);
}

/// Deletes the first way of the project as the agent would: by writing `edits/ways.toml`.
fn write_a_deletion(dir: &Path) {
    let project = Project::load(dir).unwrap();
    let source = naves_export::generate::read_source(dir, &project).unwrap();
    let way = source.extract.ways.first().unwrap().clone();
    let mut edits = WayEdits::default();
    edits.delete_way(&way, By::User).unwrap();
    edits.save(dir).unwrap();
}

#[test]
fn an_edit_file_changed_by_the_agent_is_one_undo_step() {
    let mut c = chat(true, write_a_deletion);
    assert!(!c.app().edit.session().unwrap().can_undo());
    c.say("delete a road");
    let session = c.app().edit.session().unwrap();
    assert_eq!(session.source.edits.ways.len(), 1);
    assert!(session.can_undo() && session.dirty);
    assert_eq!(WayEdits::load(&c.dir).unwrap().ways.len(), 1);
    c.app_mut().undo();
    let session = c.app().edit.session().unwrap();
    assert_eq!(session.source.edits.ways.len(), 0);
    assert!(!session.can_undo(), "one step only");
    assert_eq!(WayEdits::load(&c.dir).unwrap().ways.len(), 0);
}

/// Writes one brush stroke to `edits/terrain.toml`, as an agent with file tools would.
fn write_a_stroke(dir: &Path) {
    use naves_core::edits::{BrushTool, NewStroke, Stage, TerrainEdits};
    let mut edits = TerrainEdits::default();
    edits
        .add_stroke(NewStroke {
            tool: BrushTool::Raise,
            points: vec![(47.5, 12.9), (47.5, 12.91)],
            radius_m: 10.0,
            strength: 1.0,
            stage: Stage::Ground,
            by: By::Ai,
        })
        .unwrap();
    edits.save(dir).unwrap();
}

#[test]
fn a_terrain_file_changed_by_the_agent_is_one_undo_step() {
    use naves_core::edits::TerrainEdits;
    let mut c = chat(true, write_a_stroke);
    assert!(!c.app().edit.session().unwrap().can_undo());
    c.say("raise the ground");
    let session = c.app().edit.session().unwrap();
    assert_eq!(session.source.terrain.strokes.len(), 1);
    assert!(session.can_undo() && session.dirty);
    assert_eq!(TerrainEdits::load(&c.dir).unwrap().strokes.len(), 1);
    c.app_mut().undo();
    let session = c.app().edit.session().unwrap();
    assert_eq!(session.source.terrain.strokes.len(), 0);
    assert!(!session.can_undo(), "one step only");
    assert_eq!(TerrainEdits::load(&c.dir).unwrap().strokes.len(), 0);
}

#[test]
fn both_files_changed_are_one_undo_step() {
    use naves_core::edits::TerrainEdits;
    let mut c = chat(true, |dir| {
        write_a_deletion(dir);
        write_a_stroke(dir);
    });
    let ways_before = c.app().edit.session().unwrap().source.edits.clone();
    assert_eq!(
        c.app().edit.session().unwrap().source.terrain.strokes.len(),
        0
    );
    c.say("delete a road and raise the ground");
    let session = c.app().edit.session().unwrap();
    assert_eq!(session.source.edits.ways.len(), 1);
    assert_eq!(session.source.terrain.strokes.len(), 1);
    c.app_mut().undo();
    let session = c.app().edit.session().unwrap();
    assert_eq!(session.source.edits.ways, ways_before.ways);
    assert_eq!(
        session.source.terrain.strokes.len(),
        0,
        "the stroke is taken back too"
    );
    assert!(!session.can_undo(), "one step for both files");
    assert_eq!(WayEdits::load(&c.dir).unwrap().ways.len(), 0);
    assert_eq!(TerrainEdits::load(&c.dir).unwrap().strokes.len(), 0);
}

/// A model of the fixture's `(750, 750)`, placed by `by`.
fn a_model(frame: &MapGeo, by: By) -> NewModel {
    NewModel {
        model: "dz\\structures\\roads\\parts\\asf1_25.p3d".to_string(),
        at: frame.to_geo(750.0, 750.0).unwrap(),
        yaw_deg: 0.0,
        scale: 1.0,
        height: HeightMode::Ground,
        earthwork: None,
        by,
    }
}

/// Places one model in `edits/objects.toml`, as an agent with file tools would.
fn write_a_model(dir: &Path) {
    let project = Project::load(dir).unwrap();
    let source = naves_export::generate::read_source(dir, &project).unwrap();
    let mut edits = ObjectEdits::default();
    edits.add_model(a_model(&source.frame, By::Ai)).unwrap();
    edits.save(dir).unwrap();
}

#[test]
fn an_objects_file_changed_by_the_agent_is_one_undo_step() {
    let mut c = chat(true, write_a_model);
    assert!(!c.app().edit.session().unwrap().can_undo());
    c.say("place a model");
    let session = c.app().edit.session().unwrap();
    assert_eq!(session.source.objects.models.len(), 1);
    assert!(session.can_undo() && session.dirty);
    assert_eq!(ObjectEdits::load(&c.dir).unwrap().models.len(), 1);
    c.app_mut().undo();
    let session = c.app().edit.session().unwrap();
    assert_eq!(session.source.objects.models.len(), 0);
    assert!(!session.can_undo(), "one step only");
    assert_eq!(ObjectEdits::load(&c.dir).unwrap().models.len(), 0);
}

#[test]
fn a_damaged_objects_file_is_a_problem() {
    let mut c = chat(true, |dir| {
        std::fs::create_dir_all(dir.join("edits")).unwrap();
        std::fs::write(dir.join("edits/objects.toml"), "this is [not toml").unwrap();
    });
    let before = c.app().edit.session().unwrap().source.objects.clone();
    c.say("break the models");
    c.h.step();
    let rows = &c.app().problems.rows;
    let row = rows
        .iter()
        .find(|p| {
            p.message
                .starts_with("The agent left edits/objects.toml damaged: ")
        })
        .expect("the damaged file is a problem");
    assert_eq!(row.level, Some(Level::Objects));
    assert_eq!(
        c.app().edit.session().unwrap().source.objects,
        before,
        "the editor keeps its edits"
    );
}

#[test]
fn a_damaged_terrain_file_is_a_problem() {
    let mut c = chat(true, |dir| {
        std::fs::create_dir_all(dir.join("edits")).unwrap();
        std::fs::write(dir.join("edits/terrain.toml"), "this is [not toml").unwrap();
    });
    let before = c.app().edit.session().unwrap().source.terrain.clone();
    c.say("break the ground");
    c.h.step();
    let rows = &c.app().problems.rows;
    let row = rows
        .iter()
        .find(|p| {
            p.message
                .starts_with("The agent left edits/terrain.toml damaged: ")
        })
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert!(
        row.message
            .ends_with(". The editor keeps its edits; Ctrl+Z still works."),
        "{}",
        row.message
    );
    assert_eq!(row.level, Some(Level::Terrain), "{row:?}");
    assert_eq!(c.app().edit.session().unwrap().source.terrain, before);
    assert_eq!(
        std::fs::read_to_string(c.dir.join("edits/terrain.toml")).unwrap(),
        "this is [not toml",
        "the file is not overwritten"
    );
}

#[test]
fn switching_access_during_a_chat_says_the_editor_is_lost() {
    let mut c = chat(false, |_| {});
    let ctx = c.h.ctx.clone();
    assert!(c.app_mut().agent_send(&ctx, "hello"));
    step_until(&mut c.h, |h| h.state().chat.state == AgentState::Ready);
    assert!(!c.app().chat.lost());
    c.app_mut().set_agent_access(&ctx, false);
    assert!(c.app().chat.lost());
    assert_eq!(lost_entries(&c), 1, "the chat says it");
    // switching on again is the same loss for the agent that is still running: said once per chat
    c.app_mut().set_agent_access(&ctx, true);
    assert_eq!(lost_entries(&c), 1);
    c.app_mut().agent_new_chat();
    assert!(!c.app().chat.lost(), "a new chat gives the editor again");
    assert_eq!(lost_entries(&c), 0);
}

/// How many entries of the conversation say that the agent lost the editor.
fn lost_entries(c: &Chat) -> usize {
    c.app()
        .chat
        .entries
        .iter()
        .filter(|e| matches!(e, Entry::Lost))
        .count()
}

#[test]
fn a_damaged_edit_file_is_a_problem() {
    let mut c = chat(true, |dir| {
        std::fs::create_dir_all(dir.join("edits")).unwrap();
        std::fs::write(dir.join("edits/ways.toml"), "this is [not toml").unwrap();
    });
    let before = c.app().edit.session().unwrap().source.edits.clone();
    c.say("break it");
    c.h.step();
    let rows = &c.app().problems.rows;
    let row = rows
        .iter()
        .find(|p| {
            p.message
                .starts_with("The agent left edits/ways.toml damaged: ")
        })
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert!(
        row.message
            .ends_with(". The editor keeps its edits; Ctrl+Z still works."),
        "{}",
        row.message
    );
    assert_eq!(c.app().edit.session().unwrap().source.edits, before);
    assert_eq!(
        std::fs::read_to_string(c.dir.join("edits/ways.toml")).unwrap(),
        "this is [not toml",
        "the file is not overwritten"
    );
}

#[test]
fn a_project_changed_by_the_agent_is_read_again() {
    let mut c = chat(false, |dir| {
        let mut project = Project::load(dir).unwrap();
        project.scale.height = 0.7;
        project.save(dir).unwrap();
    });
    assert!((c.app().form.project.scale.height - 0.7).abs() > 0.01);
    c.say("make it flatter");
    assert!((c.app().form.project.scale.height - 0.7).abs() < 1e-9);
    assert!((Project::load(&c.dir).unwrap().scale.height - 0.7).abs() < 1e-9);
}

#[test]
fn closing_the_project_stops_the_agent() {
    let c = chat(false, |_| {});
    let Chat { mut h, fake, .. } = c;
    let ctx = h.ctx.clone();
    assert!(h.state_mut().agent_send(&ctx, "hello"));
    step_until(&mut h, |h| h.state().chat.state == AgentState::Ready);
    drop(h);
    fake.ended
        .recv_timeout(Duration::from_secs(60))
        .expect("the agent saw its input end");
}

#[test]
fn a_new_chat_starts_empty() {
    let mut c = chat(false, |_| {});
    c.say("hello");
    assert!(c.app().chat.entries.len() >= 2);
    c.app_mut().agent_new_chat();
    assert!(c.app().chat.entries.is_empty());
    assert_eq!(c.app().chat.dropped, 0);
}

#[test]
fn stop_does_not_block_the_frame() {
    // an agent that never answers: the session is still working when it is stopped
    let mut c = chat_with(false, |_| fake_with(false, Vec::new(), || {}));
    let ctx = c.h.ctx.clone();
    assert!(c.app_mut().agent_send(&ctx, "hello"));
    step_until(&mut c.h, |h| h.state().chat.state == AgentState::Working);
    let started = Instant::now();
    c.app_mut().agent_stop();
    assert_eq!(c.app().chat.state, AgentState::Stopped);
    assert_eq!(
        c.app().agents_stopping.len(),
        1,
        "the agent is held until its session is over"
    );
    c.h.step();
    let held = started.elapsed();
    assert!(
        held < Duration::from_millis(100),
        "stopping held the frame for {held:?}"
    );
    // the session ends in its own task: the entry goes on a later frame
    step_until(&mut c.h, |h| h.state().agents_stopping.is_empty());
    assert!(c.app().agent_client.is_none());
}

#[test]
fn an_answer_is_written_down_and_a_turn_end_closes_open_questions() {
    use crate::agent::events::{QuestionOption, QuestionView};
    let question = |request| {
        Event::Question(QuestionView {
            request,
            title: "Run it?".into(),
            options: vec![QuestionOption {
                id: "yes".into(),
                name: "Allow once".into(),
                kind: "allow_once".into(),
            }],
        })
    };
    let mut c = chat(false, |_| {});
    c.app_mut().chat.apply(question(1));
    c.app_mut().chat.apply(question(2));
    c.app_mut().agent_answer(1, Some("yes".into()));
    c.app_mut().agent_cancel();
    c.app_mut().chat.apply(Event::TurnEnded {
        stop: "end_turn".into(),
    });
    let answers: Vec<_> = c
        .app()
        .chat
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Question(_, answer) => answer.clone(),
            _ => None,
        })
        .collect();
    assert_eq!(answers, ["Allow once", "Cancelled"]);
    c.app_mut().agent_stop();
    assert_eq!(c.app().chat.state, AgentState::Stopped);
}

#[test]
fn a_damaged_project_file_is_a_problem_and_the_form_stays() {
    let mut c = chat(false, |dir| {
        std::fs::write(dir.join("naves.toml"), "this is [not toml").unwrap();
    });
    let before = c.app().form.project.clone();
    c.say("break it");
    c.h.step();
    let rows = &c.app().problems.rows;
    let row = rows
        .iter()
        .find(|p| p.message.starts_with("The agent left naves.toml damaged: "))
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert!(
        row.message.ends_with(". The editor keeps its settings."),
        "{}",
        row.message
    );
    assert_eq!(c.app().form.project, before);
}

#[test]
fn an_edit_file_over_the_cap_is_damaged_without_being_parsed() {
    let mut c = chat(true, |dir| {
        std::fs::create_dir_all(dir.join("edits")).unwrap();
        // a comment parses as an empty edit set: only the size makes it damaged
        let text = "#".repeat(16 * 1024 * 1024 + 1);
        std::fs::write(dir.join("edits/ways.toml"), text).unwrap();
    });
    c.say("fill the disk");
    c.h.step();
    let rows = &c.app().problems.rows;
    let row = rows
        .iter()
        .find(|p| {
            p.message
                .starts_with("The agent left edits/ways.toml damaged: ")
        })
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert!(
        row.message.contains("larger than 16 MiB"),
        "{}",
        row.message
    );
}

#[test]
fn the_agents_row_keeps_the_other_edit_problems() {
    let mut c = chat(true, |dir| {
        std::fs::create_dir_all(dir.join("edits")).unwrap();
        std::fs::write(dir.join("edits/ways.toml"), "this is [not toml").unwrap();
    });
    c.app_mut()
        .set_edit_problem("The edit cannot be made: no".into());
    c.say("break it");
    c.h.step();
    let messages: Vec<_> = c
        .app()
        .problems
        .rows
        .iter()
        .map(|p| p.message.clone())
        .collect();
    assert!(
        messages.iter().any(|m| m == "The edit cannot be made: no"),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.starts_with("The agent left edits/ways.toml")),
        "{messages:?}"
    );
}

#[test]
fn a_message_during_a_turn_waits_its_turn() {
    // the client keeps a prompt that comes during a turn and sends it after the turn: both reach the agent, in order
    let mut c = chat(false, |_| {});
    let ctx = c.h.ctx.clone();
    assert!(c.app_mut().agent_send(&ctx, "first"));
    assert!(c.app_mut().agent_send(&ctx, "second"));
    step_until(&mut c.h, |h| {
        h.state()
            .chat
            .entries
            .iter()
            .filter(|e| matches!(e, Entry::Agent { .. }))
            .count()
            >= 1
            && h.state().chat.state == AgentState::Ready
            && c_prompts(&c.fake) == 2
    });
    let prompts = c.fake.prompts.lock().unwrap();
    let texts: Vec<_> = prompts.iter().filter_map(|p| p.last().cloned()).collect();
    assert_eq!(texts, ["first", "second"]);
    let users = c
        .app()
        .chat
        .entries
        .iter()
        .filter(|e| matches!(e, Entry::User { .. }))
        .count();
    assert_eq!(users, 2);
}

fn c_prompts(fake: &Fake) -> usize {
    fake.prompts.lock().unwrap().len()
}

#[test]
fn a_refused_setting_names_the_agent_in_the_conversation() {
    let mut conversation = Conversation::default();
    conversation.apply(Event::SettingRefused("the model is gone".into()));
    conversation.apply(Event::Started {
        name: "Mistral Vibe".into(),
        version: None,
    });
    conversation.apply(Event::SettingRefused("the model is gone".into()));
    let notes: Vec<&Entry> = conversation.entries.iter().collect();
    assert_eq!(
        notes,
        [
            &Entry::Note("The agent did not take this setting: the model is gone".into()),
            &Entry::Note("Mistral Vibe did not take this setting: the model is gone".into()),
        ]
    );
}

/// The settings `vibe-acp` 3.1.5 answers `session/new` with, cut to what the chat needs (spec 5.9).
fn options() -> Vec<v1::SessionConfigOption> {
    use v1::SessionConfigOptionCategory as Category;
    let choice = |value: &str, name: &str| {
        v1::SessionConfigSelectOption::new(value.to_owned(), name.to_owned())
    };
    vec![
        v1::SessionConfigOption::select(
            "mode",
            "Mode",
            "accept_edits",
            vec![choice("ask", "Ask"), choice("accept_edits", "Accept Edits")],
        )
        .category(Some(Category::Mode)),
        v1::SessionConfigOption::select(
            "model",
            "Model",
            "mistral-large-4",
            vec![
                choice("mistral-large-4", "Mistral Large 4"),
                choice("zai-glm-5-3", "GLM 5.3"),
            ],
        )
        .category(Some(Category::Model)),
        v1::SessionConfigOption::select(
            "thinking",
            "Thinking",
            "high",
            vec![choice("off", "Off"), choice("high", "High")],
        )
        .category(Some(Category::Other("thinking".to_owned()))),
    ]
}

#[test]
fn the_agents_models_are_remembered_and_its_model_is_sent() {
    use naves_core::prefs::ChosenValue;
    let mut c = chat_with_settings(options(), |_| {});
    c.say("hello");
    // the models the agent offered are in its settings, for the picker of the next start
    let agent = &c.app().prefs.agent.agents[0];
    assert_eq!(
        agent
            .models
            .iter()
            .map(|model| model.value.as_str())
            .collect::<Vec<_>>(),
        ["mistral-large-4", "zai-glm-5-3"]
    );
    assert_eq!(agent.models[1].name, "GLM 5.3");
    assert_eq!(agent.chosen, BTreeMap::new(), "nothing was chosen yet");

    // what the user picks for the agent is what its next session starts with
    c.app_mut().prefs.agent.agents[0]
        .chosen
        .insert("model".into(), ChosenValue::Value("zai-glm-5-3".into()));
    c.app_mut().agent_stop();
    step_until(&mut c.h, |h| h.state().agents_stopping.is_empty());
    let (second, stream) = fake_with(true, options(), || {});
    let sets = Arc::clone(&second.sets);
    c.app_mut().agent_fake = Some(stream);
    let ctx = c.h.ctx.clone();
    assert!(c.app_mut().agent_send(&ctx, "again"));
    step_until(&mut c.h, |_| !sets.lock().unwrap().is_empty());
    let made = second.sets.lock().unwrap().clone();
    assert_eq!(made.len(), 1, "only the remembered value is sent");
    assert_eq!(made[0].0, "model");
    assert_eq!(
        made[0].1,
        v1::SessionConfigOptionValue::value_id("zai-glm-5-3")
    );
}

#[test]
fn an_agent_without_a_model_setting_remembers_no_models() {
    let mut c = chat(false, |_| {});
    c.say("hello");
    assert_eq!(c.app().prefs.agent.agents[0].models, Vec::new());
    assert_eq!(c.app().prefs.agent.agents[0].chosen, BTreeMap::new());
}

// The conversation carried to the agent the chat switches to (spec 5.9).

/// The words the chat says when it switches (spec 5.9).
fn switched_to(name: &str) -> String {
    format!("Now talking to {name}. It gets the conversation so far with your next message.")
}

/// A step of the undo stack, taken from the app: a map edit row names one.
fn a_step(c: &mut Chat) -> crate::gui::edit::StepId {
    let way = c.app().edit.session().unwrap().source.extract.ways[0].clone();
    c.app_mut()
        .edit_way(|edits, _| edits.delete_way(&way, By::User))
        .unwrap();
    c.app()
        .edit
        .session()
        .unwrap()
        .last_step()
        .expect("the edit is a step")
}

#[test]
fn the_transcript_holds_what_was_said_and_changed() {
    let mut c = chat(true, |_| {});
    let step = a_step(&mut c);
    let mut conversation = Conversation::default();
    conversation.push(Entry::User {
        text: "make it flatter".into(),
        context: "View: x 0 to 1".into(),
        earlier: String::new(),
    });
    conversation.push(Entry::Thought {
        message: 1,
        text: "the north bank is steeper".into(),
    });
    conversation.apply(Event::Text {
        message: 1,
        text: "Flattened it.".into(),
    });
    conversation.apply(Event::ToolCall(ToolCallView {
        id: "t1".into(),
        title: "Raise the ground".into(),
        kind: "other".into(),
        status: "completed".into(),
        content: vec![ToolContentView::Text("raised".into())],
    }));
    conversation.push(Entry::MapEdit {
        label: "Changed way 8421".into(),
        step,
        at: None,
    });
    // an edit of the ground and one of the objects are carried the same way: the row says what changed
    conversation.push(Entry::MapEdit {
        label: "Added a brush stroke".into(),
        step,
        at: None,
    });
    conversation.push(Entry::MapEdit {
        label: "Placed a model".into(),
        step,
        at: None,
    });
    conversation.push(Entry::Note("A note".into()));
    // the words of the user and of the agent, and what the editor changed: no thoughts, tools or notes
    assert_eq!(
        conversation.transcript("Mistral Vibe"),
        "Earlier in this conversation the user talked to another agent, Mistral Vibe. What was said, oldest first:\n\
         User: make it flatter\n\
         Mistral Vibe: Flattened it.\n\
         Editor: Changed way 8421\n\
         Editor: Added a brush stroke\n\
         Editor: Placed a model"
    );
    // an agent that never said who it is is named in no line
    let mut one = Conversation::default();
    one.apply(Event::Text {
        message: 1,
        text: "done".into(),
    });
    assert_eq!(
        one.transcript(""),
        "Earlier in this conversation the user talked to another agent. What was said, oldest first:\n\
         The agent: done"
    );
    // nothing was said: nothing is carried
    assert_eq!(Conversation::default().transcript("Mistral Vibe"), "");
}

#[test]
fn the_transcript_keeps_its_newest_lines() {
    let mut conversation = Conversation::default();
    for i in 0..40 {
        conversation.apply(Event::Text {
            message: i,
            text: format!("{i} {}", "x".repeat(1_000)),
        });
    }
    let text = conversation.transcript("Mistral Vibe");
    let lines: Vec<&str> = text.lines().collect();
    assert!(text.chars().count() <= 32_000, "{}", text.chars().count());
    assert!(
        text.chars().count() > 30_000,
        "the whole budget is used: {}",
        text.chars().count()
    );
    assert!(
        lines[0].starts_with("Earlier in this conversation"),
        "{text}"
    );
    assert_eq!(lines[1], "(earlier messages left out)");
    // what is kept is the newest, and every line of it is whole
    assert!(
        lines
            .last()
            .is_some_and(|l| l.starts_with("Mistral Vibe: 39 ")),
        "{text}"
    );
    for line in &lines[2..] {
        assert!(line.starts_with("Mistral Vibe: "), "a line was cut: {line}");
    }
}

/// Adds an agent to the settings; the chat switches to it by its id.
fn add_agent(c: &mut Chat, id: &str, name: &str) {
    c.app_mut().prefs.agent.agents.push(AgentCommand {
        id: id.into(),
        name: name.into(),
        command: format!("{id}-agent").into(),
        args: Vec::new(),
        chosen: BTreeMap::default(),
        models: Vec::new(),
    });
}

/// Sends a message and steps until `fake` has it and its turn is over.
fn say_to(c: &mut Chat, fake: &Fake, text: &str) {
    let before = fake.prompts.lock().unwrap().len();
    let ctx = c.h.ctx.clone();
    assert!(c.app_mut().agent_send(&ctx, text));
    step_until(&mut c.h, |h| {
        h.state().chat.state == AgentState::Ready && fake.prompts.lock().unwrap().len() > before
    });
}

/// The notes of the conversation that say the chat talks to another agent now.
fn switch_notes(c: &Chat) -> Vec<String> {
    c.app()
        .chat
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Note(text) if text.starts_with("Now talking to") => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn switching_keeps_the_conversation_and_carries_it_once() {
    let mut c = chat(false, |_| {});
    c.say("hello");
    add_agent(&mut c, "other", "Other");
    let (second, stream) = fake_named("Other", true, Vec::new(), || {});
    c.app_mut().agent_fake = Some(stream);
    let ctx = c.h.ctx.clone();
    c.app_mut().agent_switch_to(&ctx, "other", None);
    // the agent that ran is over, and the new one starts at once so that its menus fill
    assert_eq!(c.app().agents_stopping.len(), 1, "the old agent leaves");
    assert!(
        c.app().agent_client.is_some(),
        "the new agent starts at once"
    );
    assert_eq!(c.app().prefs.agent.use_agent.as_deref(), Some("other"));
    step_until(&mut c.h, |h| h.state().chat.state == AgentState::Ready);
    // the conversation stays on screen, with the note at its end
    let entries: Vec<&Entry> = c.app().chat.entries.iter().collect();
    assert!(
        entries
            .iter()
            .any(|e| matches!(e, Entry::User { text, .. } if text == "hello")),
        "the message of the user stays: {entries:?}"
    );
    assert!(
        entries
            .iter()
            .any(|e| matches!(e, Entry::Agent { text, .. } if text == "done")),
        "the answer of the old agent stays: {entries:?}"
    );
    assert_eq!(switch_notes(&c), [switched_to("Other")]);

    // the next message carries the block, in front of the context
    say_to(&mut c, &second, "what did we talk about?");
    let blocks = second.prompts.lock().unwrap()[0].clone();
    assert_eq!(blocks.len(), 3, "{blocks:?}");
    // it names the agent that answered, as that agent called itself
    assert_eq!(
        blocks[0],
        "Earlier in this conversation the user talked to another agent, fake. What was said, oldest first:\n\
         User: hello\n\
         fake: done"
    );
    assert!(blocks[1].starts_with("Project: Test"), "{}", blocks[1]);
    assert_eq!(blocks[2], "what did we talk about?");
    // what went with the message says that it carried the conversation as well
    let context = c
        .app()
        .chat
        .entries
        .iter()
        .rev()
        .find_map(|e| match e {
            Entry::User { context, .. } => Some(context.clone()),
            _ => None,
        })
        .expect("the message is in the conversation");
    assert!(context.starts_with("Project: Test"), "{context}");

    // and the message after it goes without the block
    say_to(&mut c, &second, "and now?");
    let blocks = second.prompts.lock().unwrap()[1].clone();
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    assert_eq!(blocks.last().map(String::as_str), Some("and now?"));
}

#[test]
fn switching_twice_keeps_one_block() {
    let mut c = chat(false, |_| {});
    c.say("hello");
    add_agent(&mut c, "other", "Other");
    add_agent(&mut c, "third", "Third");
    let (_second, stream) = fake_named("Other", true, Vec::new(), || {});
    c.app_mut().agent_fake = Some(stream);
    let ctx = c.h.ctx.clone();
    c.app_mut().agent_switch_to(&ctx, "other", None);
    step_until(&mut c.h, |h| h.state().chat.state == AgentState::Ready);
    // the second agent has not answered yet: the block names the one that did, and there is one of it
    let (third, stream) = fake_named("Third", true, Vec::new(), || {});
    c.app_mut().agent_fake = Some(stream);
    c.app_mut().agent_switch_to(&ctx, "third", None);
    step_until(&mut c.h, |h| h.state().chat.state == AgentState::Ready);
    // each switch says who the chat talks to now, but the block stays one
    assert_eq!(
        switch_notes(&c),
        [switched_to("Other"), switched_to("Third")],
        "a note for each switch"
    );
    let carry = c
        .app()
        .carry
        .clone()
        .expect("a block waits for the message");
    assert!(
        carry.starts_with(
            "Earlier in this conversation the user talked to another agent, fake. What was said, oldest first:\n"
        ),
        "{carry}"
    );
    say_to(&mut c, &third, "again");
    let blocks = third.prompts.lock().unwrap()[0].clone();
    assert_eq!(blocks.len(), 3, "{blocks:?}");
    assert_eq!(blocks[0], carry, "the one block goes with the next message");
}

#[test]
fn a_new_chat_after_a_switch_drops_the_block() {
    let mut c = chat(false, |_| {});
    c.say("hello");
    add_agent(&mut c, "other", "Other");
    let (second, stream) = fake_named("Other", true, Vec::new(), || {});
    c.app_mut().agent_fake = Some(stream);
    let ctx = c.h.ctx.clone();
    c.app_mut().agent_switch_to(&ctx, "other", None);
    step_until(&mut c.h, |h| h.state().chat.state == AgentState::Ready);
    assert!(c.app().carry.is_some(), "a block waits for the message");
    // a new chat is a clean start: the block goes with the conversation of the old agent
    c.app_mut().agent_new_chat();
    assert!(c.app().carry.is_none());
    say_to(&mut c, &second, "fresh");
    let blocks = second.prompts.lock().unwrap()[0].clone();
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    assert_eq!(blocks.last().map(String::as_str), Some("fresh"));
}

#[test]
fn each_answer_keeps_the_name_of_the_agent_that_gave_it() {
    let mut conversation = Conversation::default();
    conversation.apply(Event::Started {
        name: "Mistral Vibe".into(),
        version: None,
    });
    conversation.apply(Event::Text {
        message: 1,
        text: "from vibe".into(),
    });
    conversation.apply(Event::Started {
        name: "OpenCode".into(),
        version: None,
    });
    conversation.apply(Event::Text {
        message: 1,
        text: "from opencode".into(),
    });
    let names: Vec<&str> = conversation
        .entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Agent { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["Mistral Vibe", "OpenCode"]);
    let carried = conversation.transcript("OpenCode");
    assert!(carried.contains("\nMistral Vibe: from vibe\n"), "{carried}");
    assert!(carried.ends_with("\nOpenCode: from opencode"), "{carried}");
}
