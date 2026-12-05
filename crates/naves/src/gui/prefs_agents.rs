// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The first section of Settings → Agent: the agents the chat starts (spec 5.7).
//!
//! One row per agent, and a row is quiet until you change it: what the chat starts is the only mark, the line
//! under the name says what the row runs, and the fields of the command and its arguments unfold on **Change**.
//! Nothing is written while a row does not pass [`AgentCommand::check`]: the row says what to fix instead, and the
//! settings on disk stay as they are.

use std::collections::BTreeMap;
use std::sync::mpsc;

use eframe::egui::accesskit::Role;
use eframe::egui::{self, RichText, WidgetInfo};
use naves_core::prefs::{AgentCommand, ChosenValue, MAX_AGENTS, ModelChoice};

use super::NavesApp;
use super::theme::{active, problem};
use crate::agent::client::AgentClient;
use crate::agent::presets::{PRESETS, new_id};

/// The heading of the section.
pub(super) const HEADING: &str = "Agents for the chat";
/// What an install without an agent says.
pub(super) const NO_AGENT: &str = "No agent yet. Add one to talk to it in the chat panel.";
/// The button that offers the presets.
pub(super) const ADD: &str = "Add";
/// The last entry of that menu: an agent that is not in the table.
pub(super) const OTHER: &str = "Other program…";
/// What the menu says of a preset whose program is not installed.
pub(super) const MISSING: &str = "not installed";
/// The sign of a command whose program has to be typed.
const CLOSE: &str = "×";
/// How far the lines under a row's name are indented, so that they stand under the name.
const INDENT: f32 = 22.0;
/// How wide the fields of a row are.
const FIELD_WIDTH: f32 = 300.0;

/// The state of the section while the window is open: the rows as they are edited, and what their tests said.
#[derive(Debug, Default)]
pub(super) struct Rows {
    /// One per agent, in the order of the settings.
    drafts: Vec<Draft>,
    /// The id of the row whose fields are unfolded.
    open: Option<String>,
    /// What the last test of each row said, by agent id.
    answers: BTreeMap<String, Answer>,
    /// Whether each preset's program is installed, in the order of [`PRESETS`]; looked up when the tab opens.
    installed: Vec<bool>,
}

/// A row as it is edited: the entry's fields as text, and why it cannot be saved.
#[derive(Debug, Clone, Default)]
struct Draft {
    id: String,
    name: String,
    command: String,
    args: Vec<String>,
    /// What the chat remembers for the agent, kept as it is: the row has no field for it.
    chosen: BTreeMap<String, ChosenValue>,
    /// The models the agent offered last time, kept as they are.
    models: Vec<ModelChoice>,
    /// The sentence under the row while it does not pass.
    problem: Option<String>,
}

impl Draft {
    /// The row of an entry of the settings.
    fn of(agent: &AgentCommand) -> Self {
        Self {
            id: agent.id.clone(),
            name: agent.name.clone(),
            command: agent.command.display().to_string(),
            args: agent.args.clone(),
            chosen: agent.chosen.clone(),
            models: agent.models.clone(),
            problem: None,
        }
    }

    /// The entry the fields hold. An argument row left blank says nothing and is not passed on; every other argument
    /// is taken whole, the spaces around its text included.
    fn agent(&self) -> AgentCommand {
        AgentCommand {
            id: self.id.clone(),
            name: self.name.clone(),
            command: self.command.trim().into(),
            args: self
                .args
                .iter()
                .filter(|a| !a.trim().is_empty())
                .cloned()
                .collect(),
            chosen: self.chosen.clone(),
            models: self.models.clone(),
        }
    }

    /// What the row runs, for the quiet line under its name.
    fn summary(&self) -> String {
        let parts: Vec<&str> = std::iter::once(self.command.as_str())
            .chain(self.args.iter().map(String::as_str))
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        parts.join(" ")
    }

    /// Takes the `i`th argument away; a number that is not in the list does nothing.
    fn remove_argument(&mut self, i: usize) {
        if i < self.args.len() {
            self.args.remove(i);
        }
    }
}

/// What the last test of a row said.
#[derive(Debug)]
enum Answer {
    /// The agent runs on the runtime; the window checks each frame whether it answered.
    Running(mpsc::Receiver<Result<(String, Option<String>), String>>),
    /// Who the agent is.
    Ready(String),
    /// Why it did not answer.
    Failed(String),
}

/// What a row asked for while it was drawn. The rows are drawn first and the asks are done afterwards, so that
/// drawing never changes what it reads.
#[derive(Debug)]
enum Ask {
    Use(String),
    Remove(String),
    Unfold(String),
    Test(String, Box<AgentCommand>),
    Add(Option<usize>),
    AddArgument(String),
    RemoveArgument(String, usize),
    /// A field of a row changed: the settings follow when every row passes.
    Edited,
}

impl Rows {
    /// The rows of the settings; the programs of the presets are looked up in `path`.
    pub(super) fn new(app: &NavesApp) -> Self {
        Self {
            drafts: app.prefs.agent.agents.iter().map(Draft::of).collect(),
            open: None,
            answers: BTreeMap::new(),
            installed: PRESETS
                .iter()
                .map(|preset| preset.found(app.search_path.as_deref()).is_some())
                .collect(),
        }
    }

    /// Takes in the answers of tests that ended and asks for a frame while one runs.
    fn poll(&mut self, ctx: &egui::Context) {
        let mut running = false;
        for answer in self.answers.values_mut() {
            let Answer::Running(rx) = answer else {
                continue;
            };
            let got = rx.try_recv();
            match got {
                Ok(Ok((name, version))) => {
                    *answer = Answer::Ready(match version {
                        Some(version) => format!("{name} {version}"),
                        None => name,
                    });
                    running = true;
                }
                Ok(Err(reason)) => {
                    *answer = Answer::Failed(reason);
                    running = true;
                }
                Err(mpsc::TryRecvError::Empty) => running = true,
                Err(mpsc::TryRecvError::Disconnected) => {
                    *answer = Answer::Failed("The test ended without an answer.".to_string());
                    running = true;
                }
            }
        }
        if running {
            ctx.request_repaint();
        }
    }

    /// The presets in the order the menu offers them: the installed ones first, then the missing ones, each in the
    /// order of the table.
    fn menu_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..PRESETS.len()).collect();
        order.sort_by_key(|i| !self.installed.get(*i).copied().unwrap_or(false));
        order
    }
}

/// Draws the section: the agents the chat starts, and **Add** under them.
pub(super) fn section(
    app: &mut NavesApp,
    window: &mut super::prefs_window::PrefsWindow,
    ui: &mut egui::Ui,
) {
    ui.label(RichText::new(HEADING).strong());
    if window.chat_agents.is_none() {
        window.chat_agents = Some(Rows::new(app));
    }
    let Some(rows) = window.chat_agents.as_mut() else {
        return;
    };
    rows.poll(ui.ctx());
    if rows.drafts.is_empty() {
        ui.label(NO_AGENT);
        ui.add_space(4.0);
    }
    let count = rows.drafts.len();
    let used = app.prefs.agent.use_agent.clone();
    let mut asks = Vec::new();
    for (i, draft) in rows.drafts.iter_mut().enumerate() {
        let chosen = used.as_deref() == Some(draft.id.as_str());
        let open = rows.open.as_deref() == Some(draft.id.as_str());
        let edited = row_ui(
            draft,
            chosen,
            open,
            rows.answers.get(&draft.id),
            ui,
            &mut asks,
        );
        if edited {
            // the row was edited: what the last test of another command said is of no use any more
            rows.answers.clear();
            asks.push(Ask::Edited);
        }
        if i + 1 < count {
            ui.add_space(6.0);
        }
    }
    ui.add_space(6.0);
    add_menu(rows, ui, &mut asks);
    apply(app, rows, asks, ui.ctx());
}

/// One row: what the chat starts, the name, its buttons, what it runs and what its last test said; `true` when a
/// field of it changed.
fn row_ui(
    draft: &mut Draft,
    chosen: bool,
    open: bool,
    answer: Option<&Answer>,
    ui: &mut egui::Ui,
    asks: &mut Vec<Ask>,
) -> bool {
    let name = draft.name.clone();
    ui.horizontal(|ui| {
        let on = chosen;
        let radio = ui.radio(on, "Use");
        radio.widget_info(|| {
            WidgetInfo::selected(Role::RadioButton, true, on, format!("Use {name}"))
        });
        if radio.clicked() {
            asks.push(Ask::Use(draft.id.clone()));
        }
        ui.label(RichText::new(&name).strong());
        // a row that does not pass cannot be tested: there would be no program to start
        let testable = draft.agent().check().is_ok();
        for (text, asked) in [
            ("Change", Ask::Unfold(draft.id.clone())),
            ("Test", Ask::Test(draft.id.clone(), Box::new(draft.agent()))),
            ("Remove", Ask::Remove(draft.id.clone())),
        ] {
            let enabled = !matches!(&asked, Ask::Test(..)) || testable;
            // the unfolded row says "Hide" instead of "Change"
            let text = match (&asked, open) {
                (Ask::Unfold(_), true) => "Hide",
                _ => text,
            };
            let mut button = ui.add_enabled(enabled, egui::Button::new(text));
            button.widget_info(|| {
                WidgetInfo::labeled(Role::Button, enabled, format!("{text} {name}"))
            });
            if !enabled {
                button = button.on_disabled_hover_text("Fill in the command first.");
            }
            if button.clicked() {
                asks.push(asked);
            }
        }
    });
    let summary = draft.summary();
    ui.horizontal(|ui| {
        ui.add_space(INDENT);
        ui.add(
            egui::Label::new(RichText::new(summary).weak())
                .truncate()
                .selectable(false),
        );
    });
    match answer {
        Some(Answer::Ready(what)) => {
            ui.horizontal(|ui| {
                ui.add_space(INDENT);
                super::prefs_window::state_line(ui, "✓", what, active(ui.visuals()), false);
            });
        }
        Some(Answer::Failed(why)) => {
            said(ui, "▲", why, true);
        }
        _ => {}
    }
    if let Some(sentence) = &draft.problem {
        ui.horizontal(|ui| {
            ui.add_space(INDENT);
            ui.set_max_width(FIELD_WIDTH);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.colored_label(problem(ui.visuals()), sentence);
        });
    }
    if open {
        return fields_ui(draft, &name, ui, asks);
    }
    false
}

/// A line of a row that says what is wrong: the sign, the words in the colour of a problem, and the same words for
/// screen readers.
fn said(ui: &mut egui::Ui, sign: &str, words: &str, whole: bool) {
    ui.horizontal(|ui| {
        ui.add_space(INDENT);
        ui.set_max_width(FIELD_WIDTH);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        super::prefs_window::state_line(ui, sign, words, problem(ui.visuals()), whole);
    });
}

/// The fields of an unfolded row; `true` when one of them changed.
fn fields_ui(draft: &mut Draft, name: &str, ui: &mut egui::Ui, asks: &mut Vec<Ask>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.add_space(INDENT);
        ui.label("Command");
        // the ids of the fields come from the row, not from the order of the widgets: the sentence under the row
        // comes and goes while you type, and a field that is being typed in keeps the keyboard
        let field = ui.add(
            egui::TextEdit::singleline(&mut draft.command)
                .id(egui::Id::unique(("agent-command", draft.id.as_str())))
                .desired_width(FIELD_WIDTH)
                .hint_text("claude-agent-acp"),
        );
        field.widget_info(|| {
            WidgetInfo::labeled(Role::TextInput, true, format!("Command of {name}"))
        });
        changed |= field.changed();
    });
    let mut removed = None;
    let id = draft.id.clone();
    for (i, arg) in draft.args.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add_space(INDENT);
            let field = ui.add(
                egui::TextEdit::singleline(arg)
                    .id(egui::Id::unique(("agent-argument", id.as_str(), i)))
                    .desired_width(FIELD_WIDTH - 30.0)
                    .hint_text("--acp"),
            );
            field.widget_info(|| {
                WidgetInfo::labeled(
                    Role::TextInput,
                    true,
                    format!("Argument {} of {name}", i + 1),
                )
            });
            changed |= field.changed();
            let button = ui.button(CLOSE);
            button.widget_info(|| {
                WidgetInfo::labeled(
                    Role::Button,
                    true,
                    format!("Remove argument {} of {name}", i + 1),
                )
            });
            if button.clicked() {
                removed = Some(i);
            }
        });
    }
    if let Some(i) = removed {
        asks.push(Ask::RemoveArgument(draft.id.clone(), i));
    }
    ui.horizontal(|ui| {
        ui.add_space(INDENT);
        if ui.button("Add argument").clicked() {
            asks.push(Ask::AddArgument(draft.id.clone()));
        }
    });
    changed
}

/// **Add** and the menu of the presets.
fn add_menu(rows: &Rows, ui: &mut egui::Ui, asks: &mut Vec<Ask>) {
    if rows.drafts.len() >= MAX_AGENTS {
        ui.label(RichText::new(format!("At most {MAX_AGENTS} agents can be set up.")).weak());
        return;
    }
    let order = rows.menu_order();
    let installed = &rows.installed;
    egui::ComboBox::from_id_salt("add-agent")
        .selected_text(ADD)
        .show_ui(ui, |ui| {
            for i in order {
                let Some(preset) = PRESETS.get(i) else {
                    continue;
                };
                ui.horizontal(|ui| {
                    if ui.selectable_label(false, preset.name).clicked() {
                        asks.push(Ask::Add(Some(i)));
                    }
                    if !installed.get(i).copied().unwrap_or(false) {
                        ui.label(RichText::new(MISSING).weak());
                    }
                });
            }
            if ui.selectable_label(false, OTHER).clicked() {
                asks.push(Ask::Add(None));
            }
        });
}

/// Does what the rows asked for, and writes the settings when every row passes.
fn apply(app: &mut NavesApp, rows: &mut Rows, asks: Vec<Ask>, ctx: &egui::Context) {
    let mut changed = false;
    for ask in asks {
        match ask {
            Ask::Use(id) => {
                if app.prefs.agent.agents.iter().any(|agent| agent.id == id) {
                    app.prefs.agent.use_agent = Some(id);
                    app.save_prefs();
                }
            }
            Ask::Remove(id) => {
                rows.drafts.retain(|draft| draft.id != id);
                rows.answers.remove(&id);
                if rows.open.as_deref() == Some(id.as_str()) {
                    rows.open = None;
                }
                changed = true;
            }
            Ask::Unfold(id) => {
                rows.open = (rows.open.as_deref() != Some(id.as_str())).then_some(id);
            }
            Ask::Test(id, agent) => start_test(app, rows, &id, *agent, ctx),
            Ask::Add(preset) => {
                add(app, rows, preset);
                changed = true;
            }
            Ask::AddArgument(id) => {
                if let Some(draft) = rows.drafts.iter_mut().find(|draft| draft.id == id) {
                    draft.args.push(String::new());
                    changed = true;
                }
            }
            Ask::RemoveArgument(id, i) => {
                if let Some(draft) = rows.drafts.iter_mut().find(|draft| draft.id == id) {
                    draft.remove_argument(i);
                    changed = true;
                }
            }
            Ask::Edited => changed = true,
        }
    }
    if changed {
        commit(app, rows);
    }
}

/// Puts the row of a preset, or an empty one, below the others and unfolds it.
fn add(app: &NavesApp, rows: &mut Rows, preset: Option<usize>) {
    let taken = |id: &str| {
        rows.drafts.iter().any(|draft| draft.id == id)
            || app.prefs.agent.agents.iter().any(|agent| agent.id == id)
    };
    let draft = match preset.and_then(|i| PRESETS.get(i)) {
        Some(preset) => {
            let id = new_id(preset.id, taken);
            Draft::of(&preset.agent(id))
        }
        None => Draft {
            id: new_id("custom", taken),
            name: "Another agent".to_string(),
            ..Draft::default()
        },
    };
    rows.open = Some(draft.id.clone());
    rows.drafts.push(draft);
}

/// Writes the rows into the settings when every one of them passes, and says under the others what to fix.
fn commit(app: &mut NavesApp, rows: &mut Rows) {
    let mut agents = Vec::with_capacity(rows.drafts.len());
    let mut all_pass = true;
    for draft in &mut rows.drafts {
        let agent = draft.agent();
        match agent.check() {
            Ok(()) => {
                draft.problem = None;
                agents.push(agent);
            }
            Err(sentence) => {
                draft.problem = Some(sentence);
                all_pass = false;
            }
        }
    }
    if !all_pass {
        return;
    }
    app.prefs.agent.agents = agents;
    // the chat starts one of them, and an agent that is gone is no choice any more
    let known = app
        .prefs
        .agent
        .use_agent
        .as_deref()
        .is_some_and(|id| app.prefs.agent.agents.iter().any(|agent| agent.id == id));
    if !known {
        app.prefs.agent.use_agent = app.prefs.agent.agents.first().map(|agent| agent.id.clone());
    }
    app.save_prefs();
}

/// Runs the test of a row on the agent runtime and keeps the receiver of its answer.
fn start_test(
    app: &mut NavesApp,
    rows: &mut Rows,
    id: &str,
    agent: AgentCommand,
    ctx: &egui::Context,
) {
    let Ok(rt) = app.agent_runtime.handle() else {
        rows.answers.insert(
            id.to_string(),
            Answer::Failed("There is no runtime for the agent.".to_string()),
        );
        return;
    };
    let (tx, rx) = mpsc::channel();
    let dir = app.form.dir().to_path_buf();
    let wake = ctx.clone();
    let for_task = rt.clone();
    drop(rt.spawn(async move {
        let answer = AgentClient::probe(&for_task, &agent, &dir).await;
        // the window is gone when the receiver is; nobody waits for the answer then
        let _ = tx.send(answer);
        wake.request_repaint();
    }));
    rows.answers.insert(id.to_string(), Answer::Running(rx));
}
