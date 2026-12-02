// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The conversation with the agent, as data: what the chat window of the editor shows. Only
//! [`Conversation::apply`] turns the session's events into entries.

use std::collections::{BTreeSet, VecDeque};

use crate::agent::events::{
    AgentState, AuthMethodView, Event, PlanStep, QuestionView, SettingView, ToolCallView,
    ToolContentView,
};
use crate::gui::edit::StepId;
use crate::mcp::editor::ViewRect;

/// How many entries are kept; the oldest are dropped.
pub(crate) const MAX_ENTRIES: usize = 4_000;

/// How many bytes of text the entries may hold together (64 MiB); the oldest entries are dropped beyond it, so that
/// a flooding agent cannot fill memory with 4 000 entries of megabytes each. The newest entry is always kept.
pub(crate) const MAX_BYTES: usize = 64 * 1024 * 1024;

/// How many characters of the conversation the agent the chat switches to gets with the next message, at the
/// most (spec 5.9).
pub(crate) const MAX_CARRIED: usize = 32_000;

/// What the carried conversation says at its top when its oldest lines were left out.
const LEFT_OUT: &str = "(earlier messages left out)";

/// One line of the conversation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Entry {
    /// What the user wrote, with the context block that went with it and, after a switch to another agent, the
    /// conversation it carried (spec 5.9).
    User {
        text: String,
        context: String,
        earlier: String,
    },
    /// The agent's answer; `message` is the session's number of the agent message.
    Agent {
        message: u64,
        /// Who answered, as the agent called itself when it started; empty when it never said. Kept per answer, so
        /// that the answers of an agent the user switched away from keep its name.
        name: String,
        text: String,
    },
    /// The agent's thoughts.
    Thought { message: u64, text: String },
    /// A tool call, kept up to date by its id.
    Tool(ToolCallView),
    /// The agent's plan.
    Plan(Vec<PlanStep>),
    /// A question of the agent and, once there is one, what was answered.
    Question(QuestionView, Option<String>),
    /// A change an agent made to the map, as the editor applied it: what changed, the undo step that has it and,
    /// when the change left a place on the map, where it is.
    MapEdit {
        /// What changed, in the words of the tool ("Changed way 8421").
        label: String,
        /// The step of the undo stack that has the change; its row undoes it while it is the newest.
        step: StepId,
        /// Where the change is, in map metres.
        at: Option<ViewRect>,
    },
    /// A line from Náves itself.
    Note(String),
    /// The editor's connection went while the agent ran: the agent cannot see the map any more, and only a new
    /// chat gives it the editor again.
    Lost,
}

/// The entries, and where the session is.
#[derive(Debug)]
pub(crate) struct Conversation {
    /// The newest entries, at most [`MAX_ENTRIES`].
    pub entries: VecDeque<Entry>,
    /// How many of the oldest entries were dropped.
    pub dropped: usize,
    /// About how many bytes the entries hold.
    held: usize,
    /// Where the session is.
    pub state: AgentState,
    /// The agent's name, once it said it.
    pub agent_name: String,
    /// The ways to log in, while the agent waits for one.
    pub login: Option<Vec<AuthMethodView>>,
    /// The agent's settings as it last sent them, in its order: what the header's menus offer (spec 5.9). Empty
    /// until the session opened, and once it is over.
    pub settings: Vec<SettingView>,
    /// The agent lost the editor: said once per conversation.
    lost: bool,
    /// The agent kept its turn after it was asked to cancel it: the header starts it again then instead of
    /// beginning a new chat (spec 5.6, the words on empty and failed states).
    pub did_not_stop: bool,
    /// The end of what the agent printed before it ended, once it did; the panel shows it while the agent is gone.
    pub stderr_tail: Option<String>,
    /// The entries whose content is shown, by absolute index (the position in the conversation plus the ones that
    /// were dropped), so that a fold survives the trimming of the oldest entries.
    unfolded: BTreeSet<usize>,
    /// The tool calls whose whole text is shown instead of its first lines, by absolute index.
    shown_all: BTreeSet<usize>,
    /// How many conversations this session has had: a new chat is the next one, and nothing of the old one is used
    /// again, since the indices of its entries start over.
    generation: u64,
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            dropped: 0,
            held: 0,
            state: AgentState::Stopped,
            agent_name: String::new(),
            login: None,
            settings: Vec::new(),
            lost: false,
            did_not_stop: false,
            stderr_tail: None,
            unfolded: BTreeSet::new(),
            shown_all: BTreeSet::new(),
            generation: 0,
        }
    }
}

impl Conversation {
    /// Starts over: no entries, nothing dropped, nothing unfolded. The state stays.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.dropped = 0;
        self.held = 0;
        self.login = None;
        self.lost = false;
        self.did_not_stop = false;
        self.stderr_tail = None;
        self.unfolded.clear();
        self.shown_all.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    /// Which conversation this is: a new chat is the next one. The panel keeps what it decoded per entry by it, so
    /// that a picture of the conversation before is not drawn for one of this one.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the entry at this absolute index shows what it holds.
    pub fn is_unfolded(&self, index: usize) -> bool {
        self.unfolded.contains(&index)
    }

    /// Folds the entry at this absolute index away, or unfolds it.
    pub fn toggle_unfolded(&mut self, index: usize) {
        if !self.unfolded.remove(&index) {
            self.unfolded.insert(index);
        }
    }

    /// Whether the whole text of the tool call at this absolute index is shown, past its first lines.
    pub fn is_shown_all(&self, index: usize) -> bool {
        self.shown_all.contains(&index)
    }

    /// Shows the whole text of the tool call at this absolute index.
    pub fn show_all(&mut self, index: usize) {
        self.shown_all.insert(index);
    }

    /// The conversation so far, in the words the agent the chat switches to gets it: first the line that says what
    /// it is, then the user's messages, the agents' answers and the map edits, oldest first, at most
    /// [`MAX_CARRIED`] characters (spec 5.9). Empty when there is nothing to carry.
    pub fn transcript(&self, agent: &str) -> String {
        /// What the answers are labelled with when the agent never said who it is.
        const UNNAMED: &str = "The agent";
        let name = agent.trim();
        let head = if name.is_empty() {
            "Earlier in this conversation the user talked to another agent. What was said, oldest first:"
                .to_string()
        } else {
            format!(
                "Earlier in this conversation the user talked to another agent, {name}. What was said, oldest \
                 first:"
            )
        };
        let who = if name.is_empty() { UNNAMED } else { name };
        let mut lines: Vec<String> = Vec::new();
        for entry in &self.entries {
            match entry {
                Entry::User { text, .. } => lines.push(format!("User: {text}")),
                Entry::Agent { name, text, .. } => {
                    let name = if name.trim().is_empty() {
                        who
                    } else {
                        name.trim()
                    };
                    lines.push(format!("{name}: {text}"));
                }
                Entry::MapEdit { label, .. } => lines.push(format!("Editor: {label}")),
                _ => {}
            }
        }
        let Some(newest) = lines.last() else {
            return String::new();
        };
        // the room the lines have, with the head and the line that says a part was left out
        let room =
            MAX_CARRIED.saturating_sub(head.chars().count() + 1 + LEFT_OUT.chars().count() + 1);
        let mut kept: Vec<&str> = Vec::new();
        let mut used = 0;
        for line in lines.iter().rev() {
            let cost = line.chars().count() + usize::from(!kept.is_empty());
            if used + cost > room {
                break;
            }
            used += cost;
            kept.push(line);
        }
        kept.reverse();
        let mut text = head;
        if kept.len() < lines.len() {
            text.push('\n');
            text.push_str(LEFT_OUT);
        }
        if kept.is_empty() {
            // a single line longer than all the room there is: its end is what fits
            let long = newest.chars().count();
            text.push('\n');
            text.extend(newest.chars().skip(long.saturating_sub(room)));
        }
        for line in kept {
            text.push('\n');
            text.push_str(line);
        }
        text
    }

    /// The agent's plan of the running turn, when it sent one: the newest plan after the last message of the user,
    /// with the absolute index of its entry (the fold of the plan is kept by it).
    pub fn plan(&self) -> Option<(usize, &[PlanStep])> {
        self.entries
            .iter()
            .enumerate()
            .rev()
            .take_while(|(_, entry)| !matches!(entry, Entry::User { .. }))
            .find_map(|(position, entry)| match entry {
                Entry::Plan(steps) => Some((self.dropped + position, steps.as_slice())),
                _ => None,
            })
    }

    /// About how many bytes the entries hold; at most [`MAX_BYTES`] unless the newest entry alone is larger.
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.held
    }

    /// Whether the agent lost the editor since the conversation started: the words of the entry say that only a
    /// new chat gives it the editor again.
    #[cfg(test)]
    pub fn lost(&self) -> bool {
        self.lost
    }

    /// Adds a line. [`Entry::Lost`] is said once: a second one while [`Conversation::lost`] holds is dropped.
    pub fn push(&mut self, entry: Entry) {
        if matches!(entry, Entry::Lost) {
            if self.lost {
                return;
            }
            self.lost = true;
        }
        self.held = self.held.saturating_add(size(&entry));
        self.entries.push_back(entry);
        self.trim();
    }

    /// Drops the oldest entries while there are too many or they hold too much.
    fn trim(&mut self) {
        while self.entries.len() > MAX_ENTRIES || (self.held > MAX_BYTES && self.entries.len() > 1)
        {
            if let Some(old) = self.entries.pop_front() {
                self.held = self.held.saturating_sub(size(&old));
            }
            self.dropped += 1;
        }
    }

    /// Answers the questions that are still open with "Cancelled": the turn is over or the agent is gone, so
    /// nothing waits for the user any more.
    pub fn cancelled(&mut self) {
        for entry in &mut self.entries {
            if let Entry::Question(_, answered @ None) = entry {
                *answered = Some("Cancelled".to_string());
            }
        }
    }

    /// Writes down what the user answered to the question `request`.
    pub fn answered(&mut self, request: u64, answer: &str) {
        for entry in self.entries.iter_mut().rev() {
            if let Entry::Question(view, answered @ None) = entry
                && view.request == request
            {
                *answered = Some(answer.to_string());
                return;
            }
        }
    }

    /// Takes in an event of the session.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::State(state) => {
                self.state = state;
                if state != AgentState::Working {
                    // the turn is over, so whatever kept it going no longer does
                    self.did_not_stop = false;
                }
                if state == AgentState::Ready {
                    self.login = None;
                }
                if state == AgentState::Stopped {
                    // the settings were the session's: a stopped agent has none to offer until it starts again
                    self.settings.clear();
                }
            }
            Event::Started { name, .. } => self.agent_name = name,
            Event::Note(text) => {
                // the one note Naves writes while a turn runs says that the agent did not stop when it was asked
                self.did_not_stop = text == crate::agent::client::NOT_STOPPED_NOTE;
                self.push(Entry::Note(text));
            }
            Event::Error(text) => self.push(Entry::Note(text)),
            Event::Text { message, text } => match self.entries.back_mut() {
                // the same message of the same agent: another agent counts its messages from 1 again
                Some(Entry::Agent {
                    message: last,
                    name,
                    text: have,
                }) if *last == message && *name == self.agent_name => {
                    self.held = self.held.saturating_add(text.len());
                    have.push_str(&text);
                    self.trim();
                }
                _ => {
                    let name = self.agent_name.clone();
                    self.push(Entry::Agent {
                        message,
                        name,
                        text,
                    });
                }
            },
            Event::Thought { message, text } => match self.entries.back_mut() {
                Some(Entry::Thought {
                    message: last,
                    text: have,
                }) if *last == message => {
                    self.held = self.held.saturating_add(text.len());
                    have.push_str(&text);
                    self.trim();
                }
                _ => self.push(Entry::Thought { message, text }),
            },
            Event::ToolCall(call) => self.tool(call),
            Event::Plan(steps) => self.set_plan(steps),
            Event::Question(question) => self.push(Entry::Question(question, None)),
            Event::AuthNeeded(methods) => {
                self.login = Some(methods);
                self.push(Entry::Note(
                    "The agent needs you to log in first.".to_string(),
                ));
            }
            Event::TurnEnded { .. } => {
                // the session answers the questions that are still open when the turn ends
                self.cancelled();
            }
            Event::Exited { stderr_tail } => {
                // the reason, if there was one, came with an `Error`; what the agent printed last is kept for the
                // stopped state of the panel, which shows it in a monospace font
                self.stderr_tail = Some(stderr_tail);
            }
            Event::Settings(list) => self.settings = list,
            Event::SettingRefused(why) => {
                let who = if self.agent_name.is_empty() {
                    "The agent"
                } else {
                    self.agent_name.as_str()
                };
                self.push(Entry::Note(format!(
                    "{who} did not take this setting: {why}"
                )));
            }
        }
    }

    /// A new tool call, or the update of one that is there: the content stays unless the update brings new.
    fn tool(&mut self, call: ToolCallView) {
        let existing = self.entries.iter_mut().rev().find_map(|e| match e {
            Entry::Tool(view) if view.id == call.id => Some(view),
            _ => None,
        });
        match existing {
            Some(view) => {
                let before = size_tool(view);
                let content = std::mem::take(&mut view.content);
                *view = call;
                if view.content.is_empty() {
                    view.content = content;
                }
                let after = size_tool(view);
                self.held = self.held.saturating_sub(before).saturating_add(after);
                self.trim();
            }
            None => self.push(Entry::Tool(call)),
        }
    }

    /// The agent's plan replaces its earlier plan of the same turn.
    fn set_plan(&mut self, steps: Vec<PlanStep>) {
        let current = self
            .entries
            .iter_mut()
            .rev()
            .take_while(|e| !matches!(e, Entry::User { .. }))
            .find_map(|e| match e {
                Entry::Plan(old) => Some(old),
                _ => None,
            });
        match current {
            Some(old) => {
                let before = size_plan(old);
                *old = steps;
                let after = size_plan(old);
                self.held = self.held.saturating_sub(before).saturating_add(after);
                self.trim();
            }
            None => self.push(Entry::Plan(steps)),
        }
    }
}

/// About how many bytes an entry holds.
fn size(entry: &Entry) -> usize {
    /// What every entry costs, whatever it holds.
    const BASE: usize = 64;
    BASE + match entry {
        Entry::User {
            text,
            context,
            earlier,
        } => text.len() + context.len() + earlier.len(),
        Entry::Agent { text, .. } | Entry::Thought { text, .. } | Entry::Note(text) => text.len(),
        Entry::MapEdit { label, .. } => label.len(),
        Entry::Tool(call) => size_tool(call),
        Entry::Lost => 0,
        Entry::Plan(steps) => size_plan(steps),
        Entry::Question(question, answer) => {
            question.title.len()
                + question
                    .options
                    .iter()
                    .map(|o| o.id.len() + o.name.len() + o.kind.len())
                    .sum::<usize>()
                + answer.as_ref().map_or(0, String::len)
        }
    }
}

fn size_tool(call: &ToolCallView) -> usize {
    call.id.len()
        + call.title.len()
        + call.kind.len()
        + call.status.len()
        + call
            .content
            .iter()
            .map(|part| match part {
                ToolContentView::Text(text) => text.len(),
                ToolContentView::Image { mime, bytes } => mime.len() + bytes.len(),
                ToolContentView::Diff { path, old, new, .. } => {
                    path.len() + old.as_ref().map_or(0, String::len) + new.len()
                }
            })
            .sum::<usize>()
}

fn size_plan(steps: &[PlanStep]) -> usize {
    steps.iter().map(|s| s.text.len() + s.status.len()).sum()
}
