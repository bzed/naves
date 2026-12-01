// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The inside of the chat panel: the plan, the conversation and the field you answer in.
//!
//! The panel is quiet text, and the one thing it does that nothing else in the editor does is tie its rows to
//! places: pointing at a row that changed the map draws the place of that row on the map, and a click frames it
//! (spec 5.6). What a row asks for is collected while the entries are drawn and done afterwards, so that drawing
//! never changes the state it reads.

use eframe::egui::accesskit::Role;
use eframe::egui::{self, RichText, TextEdit, WidgetInfo};
use naves_ui::UiExt;

#[cfg(test)]
use super::agent_panel::{CLOSE_GLYPH, MOVE_GLYPH};
use super::conversation::{Conversation, Entry};
use super::edit::StepId;
use super::{NavesApp, picture, theme};
use crate::agent::events::{ToolCallView, ToolContentView};
use crate::mcp::editor::ViewRect;

/// The sign in front of a row whose content is folded away, and of one whose content is shown.
pub const FOLDED: &str = "▶";
/// See [`FOLDED`].
pub const UNFOLDED: &str = "▼";
/// The mark of a step or a call that is done, of one that runs, of one that waits, and of one that failed.
pub const DONE: &str = "✓";
/// See [`DONE`].
pub const RUNNING: &str = "…";
/// See [`DONE`].
pub const TODO: &str = "○";
/// See [`DONE`].
pub const FAILED: &str = "✗";
/// The mark in front of a map edit row: the agent changed the map here. The spec draws ✎, which no font of the
/// editor has; a filled diamond says "a place on the map" as well and is drawn.
pub const EDITED: &str = "◆";
/// The mark in front of a question of the agent that waits for an answer.
pub const QUESTION: &str = "?";
/// Every sign the panel draws, for the test that checks that the fonts of the editor have them.
#[cfg(test)]
pub const SIGNS: [&str; 10] = [
    FOLDED,
    UNFOLDED,
    DONE,
    RUNNING,
    TODO,
    FAILED,
    EDITED,
    QUESTION,
    MOVE_GLYPH,
    CLOSE_GLYPH,
];

/// What the field says while nothing is typed.
pub const PLACEHOLDER: &str = "Ask about the map, or say what to change";

/// The lines the field has when it is empty, and the most it grows to as you type.
const ROWS: usize = 3;
const ROWS_MAX: usize = 8;

/// The lines of a tool call's text that are shown before "Show all".
const LINES: usize = 40;

/// Who said a message that the agent did not put its name to.
const AGENT: &str = "Agent";
/// The name of a message of the user.
const YOU: &str = "You";
/// The folded line under a message of the user: what the editor showed the agent with it.
const SENT_WITH_THE_VIEW: &str = "Sent with the view";
/// The folded line of the agent's thoughts.
const THOUGHT: &str = "Thought for a moment";
/// The line at the bottom that brings the view back when the user read further up. The spec draws ▾, which no font
/// of the editor has; ▼ says the same and is drawn.
const NEW_MESSAGES: &str = "New messages ▼";
/// The button that shows the whole text of a tool call.
const SHOW_ALL: &str = "Show all";
/// What a diff that the 1 MiB cap cut says (spec 5.6).
const CUT: &str = "The change is longer than 1 MiB; only its start is shown";
/// What the chat says when the editor's connection went while the agent ran.
const LOST: &str = "The agent has lost the editor. Start a new chat to give it the editor again.";
/// A question of the agent that nobody answered yet.
const WAITING: &str = "Waiting for your answer.";
/// The two buttons at the end of a map edit row.
const GO_TO: &str = "Go to";
const UNDO: &str = "Undo";

/// The space between two entries.
const GAP: f32 = 6.0;

/// What a row asks the app to do: nothing of the editor changes while the conversation is being drawn.
enum Action {
    /// Fold the entry at this absolute index away, or unfold it.
    Fold(usize),
    /// Show the whole text of the tool call at this absolute index.
    ShowAll(usize),
    /// Frame a place of the map.
    GoTo(ViewRect),
    /// Take the edit of an undo step back.
    Undo(StepId),
}

/// The width the panel's text is held to: about 70 characters of the body font, so that a wide panel gets
/// margins instead of long lines, and never more than the panel itself has.
#[must_use]
pub fn text_width(ui: &egui::Ui) -> f32 {
    /// How many characters a line has at most.
    const CHARS: f32 = 70.0;
    let font = egui::TextStyle::Body.resolve(ui.style());
    (CHARS * ui.ctx().fonts_mut(|f| f.glyph_width(&font, 'n'))).min(ui.available_width())
}

/// Draws the inside of the panel below the header: the field at the bottom, the plan at the top and the
/// conversation between them.
pub fn body(app: &mut NavesApp, ui: &mut egui::Ui) {
    let width = text_width(ui);
    ui.set_max_width(width);
    egui::Panel::bottom("agent-field")
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            ui.set_max_width(width);
            if !app.chat_ui.follow {
                newest_line(app, ui);
            }
            field(app, ui);
        });

    // what the rows ask for, and the place under the pointer: both are taken in once the entries are drawn
    let mut actions = Vec::new();
    let mut highlight = None;
    let last_step = app
        .edit
        .session()
        .and_then(super::edit::EditSession::last_step);
    let (follow, jump) = (
        app.chat_ui.follow,
        std::mem::take(&mut app.chat_ui.jump_to_bottom),
    );
    {
        let chat = &app.chat;
        plan(chat, ui, &mut actions);
        app.chat_ui.follow = conversation(
            chat,
            ui,
            follow,
            jump,
            last_step,
            &mut highlight,
            &mut actions,
        );
    }
    app.chat_highlight = highlight;
    for action in actions {
        match action {
            Action::Fold(index) => app.chat.toggle_unfolded(index),
            Action::ShowAll(index) => app.chat.show_all(index),
            Action::GoTo(at) => app.agent_go_to(at),
            Action::Undo(step) => {
                app.agent_undo(step);
            }
        }
    }
}

/// The plan of the running turn: one line that says how far it is and unfolds into its steps. It stays at the top
/// while the conversation scrolls.
fn plan(chat: &Conversation, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
    let Some((index, steps)) = chat.plan() else {
        return;
    };
    let done = steps
        .iter()
        .filter(|step| step.status == "completed")
        .count();
    let words = format!("Plan, {done} of {} done", steps.len());
    let unfolded = chat.is_unfolded(index);
    if fold_line(ui, unfolded, &words) {
        actions.push(Action::Fold(index));
    }
    if unfolded {
        ui.indent(("plan", index), |ui| {
            for step in steps {
                let (mark, word) = plan_mark(&step.status);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(mark).color(mark_colour(ui, &step.status)));
                    let text = ui.label(&step.text);
                    text.widget_info(|| {
                        WidgetInfo::labeled(Role::Label, true, format!("{word}: {}", step.text))
                    });
                });
            }
        });
    }
    // the plan stays while the conversation scrolls: the hairline says where one ends and the other begins
    ui.add_space(GAP);
    ui.separator();
    ui.add_space(GAP);
}

/// Draws the entries in the order they happened, in a view that follows the newest one unless the user read
/// further up. Answers whether the view is at the newest entry.
fn conversation(
    chat: &Conversation,
    ui: &mut egui::Ui,
    follow: bool,
    jump: bool,
    last_step: Option<StepId>,
    highlight: &mut Option<ViewRect>,
    actions: &mut Vec<Action>,
) -> bool {
    let away = scrolled_up(ui);
    let area = egui::ScrollArea::vertical()
        .id_salt("agent-conversation")
        .animated(false)
        .stick_to_bottom(follow && !away)
        .show(ui, |ui| {
            for (position, entry) in chat.entries.iter().enumerate() {
                let index = chat.dropped + position;
                row(chat, ui, index, entry, last_step, highlight, actions);
            }
            if jump {
                ui.scroll_to_rect(ui.min_rect(), Some(egui::Align::BOTTOM));
            }
        });
    let lowest = (area.content_size.y - area.inner_rect.height()).max(0.0);
    let at_bottom = area.state.clamped_offset().y >= lowest - 1.0;
    // a view that the user took up stays where it is until it is brought back to the newest entry
    at_bottom && !away
}

/// Whether the wheel over the conversation goes up: the user takes the view away from the newest text. A scroll
/// elsewhere in the window is none of the conversation's business.
fn scrolled_up(ui: &egui::Ui) -> bool {
    let area = ui.available_rect_before_wrap();
    ui.rect_contains_pointer(area) && ui.input(|input| input.smooth_scroll_delta().y > 0.0)
}

/// One entry of the conversation.
fn row(
    chat: &Conversation,
    ui: &mut egui::Ui,
    index: usize,
    entry: &Entry,
    last_step: Option<StepId>,
    highlight: &mut Option<ViewRect>,
    actions: &mut Vec<Action>,
) {
    match entry {
        Entry::User { text, context } => {
            who(ui, YOU);
            ui.label(text);
            if !context.is_empty() {
                if fold_line(ui, chat.is_unfolded(index), SENT_WITH_THE_VIEW) {
                    actions.push(Action::Fold(index));
                }
                if chat.is_unfolded(index) {
                    ui.label(RichText::new(context).monospace());
                }
            }
        }
        Entry::Agent { text, .. } => {
            who(
                ui,
                if chat.agent_name.is_empty() {
                    AGENT
                } else {
                    &chat.agent_name
                },
            );
            ui.markdown_ui(text);
        }
        Entry::Thought { text, .. } => {
            if fold_line(ui, chat.is_unfolded(index), THOUGHT) {
                actions.push(Action::Fold(index));
            }
            if chat.is_unfolded(index) {
                ui.label(RichText::new(text).color(quiet(ui)));
            }
        }
        Entry::Tool(call) => tool(chat, ui, index, call, actions),
        // the plan is drawn at the top, where it stays while the conversation scrolls
        Entry::Plan(_) => {}
        Entry::Question(question, answer) => {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(QUESTION).color(theme::active(ui.visuals())));
                ui.label(RichText::new(&question.title).strong());
            });
            match answer {
                Some(answer) => ui.label(RichText::new(answer).color(quiet(ui))),
                None => ui.label(RichText::new(WAITING).color(quiet(ui))),
            };
        }
        Entry::MapEdit { label, step, at } => {
            map_edit(ui, label, *step, *at, last_step, highlight, actions);
        }
        Entry::Note(text) => {
            ui.label(RichText::new(text).color(quiet(ui)));
        }
        Entry::Lost => {
            ui.label(RichText::new(LOST).color(quiet(ui)));
        }
    }
    ui.add_space(GAP);
}

/// The line above a message: who said it.
fn who(ui: &mut egui::Ui, name: &str) {
    ui.label(RichText::new(name).strong());
}

/// A row that changed the map: what changed, the way to its place, and the step that takes it back while it is the
/// newest one. The place of the row under the pointer, or of the row whose buttons have the keyboard, is drawn on
/// the map.
fn map_edit(
    ui: &mut egui::Ui,
    label: &str,
    step: StepId,
    at: Option<ViewRect>,
    last_step: Option<StepId>,
    highlight: &mut Option<ViewRect>,
    actions: &mut Vec<Action>,
) {
    let (mut go_to, mut undo) = (false, false);
    let row = ui
        .horizontal_wrapped(|ui| {
            ui.label(RichText::new(EDITED).color(theme::active(ui.visuals())));
            ui.label(label);
            if at.is_some() {
                let go = ui
                    .add(egui::Button::new(GO_TO).frame_when_inactive(false))
                    .on_hover_text("Frame the place on the map");
                go.widget_info(|| WidgetInfo::labeled(Role::Button, true, GO_TO));
                go_to = go.clicked();
                if go.has_focus() {
                    *highlight = at;
                }
            }
            // only the step that is still the newest one can be taken back: a row of an older edit never undoes
            // what the user did after it
            if last_step == Some(step) {
                let back = ui
                    .add(egui::Button::new(UNDO).frame_when_inactive(false))
                    .on_hover_text("Take the change back, as Ctrl+Z does");
                back.widget_info(|| WidgetInfo::labeled(Role::Button, true, UNDO));
                undo = back.clicked();
                if back.has_focus() {
                    *highlight = at;
                }
            }
        })
        .response;
    if ui.rect_contains_pointer(row.rect) {
        *highlight = at;
    }
    if go_to && let Some(at) = at {
        actions.push(Action::GoTo(at));
    }
    if undo {
        actions.push(Action::Undo(step));
    }
}

/// A tool call of the agent: its mark, its title, and what it holds once it is unfolded.
fn tool(
    chat: &Conversation,
    ui: &mut egui::Ui,
    index: usize,
    call: &ToolCallView,
    actions: &mut Vec<Action>,
) {
    let (mark, word) = tool_mark(&call.status);
    let clicked = ui
        .horizontal_wrapped(|ui| {
            ui.label(RichText::new(mark).color(mark_colour(ui, &call.status)));
            let title = ui.add(egui::Button::new(&call.title).frame_when_inactive(false));
            title.widget_info(|| {
                WidgetInfo::labeled(Role::Button, true, format!("{word}: {}", call.title))
            });
            title.clicked()
        })
        .inner;
    if clicked {
        actions.push(Action::Fold(index));
    }
    if chat.is_unfolded(index) {
        ui.indent(("tool", index), |ui| {
            for (part, content) in call.content.iter().enumerate() {
                content_part(chat, ui, index, part, content, actions);
            }
        });
    }
}

/// One piece of what a tool call holds.
fn content_part(
    chat: &Conversation,
    ui: &mut egui::Ui,
    index: usize,
    part: usize,
    content: &ToolContentView,
    actions: &mut Vec<Action>,
) {
    match content {
        ToolContentView::Text(text) => text_part(chat, ui, index, text, actions),
        ToolContentView::Image { mime, bytes } => {
            let name = format!("chat-picture-{}-{index}-{part}", chat.generation());
            match picture::texture(ui, &name, mime, bytes) {
                Ok(texture) => {
                    let width = ui.available_width();
                    ui.add(egui::Image::from_texture(&texture).max_width(width));
                }
                Err(refusal) => {
                    ui.label(RichText::new(refusal).color(quiet(ui)));
                }
            }
        }
        ToolContentView::Diff {
            path,
            old,
            new,
            cut,
        } => {
            ui.label(RichText::new(path).color(quiet(ui)).monospace());
            if let Some(old) = old {
                ui.label(RichText::new(old).monospace().strikethrough());
            }
            ui.label(RichText::new(new).monospace());
            if *cut {
                ui.label(RichText::new(CUT).color(quiet(ui)));
            }
        }
    }
}

/// The text of a tool call: monospace, its first lines, and the way to the rest.
fn text_part(
    chat: &Conversation,
    ui: &mut egui::Ui,
    index: usize,
    text: &str,
    actions: &mut Vec<Action>,
) {
    let all = chat.is_shown_all(index);
    let more = !all && text.lines().count() > LINES;
    ui.label(RichText::new(head(text, LINES, all)).monospace());
    if more
        && ui
            .add(egui::Button::new(SHOW_ALL).frame_when_inactive(false))
            .clicked()
    {
        actions.push(Action::ShowAll(index));
    }
}

/// The lines of `text` that are drawn: all of them, or its first `lines` ones.
fn head(text: &str, lines: usize, all: bool) -> &str {
    if all {
        return text;
    }
    let mut rest = text;
    for _ in 0..lines {
        let Some(end) = rest.find('\n') else {
            return text;
        };
        rest = rest.get(end + 1..).unwrap_or("");
    }
    text.get(..text.len() - rest.len()).unwrap_or(text)
}

/// The plan's mark of a step and the same in words for screen readers.
fn plan_mark(status: &str) -> (&'static str, &'static str) {
    match status {
        "completed" => (DONE, "done"),
        "in_progress" => (RUNNING, "running"),
        _ => (TODO, "to do"),
    }
}

/// A tool call's mark and the same in words for screen readers.
fn tool_mark(status: &str) -> (&'static str, &'static str) {
    match status {
        "completed" => (DONE, "done"),
        "in_progress" => (RUNNING, "running"),
        "failed" => (FAILED, "failed"),
        _ => (RUNNING, "queued"),
    }
}

/// The colour of a mark: what failed in the problem colour, what runs in the active one, the rest quiet. The word
/// in the `WidgetInfo` of the row says the same, so that the state is never the colour alone.
fn mark_colour(ui: &egui::Ui, status: &str) -> egui::Color32 {
    match status {
        "failed" => theme::problem(ui.visuals()),
        "in_progress" => theme::active(ui.visuals()),
        _ => quiet(ui),
    }
}

/// The quiet text colour of the theme.
fn quiet(ui: &egui::Ui) -> egui::Color32 {
    ui.visuals().weak_text_color()
}

/// A line whose content is folded away or shown: the sign, then the words, the whole of it one button.
fn fold_line(ui: &mut egui::Ui, unfolded: bool, words: &str) -> bool {
    let mark = if unfolded { UNFOLDED } else { FOLDED };
    let response = ui.add(egui::Button::new(format!("{mark} {words}")).frame_when_inactive(false));
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, words));
    response.clicked()
}

/// The line that brings the view back to the newest text.
fn newest_line(app: &mut NavesApp, ui: &mut egui::Ui) {
    let response = ui.add(egui::Button::new(NEW_MESSAGES).frame_when_inactive(false));
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, NEW_MESSAGES));
    if response.clicked() {
        app.chat_ui.follow = true;
        app.chat_ui.jump_to_bottom = true;
    }
}

/// The field you write into: three lines, growing to eight.
fn field(app: &mut NavesApp, ui: &mut egui::Ui) {
    let rows = app.chat_ui.draft.lines().count().clamp(ROWS, ROWS_MAX);
    let response = ui.add(
        TextEdit::multiline(&mut app.chat_ui.draft)
            .hint_text(PLACEHOLDER)
            .desired_rows(rows)
            .desired_width(f32::INFINITY),
    );
    if app.chat_ui.focus_field {
        response.request_focus();
        app.chat_ui.focus_field = false;
    }
}
