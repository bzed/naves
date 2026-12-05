// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The chat panel: where it stands, how wide it is and its header. What is inside is [`super::agent_view`]'s.
//!
//! The panel is a side panel at the outer edge of the window, on the right by default and outside the stack
//! (spec 5.6). In a window too narrow for the map to keep 360 px it takes the place of the panel of its side
//! instead, and that place gets two tabs; [`super::layout::slot_for`] decides which.

use eframe::egui::accesskit::Role;
use eframe::egui::{self, IntoAtoms, RichText, WidgetInfo};
use naves_core::prefs::{
    AgentCommand, ChosenValue, ModelChoice, PANEL_WIDTH, PANEL_WIDTH_DEFAULT, PanelSide,
};

use super::conversation::Entry;
use super::{NavesApp, agent_view, shortcuts, theme};
use crate::agent::events::{AgentState, Chosen, SettingKind, SettingValue, SettingView};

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
/// The id of the picker of the header, so that its menu is one menu across frames.
const PICKER: &str = "agent-and-model";
/// The option id the settings of an agent remember its model under while it does not run (spec 5.9).
const MODEL: &str = "model";
/// What a menu of the header says while a turn runs: the agents' behaviour mid-turn is nothing to rely on.
const WAIT: &str = "Change it when the turn is over";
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
    reason = "one separate choice each: open, the view follows, it goes to the newest entry now, the field takes the cursor, and the agent started for this opening"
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
    /// The agent of the settings was started for this opening of the panel: it starts once, and an agent that
    /// stopped afterwards is not started again by itself.
    pub auto_started: bool,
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
            auto_started: false,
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
    // an agent that ended during its start leaves the conversation empty, but what it printed is there
    let stopped = app.chat.state == AgentState::Stopped
        && (!app.chat.entries.is_empty() || app.chat.stderr_tail.is_some());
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

/// Starts the agent the settings name, once for each opening of the panel, so that its settings and its model fill
/// the header before the first message; opening a session sends no prompt. Without an agent of the settings nothing
/// is started and nothing is said here: that note belongs to the first message (spec 5.6).
fn start_once(app: &mut NavesApp, ctx: &egui::Context) {
    if app.chat_ui.auto_started {
        return;
    }
    app.chat_ui.auto_started = true;
    let chosen = app.prefs.agent.use_agent.as_deref();
    let set_up = app
        .prefs
        .agent
        .agents
        .iter()
        .any(|agent| Some(agent.id.as_str()) == chosen);
    if set_up && app.agent_client.is_none() {
        app.agent_start(ctx);
    }
}

/// The panel's content: the header, then the conversation and the field.
pub fn inside(app: &mut NavesApp, ui: &mut egui::Ui) {
    // this is where the panel is drawn, whether it stands beside the map or in the place it shares: an agent that
    // is set up starts with it
    start_once(app, ui.ctx());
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

/// What a row of the picker's menu asks for.
enum Picked {
    /// Talk to this agent from now on.
    Agent(String),
    /// Answer with this model, of this agent.
    Model { agent: String, value: String },
}

/// The model setting of the session that runs, when it has one.
fn model_setting(app: &NavesApp) -> Option<&SettingView> {
    app.chat
        .settings
        .iter()
        .find(|setting| setting.kind == SettingKind::Model)
}

/// The name of a model among the ones an agent offered; the value itself when the agent no longer offers it.
fn model_name(models: &[ModelChoice], value: &str) -> String {
    models
        .iter()
        .find(|model| model.value == value)
        .map_or_else(|| value.to_string(), |model| model.name.clone())
}

/// The model an agent answers with: the value of the setting of its running session, or the one its settings
/// remember for the next one (spec 5.9).
fn model_of(app: &NavesApp, agent: &AgentCommand) -> Option<String> {
    if app.prefs.agent.use_agent.as_deref() == Some(agent.id.as_str())
        && let Some(setting) = model_setting(app)
        && let SettingValue::Select { current, .. } = &setting.value
    {
        return Some(current.clone());
    }
    match agent.chosen.get(MODEL) {
        Some(ChosenValue::Value(value)) => Some(value.clone()),
        _ => None,
    }
}

/// One row of a menu, saying which value is the one in use: the mark of the text, and the state in words for
/// screen readers, since it is never the colour alone (spec 5.6). Returns whether the row was clicked.
fn choice_row(ui: &mut egui::Ui, selected: bool, text: &str) -> bool {
    let row = ui.selectable_label(selected, text);
    row.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, text.to_owned()));
    row.clicked()
}

/// The picker of the header's first line: the agent's name in the strong text next to its model in the quiet one,
/// and a menu that lists every agent with the models it offered last time (spec 5.9).
fn picker(app: &mut NavesApp, ui: &mut egui::Ui, enabled: bool) {
    let name = agent_name(app);
    if app.prefs.agent.agents.is_empty() {
        // nothing to pick: there is no agent of the settings
        ui.label(RichText::new(name).strong());
        return;
    }
    let quiet = ui.visuals().weak_text_color();
    let here = app.prefs.agent.use_agent.clone();
    let model = app
        .prefs
        .agent
        .agents
        .iter()
        .find(|agent| Some(agent.id.as_str()) == here.as_deref())
        .and_then(|agent| model_of(app, agent).map(|value| model_name(&agent.models, &value)));
    let shown = match model {
        Some(model) => (
            RichText::new(name).strong(),
            RichText::new(model).color(quiet),
        )
            .into_atoms(),
        None => RichText::new(name).strong().into_atoms(),
    };
    let mut picked = None;
    let menu = ui.add_enabled_ui(enabled, |ui| {
        egui::ComboBox::from_id_salt(PICKER)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for agent in &app.prefs.agent.agents {
                    let current = Some(agent.id.as_str()) == here.as_deref();
                    if choice_row(ui, current, &agent.name) {
                        picked = Some(Picked::Agent(agent.id.clone()));
                    }
                    if agent.models.is_empty() {
                        continue;
                    }
                    // the models of that agent, indented under its name, the one in use marked
                    let now = model_of(app, agent);
                    ui.indent((&agent.id, "models"), |ui| {
                        for offered in &agent.models {
                            let marked = now.as_deref() == Some(offered.value.as_str());
                            let text = if marked {
                                format!("{} {}", agent_view::DONE, offered.name)
                            } else {
                                offered.name.clone()
                            };
                            if choice_row(ui, marked, &text) {
                                picked = Some(Picked::Model {
                                    agent: agent.id.clone(),
                                    value: offered.value.clone(),
                                });
                            }
                        }
                    });
                }
            })
    });
    if !enabled {
        menu.inner.response.on_disabled_hover_text(WAIT);
    }
    match picked {
        Some(Picked::Agent(id)) => app.agent_switch_to(ui.ctx(), &id, None),
        Some(Picked::Model { agent, value }) => {
            // a model of the running agent changes its session; one of another agent waits for its next session
            let setting = if app.agent_client.is_some()
                && app.prefs.agent.use_agent.as_deref() == Some(agent.as_str())
            {
                model_setting(app).map(|setting| setting.id.clone())
            } else {
                None
            };
            match setting {
                Some(id) => app.agent_set_setting(&id, Chosen::Value(value)),
                None => app.agent_switch_to(ui.ctx(), &agent, Some(&value)),
            }
        }
        None => {}
    }
}

/// The settings of the second line in the order spec 5.9 gives them: the model is the picker's, thinking comes
/// first, then mode, then the rest in the agent's order.
fn settings_order(app: &NavesApp) -> Vec<usize> {
    let rank = |kind: SettingKind| match kind {
        SettingKind::Thinking => 0,
        SettingKind::Mode => 1,
        SettingKind::Other => 2,
        SettingKind::Model => 3,
    };
    let mut order: Vec<(u8, usize)> = app
        .chat
        .settings
        .iter()
        .enumerate()
        .filter(|(_, setting)| setting.kind != SettingKind::Model)
        .map(|(index, setting)| (rank(setting.kind), index))
        .collect();
    // a stable sort: the settings of one kind keep the agent's order
    order.sort_by_key(|(rank, _)| *rank);
    order.into_iter().map(|(_, index)| index).collect()
}

/// One of the agent's other settings: label and value as a menu of its choices, or, for a yes-or-no setting, as a
/// checkbox with the agent's name for it (spec 5.9).
fn setting_menu(ui: &mut egui::Ui, setting: &SettingView, enabled: bool) -> Option<Chosen> {
    let mut picked = None;
    match &setting.value {
        SettingValue::Select { current, choices } => {
            let quiet = ui.visuals().weak_text_color();
            let shown = choices
                .iter()
                .find(|choice| &choice.value == current)
                .map_or_else(|| current.clone(), |choice| choice.name.clone());
            let menu = ui.add_enabled_ui(enabled, |ui| {
                // the name in front of its value, as the spec draws it: egui puts a combo box's own label behind it
                ui.label(setting.name.clone());
                egui::ComboBox::from_id_salt(("setting", &setting.id))
                    .selected_text(RichText::new(shown).color(quiet))
                    .show_ui(ui, |ui| {
                        for choice in choices {
                            let marked = &choice.value == current;
                            if choice_row(ui, marked, &choice.name) {
                                picked = Some(Chosen::Value(choice.value.clone()));
                            }
                        }
                    })
            });
            if !enabled {
                menu.inner.response.on_disabled_hover_text(WAIT);
            }
        }
        SettingValue::Toggle(on) => {
            let mut value = *on;
            let toggle = ui.add_enabled(
                enabled,
                egui::Checkbox::new(&mut value, setting.name.clone()),
            );
            // only what the user changed, not what the agent has
            if value != *on {
                picked = Some(Chosen::Toggle(value));
            }
            if !enabled {
                toggle.on_disabled_hover_text(WAIT);
            }
        }
    }
    picked
}

/// The header's second line: the agent's other settings, and the way to a new chat at the right end.
fn settings_line(app: &mut NavesApp, ui: &mut egui::Ui) {
    let enabled = app.chat.state != AgentState::Working;
    let order = settings_order(app);
    let mut picked = None;
    ui.horizontal(|ui| {
        for index in order {
            let Some(setting) = app.chat.settings.get(index) else {
                continue;
            };
            if let Some(value) = setting_menu(ui, setting, enabled) {
                picked = Some((setting.id.clone(), value));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            restart(app, ui);
        });
    });
    if let Some((id, value)) = picked {
        app.agent_set_setting(&id, value);
    }
}

/// The button that starts a conversation over: "New chat", or "Start again" once the agent is gone, since it
/// starts the agent again then (spec 5.6). It stands at the right end of the second line.
fn restart(app: &mut NavesApp, ui: &mut egui::Ui) {
    let again = restart_word(app);
    let button = ui
        .add(egui::Button::new(again).frame_when_inactive(false))
        .on_hover_text("Begin a new conversation, with the same agent");
    button.widget_info(|| WidgetInfo::labeled(Role::Button, true, again));
    if button.clicked() {
        if again == START_AGAIN {
            app.agent_restart(ui.ctx());
        } else {
            app.agent_new_chat();
        }
    }
}

/// The header: the picker with the state in words and the way to the other side and to closing the panel, then
/// the agent's other settings under it (spec 5.9).
fn header(app: &mut NavesApp, ui: &mut egui::Ui) {
    let state = state_word(app.chat.state);
    let quiet = ui.visuals().weak_text_color();
    let enabled = app.chat.state != AgentState::Working;
    ui.horizontal(|ui| {
        picker(app, ui, enabled);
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
        });
    });
    settings_line(app, ui);
}
