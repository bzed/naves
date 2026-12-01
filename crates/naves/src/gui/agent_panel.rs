// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The chat panel: where it stands, how wide it is and its header. What is inside is [`super::agent_view`]'s.
//!
//! The panel is a side panel at the outer edge of the window, on the right by default and outside the stack
//! (spec 5.6). In a window too narrow for the map to keep 360 px it takes the place of the panel of its side
//! instead, and that place gets two tabs; [`super::layout::slot_for`] decides which.

use eframe::egui::accesskit::Role;
use eframe::egui::{self, RichText, WidgetInfo};
use naves_core::prefs::{PANEL_WIDTH, PANEL_WIDTH_DEFAULT, PanelSide};

use super::conversation::Entry;
use super::{NavesApp, agent_view, shortcuts, theme};
use crate::agent::events::AgentState;

/// The id of the panel: it is one panel, which moves from side to side.
const PANEL_ID: &str = "agent";
/// The margin between the panel's edge and its content.
const INSIDE_MARGIN: f32 = 12.0;
/// The room between the header, the hairline under it and the conversation.
const GAP: f32 = 6.0;
/// A width is written down when it moved by more than this many pixels: a drag, not a reflow.
const WIDTH_EPSILON: f32 = 0.5;
/// What the header's move button says, in words, since it is drawn as a sign.
const MOVE_LABEL: &str = "Move to the other side";
/// What the header says while no agent of the settings is chosen.
const NAME: &str = "Agent";
/// What the header's close button says, in words.
const CLOSE_LABEL: &str = "Close";
/// The sign of the move button, and of the close button. The spec draws ⇆ and ✕, which the fonts of the editor
/// do not have; these two it does (`the_header_signs_are_in_the_font`).
pub const MOVE_GLYPH: &str = "↔";
/// The sign of the close button; see [`MOVE_GLYPH`].
pub const CLOSE_GLYPH: &str = "×";
/// The signs the header draws, for the test that checks that the fonts of the editor have them.
#[cfg(test)]
pub const SIGNS: [&str; 2] = [MOVE_GLYPH, CLOSE_GLYPH];

/// What the place the chat shares with the panel of its side shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SharedTab {
    /// The panel of that side: the levels on the left, the stack on the right (the default).
    #[default]
    Neighbour,
    /// The chat.
    Agent,
}

/// The chat panel's own state. What the conversation holds is [`super::conversation::Conversation`]'s.
#[expect(
    clippy::struct_excessive_bools,
    reason = "four separate choices of one panel: open, the view follows, it goes to the newest entry now, and the field takes the cursor"
)]
#[derive(Debug, Clone, PartialEq)]
pub struct ChatUi {
    /// The panel is open.
    pub open: bool,
    /// The side of the window it is on.
    pub side: PanelSide,
    /// How wide it is, in pixels.
    pub width: f32,
    /// What a place it shares with the panel of its side shows.
    pub shared_tab: SharedTab,
    /// The conversation follows new text; `false` while the user reads further up.
    pub follow: bool,
    /// The view goes to the newest entry in this frame: "New messages ▾" was clicked.
    pub jump_to_bottom: bool,
    /// What is typed into the field.
    pub draft: String,
    /// The field takes the cursor in the next frame.
    pub focus_field: bool,
    /// The field of the panel had the keyboard in the last frame: the keys it fires are not those of the map. The
    /// view sets it every frame it draws the field, and the window clears it before drawing.
    pub field_focused: bool,
    /// The question whose first option was given the keyboard, so that it is given once.
    pub question_focus: Option<u64>,
}

impl Default for ChatUi {
    fn default() -> Self {
        Self {
            open: false,
            side: PanelSide::default(),
            width: PANEL_WIDTH_DEFAULT,
            shared_tab: SharedTab::default(),
            follow: true,
            jump_to_bottom: false,
            draft: String::new(),
            focus_field: false,
            field_focused: false,
            question_focus: None,
        }
    }
}

impl ChatUi {
    /// The panel as the settings have it.
    #[must_use]
    pub fn from_prefs(prefs: &naves_core::prefs::AgentPrefs) -> Self {
        Self {
            open: prefs.panel_open,
            side: prefs.panel,
            width: prefs.panel_width,
            ..Self::default()
        }
    }
}

/// The state of the session in the words of the header (spec 5.6).
#[must_use]
pub fn state_word(state: AgentState) -> &'static str {
    match state {
        AgentState::Starting => "Starting",
        AgentState::Ready => "Ready",
        AgentState::Working => "Working",
        AgentState::Stopping => "Stopping",
        AgentState::Stopped => "Stopped",
    }
}

/// Whether a question of the agent waits for an answer.
fn question_waits(app: &NavesApp) -> bool {
    app.chat
        .entries
        .iter()
        .rev()
        .any(|entry| matches!(entry, Entry::Question(_, None)))
}

/// What the dock's toggle says: its mark, and the same in words for screen readers. The mark carries the state
/// while the panel is closed, where the header cannot say it.
#[must_use]
pub fn toggle_state(app: &NavesApp) -> (&'static str, String) {
    if app.chat_ui.open {
        return ("Agent", "Agent, open".to_string());
    }
    if question_waits(app) {
        return ("Agent ?", "Agent, a question waits".to_string());
    }
    if app.chat.state == AgentState::Working {
        return ("Agent ●", "Agent, working".to_string());
    }
    ("Agent", "Agent".to_string())
}

/// The toggle at the right end of the dock's tab row, left of Settings: it opens and closes the panel, and says
/// what the agent is doing while the panel is closed.
pub fn toggle(app: &NavesApp, ui: &mut egui::Ui) -> egui::Response {
    let (mark, words) = toggle_state(app);
    let hint = match app
        .bindings
        .key_text(shortcuts::Action::AgentChat, app.panel.active)
    {
        Some(key) => format!("Open or close the chat ({key})"),
        None => "Open or close the chat".to_string(),
    };
    let response = ui
        .selectable_label(app.chat_ui.open, mark)
        .on_hover_text(hint);
    response
        .widget_info(|| WidgetInfo::selected(Role::Button, true, app.chat_ui.open, words.clone()));
    response
}

/// The word of a conversation that begins over, while the agent is there; the lost-editor row uses it too.
pub(super) const NEW_CHAT: &str = "New chat";
/// The word of the same button once the agent is gone, since it starts the agent again then (spec 5.6).
const START_AGAIN: &str = "Start again";

/// The button that starts a conversation over: "New chat", or "Start again" once the agent is gone or did not stop
/// when it was asked to, since the next message then starts it again (spec 5.6).
#[must_use]
pub fn restart_word(app: &NavesApp) -> &'static str {
    let stopped = app.chat.state == AgentState::Stopped && !app.chat.entries.is_empty();
    if stopped || app.chat.did_not_stop {
        START_AGAIN
    } else {
        NEW_CHAT
    }
}

/// Draws the panel at the outer edge of its side, with the width the user dragged it to.
///
/// The width the user chose is kept as it is; the window's half is only what is drawn, so that a window that was
/// narrow for a while does not cost the panel its width. A width is written down once it has settled, not on every
/// frame of a drag.
pub fn show(app: &mut NavesApp, ui: &mut egui::Ui, window_width: f32) {
    let widest = (window_width / 2.0).max(PANEL_WIDTH.0);
    // what the user dragged it to; the width the panel asks for until it has one of its own
    let wanted = app.chat_ui.width.clamp(PANEL_WIDTH.0, PANEL_WIDTH.1);
    let panel = match app.chat_ui.side {
        PanelSide::Left => egui::Panel::left(PANEL_ID),
        PanelSide::Right => egui::Panel::right(PANEL_ID),
    };
    let shown = panel
        .resizable(true)
        .default_size(wanted)
        .min_size(PANEL_WIDTH.0)
        .max_size(widest)
        .frame(theme::panel_frame(ui.visuals()).inner_margin(INSIDE_MARGIN))
        .show(ui, |ui| inside(app, ui));
    let drawn = shown
        .response
        .rect
        .width()
        .clamp(PANEL_WIDTH.0, PANEL_WIDTH.1);
    // a panel held to half the window is not a width the user chose, so it is not written down; and while the edge
    // is held, the width is not one yet
    let fits = wanted <= widest;
    let settled = !ui.input(|i| i.pointer.any_down());
    if fits && settled && (drawn - app.prefs.agent.panel_width).abs() > WIDTH_EPSILON {
        app.chat_ui.width = drawn;
        app.prefs.agent.panel_width = drawn;
        app.save_prefs();
    }
    #[cfg(test)]
    {
        app.seen_chat_rect = shown.response.rect;
    }
}

/// The two tabs at the top of a place the chat shares with the panel of its side: "Layers" and "Agent" on the
/// right, "Level" and "Agent" on the left.
pub fn slot_tabs(app: &mut NavesApp, ui: &mut egui::Ui, side: PanelSide) {
    let neighbour = match side {
        PanelSide::Left => "Level",
        PanelSide::Right => "Layers",
    };
    ui.horizontal(|ui| {
        for (label, tab) in [
            (neighbour, SharedTab::Neighbour),
            ("Agent", SharedTab::Agent),
        ] {
            let selected = app.chat_ui.shared_tab == tab;
            let text = if selected {
                RichText::new(label).strong()
            } else {
                RichText::new(label)
            };
            let response = ui.selectable_label(selected, text);
            if response.has_focus() {
                // the ring the dock's tab row draws as well, so that both rows of tabs look alike
                ui.painter().rect_stroke(
                    response.rect.expand(2.0),
                    2.0,
                    egui::Stroke::new(2.0, theme::active(ui.visuals())),
                    egui::StrokeKind::Outside,
                );
            }
            response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, label));
            if response.clicked() {
                app.chat_ui.shared_tab = tab;
            }
        }
    });
}

/// Whether the place the chat shares with the panel of its side shows the chat now.
#[must_use]
pub fn shows_the_chat(app: &NavesApp) -> bool {
    app.chat_ui.shared_tab == SharedTab::Agent
}

/// The panel's content: the header, then the conversation and the field.
pub fn inside(app: &mut NavesApp, ui: &mut egui::Ui) {
    header(app, ui);
    ui.add_space(GAP);
    ui.separator();
    ui.add_space(GAP);
    agent_view::body(app, ui);
}

/// The name the header shows: the agent of the running session, or the one the settings name.
#[must_use]
pub fn agent_name(app: &NavesApp) -> String {
    if !app.chat.agent_name.is_empty() {
        return app.chat.agent_name.clone();
    }
    let chosen = app.prefs.agent.use_agent.as_deref();
    app.prefs
        .agent
        .agents
        .iter()
        .find(|agent| Some(agent.id.as_str()) == chosen)
        .map_or_else(|| NAME.to_string(), |agent| agent.name.clone())
}

/// The agent's name: a line while one agent is set up, a menu that talks to another one while several are.
fn name(app: &mut NavesApp, ui: &mut egui::Ui) {
    let name = agent_name(app);
    if app.prefs.agent.agents.len() < 2 {
        ui.label(RichText::new(name).strong());
        return;
    }
    let mut chosen = None;
    egui::ComboBox::from_id_salt("agent-of-the-chat")
        .selected_text(RichText::new(name).strong())
        .show_ui(ui, |ui| {
            for agent in &app.prefs.agent.agents {
                let current = app.prefs.agent.use_agent.as_deref() == Some(agent.id.as_str());
                if ui.selectable_label(current, &agent.name).clicked() {
                    chosen = Some(agent.id.clone());
                }
            }
        });
    if let Some(id) = chosen {
        app.agent_switch(ui.ctx(), &id);
    }
}

/// The agent's name, its state in words, and the way to the other side and to closing the panel.
fn header(app: &mut NavesApp, ui: &mut egui::Ui) {
    let state = state_word(app.chat.state);
    let quiet = ui.visuals().weak_text_color();
    ui.horizontal(|ui| {
        name(app, ui);
        ui.label(RichText::new(state).color(quiet));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let close = ui.button(CLOSE_GLYPH).on_hover_text("Close the chat");
            close.widget_info(|| WidgetInfo::labeled(Role::Button, true, CLOSE_LABEL));
            if close.clicked() {
                app.toggle_chat();
            }
            let switch = ui
                .button(MOVE_GLYPH)
                .on_hover_text("Move the chat to the other side");
            switch.widget_info(|| WidgetInfo::labeled(Role::Button, true, MOVE_LABEL));
            if switch.clicked() {
                app.move_chat();
            }
            // a conversation of its own, with the same agent: an agent that had stopped starts with the first
            // message of the new one
            let again = restart_word(app);
            let restart = ui
                .add(egui::Button::new(again).frame_when_inactive(false))
                .on_hover_text("Begin a new conversation, with the same agent");
            restart.widget_info(|| WidgetInfo::labeled(Role::Button, true, again));
            if restart.clicked() {
                if again == START_AGAIN {
                    app.agent_restart(ui.ctx());
                } else {
                    app.agent_new_chat();
                }
            }
        });
    });
}
