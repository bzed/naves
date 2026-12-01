// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The conversation in the chat panel: messages, thoughts, tool calls, map edits, the plan, and what the panel
//! does with content that was written to make it fail.

use egui::accesskit::Role;
use egui::{Modifiers, MouseWheelUnit};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use naves_core::prefs::ThemeChoice;
use serde_json::json;

use super::agent::{agent, json_of};
use super::*;
use crate::agent::events::{PlanStep, ToolCallView, ToolContentView};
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
    });
    h.state_mut().chat.push(Entry::Agent {
        message: 1,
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
fn markdown_is_rendered() {
    let root = tempfile::tempdir().unwrap();
    let mut h = chat(root.path());
    h.state_mut().chat.push(Entry::Agent {
        message: 1,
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
