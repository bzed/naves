// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The conversation in the chat panel: messages, thoughts, tool calls, map edits, the plan, and what the panel
//! does with content that was written to make it fail.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_client_protocol::Agent;
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema as v1;
use egui::accesskit::Role;
use egui::{Key, Modifiers, MouseWheelUnit};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use naves_core::prefs::{AgentCommand, ThemeChoice};
use serde_json::json;
use tempfile::TempDir;
use tokio::io::DuplexStream;
use tokio::runtime::Runtime;

use super::agent::{agent, json_of};
use super::*;
use crate::agent::events::{AgentState, Event, PlanStep, ToolCallView, ToolContentView};
use crate::gui::agent_view;
use crate::gui::conversation::Entry;
use crate::mcp::editor::ViewRect;

/// A window wide enough for the chat to stand beside the panels of the window.
const WIDE: (f32, f32) = (1600.0, 900.0);

/// An app on the test project with the chat open beside its neighbour.
fn chat(root: &Path) -> Harness<'static, NavesApp> {
    let dir = project(root);
    let mut h = Harness::builder()
        .with_context_setup(|ctx| crate::gui::theme::apply_theme(ctx, ThemeChoice::Dark))
        .with_size(WIDE)
        .build_ui_state(
            |ui, state: &mut NavesApp| {
                state.tick();
                state.show(ui);
            },
            app(root, &dir),
        );
    // the toggle, not the field: it opens the panel and shows the chat in a place it shares
    h.get_by_role_and_label(Role::Button, "Agent").click();
    h.run_steps(3);
    assert!(h.state().chat_ui.open, "the panel is open");
    h
}

/// A tool call of the agent, as the session reports it.
fn tool(id: &str, title: &str, status: &str, content: Vec<ToolContentView>) -> Entry {
    Entry::Tool(ToolCallView {
        id: id.to_string(),
        title: title.to_string(),
        kind: "other".to_string(),
        status: status.to_string(),
        content,
    })
}

/// A PNG header that says it is `width` × `height` pixels, without a picture behind it.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&13_u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes
}

#[test]
fn messages_are_drawn_with_names() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    h.state_mut().chat.agent_name = "Claude Code".to_string();
    h.state_mut().chat.push(Entry::User {
        text: "The road shown here is too steep.".to_string(),
        context: "View: x 400 to 460, y 520 to 560".to_string(),
        earlier: String::new(),
    });
    h.state_mut().chat.push(Entry::Agent {
        message: 1,
        name: "Claude Code".to_string(),
        text: "The upper part climbs 19 %.".to_string(),
    });
    h.run_steps(3);
    assert_eq!(
        h.query_all_by_label("You").count(),
        1,
        "the user's message is named"
    );
    assert!(
        h.query_all_by_label("Claude Code").count() >= 1,
        "the agent's message carries the agent's name"
    );
    assert!(
        h.query_by_label_contains("too steep").is_some(),
        "the user's text is there"
    );
    assert!(
        h.query_by_label_contains("climbs 19").is_some(),
        "the agent's text is there"
    );

    // what went with the message is folded away until it is asked for
    assert!(
        h.query_by_label_contains("View: x 400 to 460").is_none(),
        "the context is folded"
    );
    h.get_by_role_and_label(Role::Button, "Sent with the view")
        .click();
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("View: x 400 to 460").is_some(),
        "the context unfolds"
    );
}

#[test]
fn a_message_that_carries_the_conversation_unfolds_both() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    h.state_mut().chat.push(Entry::User {
        text: "what did we talk about?".to_string(),
        context: "View: x 400 to 460, y 520 to 560".to_string(),
        earlier: "Earlier in this conversation the user talked to another agent, Mistral Vibe. What was said, \
                  oldest first:\nUser: make it flatter"
            .to_string(),
    });
    h.run_steps(3);
    // the folded line of a message that carried the conversation says both
    assert!(
        h.query_by_role_and_label(Role::Button, "Sent with the view")
            .is_none(),
        "the folded line names the conversation too"
    );
    let folded = "Sent with the view and the conversation so far";
    assert!(
        h.query_by_label_contains("User: make it flatter").is_none(),
        "the carried conversation is folded"
    );
    h.get_by_role_and_label(Role::Button, folded).click();
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("User: make it flatter").is_some(),
        "the carried conversation unfolds"
    );
    assert!(
        h.query_by_label_contains("View: x 400 to 460").is_some(),
        "the view unfolds with it"
    );
}

#[test]
fn markdown_is_rendered() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    h.state_mut().chat.push(Entry::Agent {
        message: 1,
        name: "Claude Code".to_string(),
        text: "The **upper** part climbs `19 %`.".to_string(),
    });
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("upper").is_some(),
        "the bold word is there"
    );
    assert!(
        h.query_by_label_contains("19 %").is_some(),
        "the code span is there"
    );
    assert!(
        h.query_by_label_contains("**").is_none(),
        "the marks of Markdown are not drawn"
    );
    assert!(
        h.query_by_label_contains("`").is_none(),
        "the marks of Markdown are not drawn"
    );
}

#[test]
fn thoughts_are_folded() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    h.state_mut().chat.push(Entry::Thought {
        message: 1,
        text: "The east bank is the flatter one.".to_string(),
    });
    h.run_steps(3);
    assert!(
        h.query_by_role_and_label(Role::Button, "Thought for a moment")
            .is_some(),
        "the thought says it is there"
    );
    assert!(
        h.query_by_label_contains("east bank").is_none(),
        "what it thought is folded"
    );
    h.get_by_role_and_label(Role::Button, "Thought for a moment")
        .click();
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("east bank").is_some(),
        "the thought unfolds"
    );
}

#[test]
fn tool_rows_say_their_state_in_words() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    h.state_mut()
        .chat
        .push(tool("1", "Looked at the view", "completed", Vec::new()));
    h.state_mut().chat.push(tool(
        "2",
        "Rendered slope and roads",
        "in_progress",
        Vec::new(),
    ));
    h.state_mut()
        .chat
        .push(tool("3", "Added a way", "failed", Vec::new()));
    h.run_steps(3);
    for words in [
        "done: Looked at the view",
        "running: Rendered slope and roads",
        "failed: Added a way",
    ] {
        assert!(
            h.query_by_role_and_label(Role::Button, words).is_some(),
            "{words} is not what the row says: {:#?}",
            h.query_all_by_role(Role::Button)
                .filter_map(|n| n.accesskit_node().label())
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_tool_call_shows_its_text_and_picture() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    h.state_mut().chat.push(tool(
        "1",
        "Read the slope",
        "completed",
        vec![
            ToolContentView::Text("slope: 19 %".to_string()),
            ToolContentView::Image {
                mime: "image/png".to_string(),
                bytes: png_header(2, 2),
            },
        ],
    ));
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("slope: 19 %").is_none(),
        "the content is folded"
    );
    h.get_by_role_and_label(Role::Button, "done: Read the slope")
        .click();
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("slope: 19 %").is_some(),
        "the text of the call is there"
    );
    // the header says 2 × 2 pixels and holds no picture: it is refused instead of drawn
    assert!(
        h.query_by_label_contains("A picture (image/png), not shown")
            .is_some(),
        "a picture that cannot be read is refused"
    );
}

/// Clicks "Go to" of the only map edit row and answers whether the view holds the place.
fn go_to_and_check(a: &mut super::agent::Agent, at: ViewRect) -> bool {
    a.h.get_by_role_and_label(Role::Button, "Go to").click();
    a.h.run_steps(3);
    let seen = a.app().view_state().rect;
    seen.x0 <= at.x0 && seen.y0 <= at.y0 && seen.x1 >= at.x1 && seen.y1 >= at.y1
}

/// An app on the roads fixture with the chat open, the map ready and one map edit row: what an agent changed,
/// with the undo step the editor gave it.
fn with_a_map_edit() -> super::agent::Agent {
    let mut a = agent(true);
    a.h.get_by_role_and_label(Role::Button, "Agent").click();
    a.h.run_steps(3);
    assert!(a.app().chat_ui.open, "the chat is open");
    step_until(&mut a.h, |h| {
        matches!(h.state().heightmap, HeightmapState::Ready(_))
    });
    // the line the editor shows, with its last point 20 m further north: a change with a place on the map
    let (way, _) = a.roads();
    let mut line: Vec<[f64; 2]> = {
        let session = a.app().edit.session().unwrap();
        let projected = session
            .projected()
            .iter()
            .find(|w| w.id == way.id)
            .expect("the way is on the map");
        projected.points.iter().map(|&(_, p)| [p.x, p.y]).collect()
    };
    line.last_mut().expect("a way has points")[1] += 20.0;
    json_of(&a.call(
        "road_modify",
        &json!({"id": way.id.to_string(), "points": line}),
    ));
    a.h.run_steps(3);
    a
}

#[test]
fn a_map_edit_row_goes_and_undoes() {
    let mut a = with_a_map_edit();
    let (label, step, at) = {
        let rows: Vec<(String, crate::gui::edit::StepId, Option<ViewRect>)> = a
            .app()
            .chat
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::MapEdit { label, step, at } => Some((label.clone(), *step, *at)),
                _ => None,
            })
            .collect();
        assert_eq!(rows.len(), 1, "the edit of the agent is one row");
        rows.into_iter().next().expect("one row")
    };
    assert!(
        label.starts_with("Changed way"),
        "the row says what changed: {label}"
    );
    let at = at.expect("a changed way has a place on the map");
    assert!(
        a.h.query_by_label_contains("Changed way").is_some(),
        "the row is drawn"
    );
    assert!(
        go_to_and_check(&mut a, at),
        "Go to frames the place of the row"
    );

    // the row offers Undo while its step is the newest one, and it takes the change back
    assert!(
        a.h.query_by_role_and_label(Role::Button, "Undo").is_some(),
        "the newest edit can be undone from its row"
    );
    a.h.get_by_role_and_label(Role::Button, "Undo").click();
    a.h.run_steps(3);
    assert_ne!(
        a.app()
            .edit
            .session()
            .and_then(crate::gui::edit::EditSession::last_step),
        Some(step),
        "the edit of the agent is taken back"
    );
    assert!(
        a.h.query_by_role_and_label(Role::Button, "Undo").is_none(),
        "the row offers no undo for a step that is gone"
    );
}

#[test]
fn a_map_edit_row_of_the_agent_that_left_goes_and_undoes() {
    let mut a = with_a_map_edit();
    let at = a
        .app()
        .chat
        .entries
        .iter()
        .find_map(|e| match e {
            Entry::MapEdit { at, .. } => *at,
            _ => None,
        })
        .expect("the row has a place");

    // the chat talks to another agent from now on, whose session starts in this process
    a.app_mut().prefs.agent.agents.push(AgentCommand {
        id: "other".into(),
        name: "Other".into(),
        command: "other-agent".into(),
        args: Vec::new(),
        chosen: BTreeMap::default(),
        models: Vec::new(),
    });
    let mut second = Fake::new(Mode::Answers, false);
    a.app_mut().agent_fake = Some(second.take());
    let ctx = a.h.ctx.clone();
    a.app_mut().agent_switch_to(&ctx, "other", None);
    a.h.run_steps(3);

    // the undo step of the earlier agent stays where it was, and its row still does what it did
    assert!(
        a.h.query_by_label_contains("Changed way").is_some(),
        "the row of the agent that left is still there"
    );
    assert!(
        a.h.query_by_role_and_label(Role::Button, "Undo").is_some(),
        "its step is still the newest"
    );
    assert!(
        go_to_and_check(&mut a, at),
        "Go to frames the place of the row"
    );
}

#[test]
fn pointing_at_a_map_edit_row_outlines_it() {
    let mut a = with_a_map_edit();
    let at = a
        .app()
        .chat
        .entries
        .iter()
        .find_map(|e| match e {
            Entry::MapEdit { at, .. } => *at,
            _ => None,
        })
        .expect("the row has a place");
    assert!(
        a.app().chat_highlight.is_none(),
        "nothing is outlined while the pointer is away"
    );

    let row =
        a.h.get_by_role_and_label(Role::Button, "Go to")
            .rect()
            .center();
    a.h.hover_at(row);
    a.h.run_steps(3);
    assert_eq!(
        a.app().chat_highlight,
        Some(at),
        "the place of the row is outlined on the map"
    );

    // away from the row the outline goes
    a.h.hover_at(a.app().seen_rect.center());
    a.h.run_steps(3);
    assert_eq!(
        a.app().chat_highlight,
        None,
        "the outline goes with the pointer"
    );
}

#[test]
fn the_plan_stays_on_top() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    let step = |text: &str, status: &str| PlanStep {
        text: text.to_string(),
        status: status.to_string(),
    };
    h.state_mut().chat.push(Entry::Plan(vec![
        step("Read the ways", "completed"),
        step("Render the slope", "completed"),
        step("Add the way", "in_progress"),
        step("Check the grade", "pending"),
    ]));
    // a message under it, so that the plan is not the newest entry
    h.state_mut()
        .chat
        .push(Entry::Note("The agent changed 1 way so far.".to_string()));
    h.run_steps(3);
    assert!(
        h.query_by_role_and_label(Role::Button, "Plan, 2 of 4 done")
            .is_some(),
        "the plan says how far it is"
    );
    assert!(
        h.query_by_label_contains("Check the grade").is_none(),
        "the steps are folded"
    );
    h.get_by_role_and_label(Role::Button, "Plan, 2 of 4 done")
        .click();
    h.run_steps(3);
    for text in [
        "Read the ways",
        "Render the slope",
        "Add the way",
        "Check the grade",
    ] {
        assert!(
            h.query_by_label_contains(text).is_some(),
            "{text} is not one of the steps"
        );
    }
}

#[test]
fn the_view_follows_unless_scrolled_up() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    for i in 0..200 {
        h.state_mut().chat.push(Entry::Note(format!("Note {i}")));
    }
    h.run_steps(4);
    assert!(h.state().chat_ui.follow, "the view follows new lines");
    assert!(
        h.query_by_label_contains("Note 199").is_some(),
        "the newest line is in the view"
    );

    // a wheel over the panel takes the view up; from then on it stays where it is
    let center = h.state().seen_chat_rect.center();
    h.hover_at(center);
    h.event(egui::Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 400.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(
        !h.state().chat_ui.follow,
        "a view scrolled up does not follow"
    );
    h.state_mut().chat.push(Entry::Note("Note 200".to_string()));
    h.run_steps(3);
    assert!(!h.state().chat_ui.follow, "new lines do not move it");

    // and the line at the bottom brings the view back
    let back = h.get_by_role_and_label(Role::Button, "New messages ▼");
    back.click();
    h.run_steps(3);
    assert!(h.state().chat_ui.follow, "the line brings the view back");
    assert!(
        h.query_by_label_contains("Note 200").is_some(),
        "the newest line is in the view again"
    );
}

#[test]
fn hostile_content_is_drawn_safely() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    h.state_mut().chat.push(tool(
        "1",
        "A word without a break",
        "completed",
        vec![ToolContentView::Text("x".repeat(1024 * 1024))],
    ));
    h.state_mut().chat.push(tool(
        "2",
        "A huge picture",
        "completed",
        vec![ToolContentView::Image {
            mime: "image/png".to_string(),
            bytes: png_header(60_000, 60_000),
        }],
    ));
    h.state_mut().chat.push(tool(
        "3",
        "Not a picture",
        "completed",
        vec![ToolContentView::Image {
            mime: "image/png".to_string(),
            bytes: b"not a png".to_vec(),
        }],
    ));
    h.state_mut().chat.push(tool(
        "4",
        "A picture of another kind",
        "completed",
        vec![ToolContentView::Image {
            mime: "image/jpeg".to_string(),
            bytes: vec![0xff, 0xd8, 0xff],
        }],
    ));
    h.state_mut().chat.push(tool(
        "5",
        "A diff without a newline",
        "completed",
        vec![ToolContentView::Diff {
            path: "edits/ways.toml".to_string(),
            old: Some("a = 1".to_string()),
            new: "a = 2".to_string(),
            cut: true,
        }],
    ));
    h.state_mut().chat.push(Entry::Agent {
        message: 9,
        name: "Claude Code".to_string(),
        text: format!("{}deep", "> ".repeat(500)),
    });
    h.run_steps(4);

    // every entry is unfolded, which draws what it holds; the rows of a conversation this long are not all on the
    // screen, so the fold is taken where it is kept
    for index in 0..6 {
        h.state_mut().chat.toggle_unfolded(index);
    }
    h.run_steps(4);

    // nothing panicked and the frame is still drawn
    assert!(h.state().chat_ui.open, "the panel is still there");
    assert!(
        h.query_by_role_and_label(Role::Button, "Close").is_some(),
        "the panel is still drawn"
    );
    for refusal in [
        "A picture (image/png, 60000 × 60000 px), not shown",
        "A picture (image/png), not shown: it cannot be read",
        "A picture (image/jpeg), not shown",
        "The change is longer than 1 MiB; only its start is shown",
    ] {
        assert!(
            h.query_all_by_label_contains(refusal).count() >= 1,
            "{refusal} is not drawn: {:#?}",
            h.query_all_by_role(Role::Label)
                .filter_map(|n| n.accesskit_node().label())
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn the_panel_signs_are_in_the_font() {
    // a sign that no font of the editor has is drawn as a box, and the row would carry no information then
    let root = tempfile::tempdir().unwrap();
    let h = chat(root.path());
    let font = egui::FontId::proportional(14.0);
    for sign in agent_view::SIGNS {
        assert!(
            h.ctx.fonts_mut(|f| f.has_glyphs(&font, sign)),
            "{sign:?} is not drawn"
        );
    }
}

/// What the fake agent of these tests does with a prompt.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Says "done" and ends the turn.
    Answers,
    /// Never answers, so that the turn still runs when the test stops it.
    Hangs,
    /// Asks for permission and ends the turn when the question is answered.
    Asks,
}

/// What the fake agent saw.
#[derive(Clone, Default)]
struct Seen {
    /// The text blocks of every prompt, the editor's context block first.
    prompts: Arc<Mutex<Vec<Vec<String>>>>,
    /// Its questions as they were answered: `selected:<option>`, or `cancelled`.
    outcomes: Arc<Mutex<Vec<String>>>,
    /// How many `session/cancel` notifications arrived.
    cancels: Arc<AtomicUsize>,
    /// How many conversations were opened.
    sessions: Arc<AtomicUsize>,
    /// The methods of the logins it was given.
    logins: Arc<Mutex<Vec<String>>>,
}

impl Seen {
    fn prompts(&self) -> Vec<Vec<String>> {
        self.prompts.lock().unwrap().clone()
    }

    /// The message of the newest prompt, without the editor's context block.
    fn last_message(&self) -> Option<String> {
        self.prompts()
            .last()
            .and_then(|blocks| blocks.last().cloned())
    }

    fn outcomes(&self) -> Vec<String> {
        self.outcomes.lock().unwrap().clone()
    }

    fn cancels(&self) -> usize {
        self.cancels.load(Ordering::SeqCst)
    }

    fn sessions(&self) -> usize {
        self.sessions.load(Ordering::SeqCst)
    }

    fn logins(&self) -> Vec<String> {
        self.logins.lock().unwrap().clone()
    }
}

/// A fake agent in this process: it speaks ACP over a stream that an app's client is given.
struct Fake {
    _rt: Runtime,
    seen: Seen,
    /// The half the editor's client talks to, until an app has it.
    stream: Option<DuplexStream>,
}

impl Fake {
    #[expect(
        clippy::too_many_lines,
        reason = "one fake agent: its handlers in a row, as the client's own fake has them"
    )]
    fn new(mode: Mode, auth: bool) -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime for the fake agent");
        let (client_end, agent_end) = tokio::io::duplex(64 * 1024);
        let (read, write) = tokio::io::split(agent_end);
        let seen = Seen::default();
        let authed = Arc::new(AtomicUsize::new(0));
        let (for_new, for_auth, for_prompt, for_cancel) =
            (seen.clone(), seen.clone(), seen.clone(), seen.clone());
        let (was_authed, is_authed) = (Arc::clone(&authed), Arc::clone(&authed));
        rt.spawn(async move {
            // the connection ends when the test's app stops the agent
            let _ = Agent
                .v1()
                .on_receive_request(
                    async move |_: v1::InitializeRequest, responder, _cx| {
                        let mut response = v1::InitializeResponse::new(ProtocolVersion::V1)
                            .agent_info(v1::Implementation::new("Fake", "1.0"));
                        if auth {
                            response.auth_methods = vec![
                                v1::AuthMethod::Agent(v1::AuthMethodAgent::new("a", "API key")),
                                v1::AuthMethod::Agent(v1::AuthMethodAgent::new("b", "Browser")),
                            ];
                        }
                        responder.respond(response)
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |_: v1::NewSessionRequest, responder, _cx| {
                        if auth && is_authed.load(Ordering::SeqCst) == 0 {
                            return responder
                                .respond_with_error(agent_client_protocol::Error::auth_required());
                        }
                        for_new.sessions.fetch_add(1, Ordering::SeqCst);
                        responder.respond(v1::NewSessionResponse::new("s1"))
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |request: v1::AuthenticateRequest, responder, _cx| {
                        for_auth
                            .logins
                            .lock()
                            .unwrap()
                            .push(request.method_id.to_string());
                        was_authed.fetch_add(1, Ordering::SeqCst);
                        responder.respond(v1::AuthenticateResponse::new())
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |request: v1::PromptRequest, responder, cx| {
                        let (seen, mode) = (for_prompt.clone(), mode);
                        let blocks = request
                            .prompt
                            .iter()
                            .filter_map(|block| match block {
                                v1::ContentBlock::Text(text) => Some(text.text.clone()),
                                _ => None,
                            })
                            .collect();
                        seen.prompts.lock().unwrap().push(blocks);
                        let connection = cx.clone();
                        cx.spawn(async move {
                            let mut stop = v1::StopReason::EndTurn;
                            match mode {
                                Mode::Answers => {
                                    connection.send_notification(v1::SessionNotification::new(
                                        "s1",
                                        v1::SessionUpdate::AgentMessageChunk(
                                            v1::ContentChunk::new("done".into())
                                                .message_id(v1::MessageId::new("m1")),
                                        ),
                                    ))?;
                                }
                                Mode::Hangs => std::future::pending::<()>().await,
                                Mode::Asks => {
                                    let answer = connection
                                        .send_request(question())
                                        .block_task()
                                        .await?
                                        .outcome;
                                    seen.outcomes.lock().unwrap().push(outcome_word(&answer));
                                    if answer == v1::RequestPermissionOutcome::Cancelled {
                                        stop = v1::StopReason::Cancelled;
                                    }
                                }
                            }
                            responder.respond(v1::PromptResponse::new(stop))
                        })
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_notification(
                    async move |_: v1::CancelNotification, _cx| {
                        for_cancel.cancels.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    },
                    agent_client_protocol::on_receive_notification!(),
                )
                .connect_to(crate::agent::transport::lines(read, write))
                .await;
        });
        Self {
            _rt: rt,
            seen,
            stream: Some(client_end),
        }
    }

    /// Hands the stream to an app: the next message starts this agent.
    fn take(&mut self) -> DuplexStream {
        self.stream.take().expect("the stream of the fake agent")
    }
}

/// A question of the fake agent: the three options of a permission request.
fn question() -> v1::RequestPermissionRequest {
    v1::RequestPermissionRequest::new(
        "s1".to_owned(),
        v1::ToolCallUpdate::new(
            "t1",
            v1::ToolCallUpdateFields::new().title("Run `curl` in the project folder?"),
        ),
        vec![
            v1::PermissionOption::new("once", "Allow once", v1::PermissionOptionKind::AllowOnce),
            v1::PermissionOption::new(
                "always",
                "Always allow",
                v1::PermissionOptionKind::AllowAlways,
            ),
            v1::PermissionOption::new("reject", "Reject", v1::PermissionOptionKind::RejectOnce),
        ],
    )
}

/// How the fake agent's question was answered, in a word for the assertions.
fn outcome_word(outcome: &v1::RequestPermissionOutcome) -> String {
    match outcome {
        v1::RequestPermissionOutcome::Selected(selected) => {
            format!("selected:{}", selected.option_id)
        }
        _ => "cancelled".to_string(),
    }
}

/// An app on the test project whose agent is the fake, in a window wide enough for the panel to stand beside
/// its neighbour.
struct Talk {
    h: Harness<'static, NavesApp>,
    fake: Fake,
    _root: TempDir,
}

/// The app of a project with two agents set up, the first one chosen.
fn talking(mode: Mode, auth: bool) -> Talk {
    talk_with(
        mode,
        auth,
        &[("fake", "Fake"), ("other", "Other")],
        Some("fake"),
    )
}

/// The app of a project with `agents` set up and `use_agent` chosen; the agent is the fake.
fn talk_with(mode: Mode, auth: bool, agents: &[(&str, &str)], use_agent: Option<&str>) -> Talk {
    let root = tempfile::tempdir().unwrap();
    let dir = project(root.path());
    let mut app = app(root.path(), &dir);
    app.prefs.agent.use_agent = use_agent.map(str::to_string);
    app.prefs.agent.agents = agents
        .iter()
        .map(|(id, name)| AgentCommand {
            id: (*id).to_string(),
            name: (*name).to_string(),
            command: format!("{id}-agent").into(),
            args: Vec::new(),
            chosen: BTreeMap::default(),
            models: Vec::new(),
        })
        .collect();
    let mut fake = Fake::new(mode, auth);
    app.agent_fake = Some(fake.take());
    let mut h = Harness::builder()
        .with_context_setup(|ctx| crate::gui::theme::apply_theme(ctx, ThemeChoice::Dark))
        .with_size(WIDE)
        .build_ui_state(
            |ui, state: &mut NavesApp| {
                state.tick();
                state.show(ui);
            },
            app,
        );
    h.run_steps(2);
    Talk {
        h,
        fake,
        _root: root,
    }
}

impl Talk {
    /// Opens the panel with the toggle at the end of the dock.
    fn open(&mut self) {
        self.h.get_by_role_and_label(Role::Button, "Agent").click();
        self.h.run_steps(3);
        assert!(self.h.state().chat_ui.open, "the panel is open");
    }

    /// Sends a message as the field does.
    fn say(&mut self, text: &str) {
        let ctx = self.h.ctx.clone();
        assert!(self.h.state_mut().agent_send(&ctx, text));
    }

    /// The rectangle of the panel's text field.
    fn field_rect(&self) -> egui::Rect {
        let chat = self.h.state().seen_chat_rect;
        self.h
            .get_all_by_role(Role::MultilineTextInput)
            .find(|node| chat.contains_rect(node.rect()))
            .expect("the panel has a text field")
            .rect()
    }

    /// Types into the field that has the keyboard.
    fn type_into_field(&mut self, text: &str) {
        let field = self
            .h
            .get_all_by_role(Role::MultilineTextInput)
            .find(egui_kittest::Node::is_focused)
            .expect("the field has the keyboard");
        field.type_text(text);
        self.h.run_steps(2);
    }
}

#[test]
fn enter_sends_and_shift_enter_breaks() {
    let mut t = talking(Mode::Answers, false);
    t.open();
    t.type_into_field("a");
    t.h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    t.h.run_steps(2);
    t.type_into_field("b");
    t.h.key_press(Key::Enter);
    step_until(&mut t.h, |_| t.fake.seen.last_message().is_some());
    assert_eq!(
        t.fake.seen.last_message().as_deref(),
        Some("a\nb"),
        "Enter sends the whole text, Shift+Enter breaks the line"
    );
    t.h.run_steps(2);
    assert_eq!(t.h.state().chat_ui.draft, "", "the field is empty again");
}

#[test]
fn while_working_the_button_is_stop() {
    let mut t = talking(Mode::Hangs, false);
    t.open();
    t.say("first");
    step_until(&mut t.h, |h| h.state().chat.state == AgentState::Working);
    t.h.run_steps(2);
    assert!(
        t.h.query_by_role_and_label(Role::Button, "Send").is_none(),
        "Send makes way for Stop while the turn runs"
    );
    // Enter sends nothing while the turn runs
    t.type_into_field("more");
    t.h.key_press(Key::Enter);
    t.h.run_steps(2);
    assert_eq!(t.fake.seen.prompts().len(), 1, "nothing was sent");
    assert_eq!(
        t.h.state().chat_ui.draft,
        "more",
        "the text stays in the field"
    );
    // Stop cancels the turn
    t.h.get_by_role_and_label(Role::Button, "Stop").click();
    step_until(&mut t.h, |_| t.fake.seen.cancels() == 1);
    assert_eq!(
        t.h.state().chat.state,
        AgentState::Working,
        "the agent never answered, so the turn still runs"
    );
}

#[test]
fn a_question_is_pinned_and_focused() {
    let mut t = talking(Mode::Asks, false);
    t.open();
    t.say("run it");
    step_until(&mut t.h, |h| {
        h.state()
            .chat
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Question(_, None)))
    });
    t.h.run_steps(3);
    // the options stand above the field
    let field = t.field_rect();
    for name in ["Allow once", "Always allow", "Reject"] {
        let option = t.h.get_by_role_and_label(Role::Button, name);
        assert!(
            option.rect().max.y <= field.min.y,
            "{name} is not pinned above the field"
        );
    }
    // the first option has the keyboard, once for this question
    let focused =
        t.h.get_all_by_role(Role::Button)
            .find(egui_kittest::Node::is_focused)
            .expect("an option has the keyboard");
    assert_eq!(
        focused.accesskit_node().label().as_deref(),
        Some("Allow once"),
        "the first option is focused"
    );
    // the answer goes to the agent and the pin goes
    t.h.get_by_role_and_label(Role::Button, "Allow once")
        .click();
    step_until(&mut t.h, |_| t.fake.seen.outcomes() == ["selected:once"]);
    t.h.run_steps(3);
    assert!(
        t.h.query_by_role_and_label(Role::Button, "Allow once")
            .is_none(),
        "an answered question leaves the pinned block"
    );
}

#[test]
fn login_buttons_authenticate() {
    let mut t = talking(Mode::Answers, true);
    t.open();
    t.say("hello");
    step_until(&mut t.h, |h| h.state().chat.login.is_some());
    t.h.run_steps(3);
    assert!(
        t.h.query_by_role_and_label(Role::Button, "API key")
            .is_some(),
        "the agent's methods are buttons"
    );
    t.h.get_by_role_and_label(Role::Button, "Browser").click();
    step_until(&mut t.h, |_| !t.fake.seen.logins().is_empty());
    assert_eq!(t.fake.seen.logins(), ["b"], "the method is sent as it is");
}

#[test]
fn switching_agents_cancels_the_question() {
    let mut t = talking(Mode::Asks, false);
    t.open();
    t.say("run it");
    step_until(&mut t.h, |h| {
        h.state()
            .chat
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Question(_, None)))
    });
    // the chat talks to the other agent from now on, whose session starts in this process
    let mut second = Fake::new(Mode::Answers, false);
    t.h.state_mut().agent_fake = Some(second.take());
    let ctx = t.h.ctx.clone();
    t.h.state_mut().agent_switch_to(&ctx, "other", None);
    assert!(
        !t.h.state().chat.entries.is_empty(),
        "the conversation stays"
    );
    assert_eq!(t.h.state().prefs.agent.use_agent.as_deref(), Some("other"));
    // the question of the agent that left cannot be answered any more: it is cancelled, not left standing
    step_until(&mut t.h, |_| t.fake.seen.outcomes() == ["cancelled"]);
    t.h.run_steps(3);
    assert!(
        t.h.query_by_role_and_label(Role::Button, "Allow once")
            .is_none(),
        "no button of the dead agent is left"
    );
}

#[test]
fn stopping_takes_the_question_away() {
    let mut t = talking(Mode::Asks, false);
    t.open();
    t.say("run it");
    step_until(&mut t.h, |h| {
        h.state()
            .chat
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Question(_, None)))
    });
    t.h.run_steps(3);
    assert!(
        t.h.query_by_role_and_label(Role::Button, "Allow once")
            .is_some(),
        "the question is pinned"
    );
    // a stopped agent's question cannot be answered, so it leaves the pinned block
    t.h.state_mut().agent_stop();
    step_until(&mut t.h, |_| t.fake.seen.outcomes() == ["cancelled"]);
    t.h.run_steps(3);
    assert!(
        t.h.query_by_role_and_label(Role::Button, "Allow once")
            .is_none(),
        "the pin of the stopped agent goes"
    );
    assert!(
        t.h.query_by_label_contains("Cancelled").is_some(),
        "the row says the question was cancelled"
    );
}

#[test]
fn start_again_restarts() {
    let mut t = talking(Mode::Hangs, false);
    t.open();
    t.say("hello");
    step_until(&mut t.h, |h| h.state().chat.state == AgentState::Working);
    // the agent ends on its own, with something on its standard error
    t.h.state_mut().chat.apply(Event::Exited {
        stderr_tail: "boom".to_string(),
    });
    t.h.state_mut()
        .chat
        .apply(Event::State(AgentState::Stopped));
    t.h.state_mut().agent_client = None;
    t.h.run_steps(3);
    assert!(
        t.h.query_by_label_contains("The agent stopped.").is_some(),
        "the chat says the agent stopped"
    );
    assert!(
        t.h.query_by_label_contains("boom").is_some(),
        "and what it printed last"
    );
    // Start again starts a new session
    let mut second = Fake::new(Mode::Answers, false);
    t.h.state_mut().agent_fake = Some(second.take());
    t.h.get_by_role_and_label(Role::Button, "Start again")
        .click();
    step_until(&mut t.h, |_| second.seen.sessions() == 1);
    assert!(t.h.state().agent_client.is_some(), "a new session runs");
    assert!(
        t.h.query_by_label_contains("The agent stopped.").is_none(),
        "the words of the old session go"
    );
}

#[test]
fn a_turn_that_does_not_stop_offers_start_again() {
    let mut t = talking(Mode::Hangs, false);
    t.open();
    t.say("hello");
    step_until(&mut t.h, |h| h.state().chat.state == AgentState::Working);
    // the note the session writes when the agent kept its turn after it was asked to cancel it
    t.h.state_mut().chat.apply(Event::Note(
        crate::agent::client::NOT_STOPPED_NOTE.to_string(),
    ));
    t.h.run_steps(2);
    assert!(
        t.h.query_by_role_and_label(Role::Button, "New chat")
            .is_none(),
        "a turn that did not stop is not begun again but started again"
    );
    let mut second = Fake::new(Mode::Answers, false);
    t.h.state_mut().agent_fake = Some(second.take());
    t.h.get_by_role_and_label(Role::Button, "Start again")
        .click();
    step_until(&mut t.h, |_| second.seen.sessions() == 1);
    assert!(t.h.state().agent_client.is_some(), "a new session runs");
    t.h.run_steps(3);
    assert!(
        t.h.query_by_role_and_label(Role::Button, "Start again")
            .is_none(),
        "the new session is a chat of its own again"
    );
}

#[test]
fn the_empty_states_say_what_to_do() {
    // no agent set up
    let mut t = talk_with(Mode::Answers, false, &[], None);
    t.open();
    assert!(
        t.h.query_by_label_contains("No agent is set up. Choose one in Settings → Agent.")
            .is_some(),
        "the chat says where an agent is set up"
    );
    t.h.get_by_role_and_label(Role::Button, "Open Settings → Agent")
        .click();
    t.h.run_steps(3);
    assert_eq!(
        t.h.state().prefs_window.as_ref().map(|w| w.tab),
        Some(crate::gui::prefs_window::PrefsTab::Agent),
        "the button opens the settings on their agent tab"
    );

    // set up, nothing said yet: the panel starts the agent by itself, and the note the session writes about the
    // editor's connection is what stands there now
    let mut t = talking(Mode::Answers, false);
    t.open();
    step_until(&mut t.h, |h| h.state().chat.state == AgentState::Ready);
    assert!(
        t.h.state().agent_client.is_some(),
        "opening the panel starts the agent"
    );
    t.h.state_mut().chat.entries.clear();
    t.h.run_steps(2);
    assert!(
        t.h.query_by_label_contains("Ask about the map, or say what to change. Fake answers here.")
            .is_some(),
        "the chat says what to do while nothing is in it"
    );
}

#[test]
fn typing_fires_no_shortcut() {
    let mut t = talking(Mode::Answers, false);
    t.h.key_press_modifiers(Modifiers::CTRL, Key::E);
    t.h.run_steps(3);
    assert!(t.h.ctx.text_edit_focused(), "the cursor is in the field");
    // the map is drawn when its heights are loaded in the background, and until then the view is reported as the
    // whole map; the view is only worth comparing once the map is there
    step_until(&mut t.h, |h| h.state().chat.state == AgentState::Ready);
    step_until_settled(&mut t.h);
    assert!(
        t.h.state().views.active().focus().is_some(),
        "the map is drawn"
    );
    let (level, tool, view) = (
        t.h.state().panel.active,
        t.h.state().tool,
        t.h.state().view_state().rect,
    );
    // as a keyboard does: the key goes down with its text and is held for a frame, which is what the shortcuts and
    // the movement read. Checked after every letter, since opposite movements would cancel out.
    for letter in "wasdqe123gcvbx".chars() {
        let key = Key::from_name(&letter.to_ascii_uppercase().to_string()).expect("a key");
        t.h.key_down(key);
        t.h.event(egui::Event::Text(letter.to_string()));
        t.h.run_steps(2);
        t.h.key_up(key);
        t.h.run_steps(2);
        assert_eq!(
            t.h.state().panel.active,
            level,
            "no level was picked: {letter}"
        );
        assert_eq!(t.h.state().tool, tool, "no tool was picked: {letter}");
        assert_eq!(
            t.h.state().view_state().rect,
            view,
            "the view did not move: {letter}"
        );
    }
    assert_eq!(
        t.h.state().chat_ui.draft,
        "wasdqe123gcvbx",
        "every letter types"
    );
}

#[test]
fn esc_gives_back_the_map_without_stopping() {
    let mut t = talking(Mode::Hangs, false);
    t.open();
    t.say("hello");
    step_until(&mut t.h, |h| h.state().chat.state == AgentState::Working);
    t.h.run_steps(2);
    assert!(t.h.ctx.text_edit_focused(), "the cursor is in the field");
    // something the Esc of the map would take away
    t.h.state_mut().notice = Some("a notice");
    t.h.key_press(Key::Escape);
    t.h.run_steps(3);
    assert!(
        !t.h.ctx.text_edit_focused(),
        "the field gives the keyboard back to the map"
    );
    assert!(t.h.state().chat_ui.open, "the panel stays open");
    assert_eq!(
        t.h.state().chat.state,
        AgentState::Working,
        "the turn goes on"
    );
    assert_eq!(t.fake.seen.cancels(), 0, "no cancel was sent");
    assert_eq!(
        t.h.state().notice,
        Some("a notice"),
        "one Esc press in the field does not also cancel on the map"
    );
}

#[test]
fn ctrl_e_in_the_field_closes_the_panel() {
    let mut t = talking(Mode::Answers, false);
    t.h.key_press_modifiers(Modifiers::CTRL, Key::E);
    t.h.run_steps(3);
    assert!(t.h.state().chat_ui.open, "Ctrl+E opens the panel");
    assert!(t.h.ctx.text_edit_focused(), "the cursor is in the field");
    t.h.key_press_modifiers(Modifiers::CTRL, Key::E);
    t.h.run_steps(3);
    assert!(
        !t.h.state().chat_ui.open,
        "Ctrl+E closes the panel while the field has the cursor"
    );
    assert!(
        !t.h.ctx.text_edit_focused(),
        "the keyboard is back with the map"
    );
}

#[test]
fn ctrl_e_in_another_field_does_nothing() {
    let mut t = talking(Mode::Answers, false);
    // the project's name field, the second text field of the window
    let field =
        t.h.get_all_by_role(Role::TextInput)
            .nth(1)
            .expect("the name field");
    field.focus();
    t.h.run_steps(2);
    assert!(
        t.h.ctx.text_edit_focused(),
        "the name field has the keyboard"
    );
    t.h.key_press_modifiers(Modifiers::CTRL, Key::E);
    t.h.run_steps(3);
    assert!(
        !t.h.state().chat_ui.open,
        "Ctrl+E in another text field does nothing"
    );
}
