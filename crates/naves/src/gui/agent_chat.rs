// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The editor's side of the agent chat: starting the agent with the first message, handing it what the editor
//! shows, taking in what it reports, and reading the project files again after every turn.

use std::path::Path;

use eframe::egui;
use naves_core::edits::{GroundEdits, ObjectEdits, TerrainEdits, WayEdits};
use naves_core::prefs::{ChosenValue, MAX_CHOSEN, MAX_MODELS, ModelChoice};
use naves_core::project::Project;

use super::conversation::Entry;
use super::levels::Level;
use super::{NavesApp, edit, problems};
use crate::agent::client::AgentClient;
use crate::agent::events::{
    AgentState, Chosen, Command, Event, SettingKind, SettingValue, SettingView,
};

/// How many events one frame takes in; the rest wait for the next frame.
const PER_FRAME: usize = 256;

/// The most of a project file the editor reads after a turn; a file over it counts as damaged. The agent is
/// untrusted, and the read is on the GUI thread. (The codebase has no limit of its own for these files.)
const MAX_FILE: u64 = 16 * 1024 * 1024;

/// A project file as the editor read it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Seen {
    #[default]
    Missing,
    Text(String),
    /// It cannot be used as it is: too large, or not readable text. Says why.
    Unusable(String),
}

impl Seen {
    fn read(path: &Path) -> Self {
        use std::io::Read;
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::Missing,
            Err(e) => return Self::Unusable(format!("the file cannot be read: {e}")),
        };
        let too_big = || Self::Unusable("the file is larger than 16 MiB".to_string());
        if file.metadata().is_ok_and(|m| m.len() > MAX_FILE) {
            return too_big();
        }
        // a file that grows while it is read is cut one byte over the cap
        let mut text = String::new();
        match file.take(MAX_FILE + 1).read_to_string(&mut text) {
            Ok(_) if u64::try_from(text.len()).unwrap_or(u64::MAX) > MAX_FILE => too_big(),
            Ok(_) => Self::Text(text),
            Err(e) => Self::Unusable(format!("the file cannot be read: {e}")),
        }
    }
}

/// The project files an agent may change, as they were when the editor last looked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Files {
    project: Seen,
    ways: Seen,
    terrain: Seen,
    ground: Seen,
    objects: Seen,
}

impl Files {
    pub(super) fn read(dir: &Path) -> Self {
        Self {
            project: Seen::read(&dir.join("naves.toml")),
            ways: Seen::read(&dir.join("edits").join("ways.toml")),
            terrain: Seen::read(&dir.join("edits").join("terrain.toml")),
            ground: Seen::read(&dir.join("edits").join("ground.toml")),
            objects: Seen::read(&dir.join("edits").join("objects.toml")),
        }
    }
}

/// What is wrong with the files the agent left; each is a Problems row until the file is good again.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct AgentProblems {
    project: Option<String>,
    edits: Option<String>,
    terrain: Option<String>,
    ground: Option<String>,
    objects: Option<String>,
}

impl AgentProblems {
    /// The rows for the Problems list.
    pub(super) fn rows(&self) -> Vec<problems::Problem> {
        let project = self.project.iter().cloned().map(problems::Problem::note);
        let edits = self.edits.iter().cloned().map(|message| problems::Problem {
            level: Some(Level::Roads),
            ..problems::Problem::note(message)
        });
        let terrain = self
            .terrain
            .iter()
            .cloned()
            .map(|message| problems::Problem {
                level: Some(Level::Terrain),
                ..problems::Problem::note(message)
            });
        let ground = self
            .ground
            .iter()
            .cloned()
            .map(|message| problems::Problem {
                level: Some(Level::Ground),
                ..problems::Problem::note(message)
            });
        let objects = self
            .objects
            .iter()
            .cloned()
            .map(|message| problems::Problem {
                level: Some(Level::Objects),
                ..problems::Problem::note(message)
            });
        project
            .chain(edits)
            .chain(terrain)
            .chain(ground)
            .chain(objects)
            .collect()
    }

    /// The files the session wrote itself: their rows are obsolete.
    pub(super) fn files_written(&mut self, written: edit::Written) {
        if written.ways {
            self.edits = None;
        }
        if written.terrain {
            self.terrain = None;
        }
        if written.ground {
            self.ground = None;
        }
        if written.objects {
            self.objects = None;
        }
    }

    /// The settings were saved: `naves.toml` is good again.
    pub(super) fn project_saved(&mut self) {
        self.project = None;
    }
}

/// The models an agent's settings offer: the choices of its model setting, at most [`MAX_MODELS`] of them. `None`
/// when the agent has no model select, so that what was remembered earlier stays.
fn models_of(settings: &[SettingView]) -> Option<Vec<ModelChoice>> {
    let setting = settings
        .iter()
        .find(|setting| setting.kind == SettingKind::Model)?;
    let SettingValue::Select { choices, .. } = &setting.value else {
        return None;
    };
    Some(
        choices
            .iter()
            .take(MAX_MODELS)
            .map(|choice| ModelChoice {
                value: choice.value.clone(),
                name: choice.name.clone(),
            })
            .collect(),
    )
}

impl NavesApp {
    /// Starts the agent of the settings in the project folder. Without one, the conversation gets the note that
    /// says where to set it up. Returns whether an agent is running now.
    pub(super) fn agent_start(&mut self, ctx: &egui::Context) -> bool {
        if self.agent_client.is_some() {
            return true;
        }
        let chosen = self.prefs.agent.use_agent.as_deref();
        let Some(agent) = self
            .prefs
            .agent
            .agents
            .iter()
            .find(|a| Some(a.id.as_str()) == chosen)
            .cloned()
        else {
            self.chat.push(Entry::Note(
                "No agent is set up. Choose one in Settings → Agent.".to_string(),
            ));
            return false;
        };
        let rt = match self.agent_runtime.handle() {
            Ok(rt) => rt,
            Err(reason) => {
                self.chat
                    .push(Entry::Note(format!("The agent cannot start: {reason}")));
                return false;
            }
        };
        // the exact editor, only while agents may use it (the client says so in a note otherwise: the setting is
        // off, or it is on and the editor's connection did not start)
        let (mcp, no_editor_note) = if self.agent_wanted() {
            (
                self.agent
                    .as_ref()
                    .map(super::agent_server::AgentServer::bridge_entry),
                crate::agent::client::EDITOR_FAILED_NOTE,
            )
        } else {
            (None, crate::agent::client::NO_EDITOR_NOTE)
        };
        let repaint = ctx.clone();
        let wake = move || repaint.request_repaint();
        let dir = self.form.dir().to_path_buf();
        // what the user last picked for this agent's settings (spec 5.9): the settings remember them
        let remembered: Vec<(String, Chosen)> = agent
            .chosen
            .iter()
            .map(|(id, value)| {
                let value = match value {
                    ChosenValue::Value(value) => Chosen::Value(value.clone()),
                    ChosenValue::Toggle(on) => Chosen::Toggle(*on),
                };
                (id.clone(), value)
            })
            .collect();
        #[cfg(test)]
        let started = match self.agent_fake.take() {
            Some(stream) => Ok(AgentClient::start_in_process(
                &rt,
                tokio::io::split(stream),
                &dir,
                mcp,
                no_editor_note,
                remembered.clone(),
                wake,
            )),
            None => AgentClient::start(&rt, &agent, &dir, mcp, no_editor_note, remembered, wake),
        };
        #[cfg(not(test))]
        let started = AgentClient::start(&rt, &agent, &dir, mcp, no_editor_note, remembered, wake);
        match started {
            Ok(client) => {
                self.files_seen = Some(Files::read(&dir));
                self.agent_ctx = Some(ctx.clone());
                self.chat.agent_name = agent.name;
                self.chat.state = AgentState::Starting;
                // the words of the session that ended are none of this one's
                self.chat.stderr_tail = None;
                self.agent_client = Some(client);
                true
            }
            Err(reason) => {
                self.chat.push(Entry::Note(reason));
                false
            }
        }
    }

    /// Sends the user's message with the context block; the first message starts the agent. Returns whether it
    /// was sent (no agent is set up, or it could not start: the conversation says why).
    pub(super) fn agent_send(&mut self, ctx: &egui::Context, text: &str) -> bool {
        if !self.agent_start(ctx) {
            return false;
        }
        let context = self.agent_context();
        // the first message after a switch carries the conversation the user had before it, once (spec 5.9)
        let earlier = self.carry.take().unwrap_or_default();
        self.chat.push(Entry::User {
            text: text.to_string(),
            context: context.clone(),
            earlier: earlier.clone(),
        });
        if let Some(client) = &self.agent_client {
            client.send(Command::Prompt {
                text: text.to_string(),
                context,
                earlier,
            });
        }
        true
    }

    /// What the editor shows, one line each, in the words of `view_get`.
    pub(super) fn agent_context(&self) -> String {
        let view = self.view_state();
        let r = &view.rect;
        let selection = match &view.selection {
            Some(s) => {
                let mut extra = vec![s.level.clone()];
                extra.extend(s.way.as_ref().map(|w| format!("way {w}")));
                extra.extend(s.node.as_ref().map(|n| format!("node {n}")));
                format!(
                    "{} at {}, {} ({})",
                    s.title,
                    s.at[0],
                    s.at[1],
                    extra.join(", ")
                )
            }
            None => "none".to_string(),
        };
        let pointer = match view.pointer {
            Some([x, y]) => format!("{x}, {y}"),
            None => "not over the map".to_string(),
        };
        format!(
            "Project: {}\nView: x {} to {}, y {} to {} (map metres)\nLevel: {}\nSelection: {selection}\nPointer: {pointer}",
            self.form.project.name, r.x0, r.x1, r.y0, r.y1, view.level
        )
    }

    /// Answers a question of the agent; `None` declines.
    pub(super) fn agent_answer(&mut self, request: u64, option: Option<String>) {
        let label = match &option {
            None => "Declined".to_string(),
            Some(id) => self
                .chat
                .entries
                .iter()
                .rev()
                .find_map(|e| match e {
                    Entry::Question(q, _) if q.request == request => q
                        .options
                        .iter()
                        .find(|o| &o.id == id)
                        .map(|o| o.name.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| id.clone()),
        };
        self.chat.answered(request, &label);
        if let Some(client) = &self.agent_client {
            client.send(Command::Answer { request, option });
        }
    }

    /// Frames the place of a map edit row on the map: the map keeps the shape of its view, and the place gets ten
    /// per cent of its own width around it, or 50 m across when it is smaller than that.
    pub(super) fn agent_go_to(&mut self, at: crate::mcp::editor::ViewRect) {
        if !matches!(self.heightmap, super::worker::HeightmapState::Ready(_)) {
            return; // there is no map to go to yet
        }
        let (cx, cy) = (f64::midpoint(at.x0, at.x1), f64::midpoint(at.y0, at.y1));
        let half = |a: f64, b: f64| ((b - a).abs() / 2.0 * 1.2).max(25.0);
        let (hx, hy) = (half(at.x0, at.x1), half(at.y0, at.y1));
        if [cx, cy, hx, hy].into_iter().any(|v| !v.is_finite()) {
            return;
        }
        let target = crate::mcp::editor::ViewTarget::Rect {
            x0: cx - hx,
            y0: cy - hy,
            x1: cx + hx,
            y1: cy + hy,
        };
        // a place the edit tools refuse is not on the map, and nothing moves then
        self.view_go(target).ok();
    }

    /// Takes back the edit of this undo step, as Ctrl+Z does, when it is still the newest one: a row of an older
    /// edit must never undo what the user did after it. Answers whether it was taken back.
    pub(super) fn agent_undo(&mut self, step: edit::StepId) -> bool {
        let Some(session) = self.edit.session() else {
            return false;
        };
        if session.last_step() != Some(step) {
            return false;
        }
        self.undo();
        // it went through the undo the keys use; it is taken back unless that left the same step on top
        self.edit.session().and_then(edit::EditSession::last_step) != Some(step)
    }

    /// Cancels the running turn.
    pub(super) fn agent_cancel(&self) {
        if let Some(client) = &self.agent_client {
            client.send(Command::Cancel);
        }
    }

    /// Starts a new conversation: the entries go, the agent stays.
    pub(super) fn agent_new_chat(&mut self) {
        if let Some(client) = &self.agent_client {
            client.send(Command::NewChat);
        }
        self.chat.clear();
        // a new chat is a clean start: the conversation of the agent before goes with it (spec 5.9)
        self.carry = None;
        // the next question gives its first option the keyboard, whatever request number it has
        self.chat_ui.question_focus = None;
    }

    /// Starts the agent again after it stopped: the old session ends and the next message opens a new one.
    pub(super) fn agent_restart(&mut self, ctx: &egui::Context) {
        self.agent_stop();
        self.agent_start(ctx);
    }

    /// Talks to another agent of the settings from now on: the running one is ended, the new one starts, and the
    /// conversation stays on screen. Its first message carries the conversation so far, once (spec 5.9). A model
    /// chosen in the picker is remembered for that agent, also when it is the agent the chat already talks to.
    pub(super) fn agent_switch_to(&mut self, ctx: &egui::Context, id: &str, model: Option<&str>) {
        let Some(name) = self
            .prefs
            .agent
            .agents
            .iter()
            .find(|agent| agent.id == id)
            .map(|agent| agent.name.clone())
        else {
            return;
        };
        if let Some(model) = model {
            self.agent_remember(id, "model", &Chosen::Value(model.to_string()));
        }
        if self.prefs.agent.use_agent.as_deref() == Some(id) {
            // the agent the chat talks to: nothing to switch, only the model was to remember
            return;
        }
        // the conversation so far, named for the agent that last answered: one block, whatever came before it
        if self.carry.is_none() {
            let earlier = self.chat.transcript(&self.agent_leaving_name());
            if !earlier.is_empty() {
                self.carry = Some(earlier);
            }
        }
        // every switch says who the chat talks to now, also a second one before a message was sent
        if self.carry.is_some() {
            self.chat.push(Entry::Note(format!(
                "Now talking to {name}. It gets the conversation so far with your next message."
            )));
        }
        self.prefs.agent.use_agent = Some(id.to_string());
        self.save_prefs();
        self.agent_stop();
        self.chat_ui.question_focus = None;
        // the panel starts the agent of the settings once per opening: the agent the user picked starts here
        self.chat_ui.auto_started = false;
        // the name of the agent that left is not the name of this one: the header says what the settings hold
        self.chat.agent_name.clear();
        // it starts at once, so that its settings and its model fill the header
        self.agent_start(ctx);
        ctx.request_repaint();
    }

    /// The name of the agent the chat talks to now: what it called itself, or else what the settings call it.
    fn agent_leaving_name(&self) -> String {
        if !self.chat.agent_name.is_empty() {
            return self.chat.agent_name.clone();
        }
        let chosen = self.prefs.agent.use_agent.as_deref();
        self.prefs
            .agent
            .agents
            .iter()
            .find(|agent| Some(agent.id.as_str()) == chosen)
            .map_or_else(String::new, |agent| agent.name.clone())
    }

    /// Chooses a value for one of the running agent's settings: the session takes it and the agent's settings
    /// remember it, so that its next session opens with it (spec 5.9).
    pub(super) fn agent_set_setting(&mut self, id: &str, value: Chosen) {
        if let Some(agent) = self.prefs.agent.use_agent.clone() {
            self.agent_remember(&agent, id, &value);
        }
        if let Some(client) = &self.agent_client {
            client.send(Command::SetSetting {
                id: id.to_string(),
                value,
            });
        }
    }

    /// Writes down what the user chose for one of an agent's settings, so that its next session opens with it.
    /// The menus offer at most [`MAX_CHOSEN`] settings, and a new one over the limit is not kept.
    fn agent_remember(&mut self, agent: &str, setting: &str, value: &Chosen) {
        let value = match value {
            Chosen::Value(value) => ChosenValue::Value(value.clone()),
            Chosen::Toggle(on) => ChosenValue::Toggle(*on),
        };
        let Some(agent) = self
            .prefs
            .agent
            .agents
            .iter_mut()
            .find(|candidate| candidate.id == agent)
        else {
            return;
        };
        if agent.chosen.get(setting) == Some(&value) {
            return;
        }
        if agent.chosen.len() >= MAX_CHOSEN && !agent.chosen.contains_key(setting) {
            return;
        }
        agent.chosen.insert(setting.to_string(), value);
        self.save_prefs();
    }

    /// Logs in with one of the methods the agent offered; the conversation is opened afterwards.
    pub(super) fn agent_log_in(&mut self, method: &str) {
        if let Some(client) = &self.agent_client {
            client.send(Command::Authenticate {
                method: method.to_string(),
            });
        }
    }

    /// Ends the agent. The next message starts it again. The agent leaves in the session's own task, so that
    /// stopping never holds up a frame; the editor checks each frame whether it is over.
    pub(super) fn agent_stop(&mut self) {
        if let Some(client) = self.agent_client.take() {
            self.agents_stopping.push(client.stop());
            self.chat.state = AgentState::Stopped;
            // the settings belonged to the session that ends: the header has none to offer until the next one
            self.chat.settings.clear();
            // its questions cannot be answered any more: the session answers them as cancelled, and so does the
            // chat, so that nothing of the dead agent stays pinned above the field
            self.chat.cancelled();
        }
    }

    /// Takes in what the agent reported (at most [`PER_FRAME`] events); after a turn the project files are read
    /// again. Runs in every frame, also while the window is hidden.
    pub(super) fn poll_agent_chat(&mut self) {
        let Some(client) = self.agent_client.as_mut() else {
            return;
        };
        let (mut taken, mut turn_ended, mut stopped) = (0, false, false);
        // the last list of settings this frame, taken in after the session's borrow ends
        let mut settings = None;
        while taken < PER_FRAME
            && let Some(event) = client.try_event()
        {
            taken += 1;
            turn_ended |= matches!(event, Event::TurnEnded { .. });
            stopped |= matches!(event, Event::State(AgentState::Stopped));
            if let Event::Settings(list) = &event {
                settings = Some(list.clone());
            }
            self.chat.apply(event);
        }
        if stopped {
            // the session is over: the next message starts the agent again
            self.agent_client = None;
        }
        if let Some(list) = settings {
            self.remember_models(&list);
        }
        if taken == PER_FRAME
            && let Some(ctx) = &self.agent_ctx
        {
            ctx.request_repaint();
        }
        if turn_ended {
            self.read_files_after_turn();
        }
    }

    /// Takes the models the running agent offered into its settings, so that the chat can offer them while it is
    /// not running (spec 5.9). What the user picks is written by the chat's menus, not from here.
    fn remember_models(&mut self, settings: &[SettingView]) {
        let Some(models) = models_of(settings) else {
            return;
        };
        let id = self.prefs.agent.use_agent.clone();
        let Some(agent) = self
            .prefs
            .agent
            .agents
            .iter_mut()
            .find(|agent| Some(&agent.id) == id.as_ref())
        else {
            return;
        };
        if agent.models == models {
            return;
        }
        agent.models = models;
        self.save_prefs();
    }

    /// The agent may have changed `naves.toml`, `edits/ways.toml`, `edits/terrain.toml`, `edits/ground.toml` and
    /// `edits/objects.toml` during the turn: the editor follows. Each file is read once, with a cap.
    pub(super) fn read_files_after_turn(&mut self) {
        let dir = self.form.dir().to_path_buf();
        let now = Files::read(&dir);
        let before = self.files_seen.replace(now.clone()).unwrap_or_default();
        if now.project != before.project {
            self.adopt_agent_project(&now.project);
        }
        if now.ways != before.ways
            || now.terrain != before.terrain
            || now.ground != before.ground
            || now.objects != before.objects
        {
            self.adopt_agent_edits(&before, &now);
        }
    }

    /// Takes `naves.toml` as the agent left it into the form, or says it is damaged and keeps the form.
    fn adopt_agent_project(&mut self, seen: &Seen) {
        let parsed = match seen {
            Seen::Text(text) => Project::parse(text).map_err(|e| e.to_string()),
            Seen::Missing => Err("the file is missing".to_string()),
            Seen::Unusable(why) => Err(why.clone()),
        };
        match parsed {
            Ok(saved) => {
                self.agent_problems.project = None;
                if saved != self.form.project {
                    self.form.project = saved;
                    self.settings_changed();
                }
            }
            Err(error) => {
                self.agent_problems.project = Some(format!(
                    "The agent left naves.toml damaged: {error}. The editor keeps its settings."
                ));
            }
        }
    }

    /// Takes `edits/ways.toml`, `edits/terrain.toml`, `edits/ground.toml` and `edits/objects.toml` as the agent left
    /// them: the files that can be read become one undo step, the ones that cannot become a problem row and the
    /// editor keeps what it has.
    fn adopt_agent_edits(&mut self, before: &Files, now: &Files) {
        let ways = match &now.ways {
            Seen::Text(text) => WayEdits::parse(text).map_err(|e| e.to_string()),
            Seen::Missing => Ok(WayEdits::default()),
            Seen::Unusable(why) => Err(why.clone()),
        };
        let terrain = match &now.terrain {
            Seen::Text(text) => TerrainEdits::parse(text).map_err(|e| e.to_string()),
            Seen::Missing => Ok(TerrainEdits::default()),
            Seen::Unusable(why) => Err(why.clone()),
        };
        let ground = match &now.ground {
            Seen::Text(text) => GroundEdits::parse(text).map_err(|e| e.to_string()),
            Seen::Missing => Ok(GroundEdits::default()),
            Seen::Unusable(why) => Err(why.clone()),
        };
        let objects = match &now.objects {
            Seen::Text(text) => ObjectEdits::parse(text).map_err(|e| e.to_string()),
            Seen::Missing => Ok(ObjectEdits::default()),
            Seen::Unusable(why) => Err(why.clone()),
        };
        self.agent_problems.edits = ways.as_ref().err().map(|error| {
            format!(
                "The agent left edits/ways.toml damaged: {error}. The editor keeps its edits; Ctrl+Z still works."
            )
        });
        self.agent_problems.terrain = terrain.as_ref().err().map(|error| {
            format!(
                "The agent left edits/terrain.toml damaged: {error}. The editor keeps its edits; Ctrl+Z still works."
            )
        });
        self.agent_problems.ground = ground.as_ref().err().map(|error| {
            format!(
                "The agent left edits/ground.toml damaged: {error}. The editor keeps its edits; Ctrl+Z still works."
            )
        });
        self.agent_problems.objects = objects.as_ref().err().map(|error| {
            format!(
                "The agent left edits/objects.toml damaged: {error}. The editor keeps its edits; Ctrl+Z still works."
            )
        });
        // a damaged file leaves the other problems of the edit session alone: its row is the one that says it
        let healthy = ways.is_ok() && terrain.is_ok() && ground.is_ok() && objects.is_ok();
        let (ways, terrain, ground, objects) = (ways.ok(), terrain.ok(), ground.ok(), objects.ok());
        // while the source is being read, it reads the file itself
        let dir = self.form.dir().to_path_buf();
        let Some(session) = self.edit.session_mut() else {
            return;
        };
        // only what the turn changed: a file that the agent left as it was is no new undo step
        let ways = ways.filter(|edits| now.ways != before.ways && session.source.edits != *edits);
        let terrain = terrain
            .filter(|edits| now.terrain != before.terrain && session.source.terrain != *edits);
        let ground =
            ground.filter(|edits| now.ground != before.ground && session.source.ground != *edits);
        let objects = objects
            .filter(|edits| now.objects != before.objects && session.source.objects != *edits);
        let ground_changed = ground.is_some();
        if ways.is_some() || terrain.is_some() || ground_changed || objects.is_some() {
            session.adopt(
                &dir,
                ways.as_ref(),
                terrain.as_ref(),
                ground.as_ref(),
                objects.as_ref(),
            );
        }
        if ground_changed {
            // what the agent painted is on the map once the surfaces are decided again
            self.reload_ground();
        }
        if healthy {
            self.edit_result(Ok(())).ok(); // no error to report: this drops the selection of a gone road
        }
    }
}
