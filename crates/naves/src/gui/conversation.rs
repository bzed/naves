// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The conversation with the agent, as data: what the chat window of the editor shows. Only
//! [`Conversation::apply`] turns the session's events into entries.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the chat window of the next phase reads the conversation"
    )
)]

use std::collections::VecDeque;

use crate::agent::events::{
    AgentState, AuthMethodView, Event, PlanStep, QuestionView, ToolCallView,
};

/// How many entries are kept; the oldest are dropped.
pub(crate) const MAX_ENTRIES: usize = 4_000;

/// One line of the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Entry {
    /// What the user wrote, with the context block that went with it.
    User { text: String, context: String },
    /// The agent's answer; `message` is the session's number of the agent message.
    Agent { message: u64, text: String },
    /// The agent's thoughts.
    Thought { message: u64, text: String },
    /// A tool call, kept up to date by its id.
    Tool(ToolCallView),
    /// The agent's plan.
    Plan(Vec<PlanStep>),
    /// A question of the agent and, once there is one, what was answered.
    Question(QuestionView, Option<String>),
    /// A line from Náves itself.
    Note(String),
}

/// The entries, and where the session is.
#[derive(Debug)]
pub(crate) struct Conversation {
    /// The newest entries, at most [`MAX_ENTRIES`].
    pub entries: VecDeque<Entry>,
    /// How many of the oldest entries were dropped.
    pub dropped: usize,
    /// Where the session is.
    pub state: AgentState,
    /// The agent's name, once it said it.
    pub agent_name: String,
    /// The ways to log in, while the agent waits for one.
    pub login: Option<Vec<AuthMethodView>>,
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            dropped: 0,
            state: AgentState::Stopped,
            agent_name: String::new(),
            login: None,
        }
    }
}

impl Conversation {
    /// Starts over: no entries, nothing dropped. The state stays.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.dropped = 0;
        self.login = None;
    }

    /// Adds a line.
    pub fn push(&mut self, entry: Entry) {
        self.entries.push_back(entry);
        while self.entries.len() > MAX_ENTRIES {
            self.entries.pop_front();
            self.dropped += 1;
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
                if state == AgentState::Ready {
                    self.login = None;
                }
            }
            Event::Started { name, .. } => self.agent_name = name,
            Event::Note(text) | Event::Error(text) => self.push(Entry::Note(text)),
            Event::Text { message, text } => match self.entries.back_mut() {
                Some(Entry::Agent {
                    message: last,
                    text: have,
                }) if *last == message => have.push_str(&text),
                _ => self.push(Entry::Agent { message, text }),
            },
            Event::Thought { message, text } => match self.entries.back_mut() {
                Some(Entry::Thought {
                    message: last,
                    text: have,
                }) if *last == message => have.push_str(&text),
                _ => self.push(Entry::Thought { message, text }),
            },
            Event::ToolCall(call) => self.tool(call),
            Event::Plan(steps) => self.plan(steps),
            Event::Question(question) => self.push(Entry::Question(question, None)),
            Event::AuthNeeded(methods) => {
                self.login = Some(methods);
                self.push(Entry::Note(
                    "The agent needs you to log in first.".to_string(),
                ));
            }
            Event::TurnEnded { .. } => {
                // the session answers the questions that are still open when the turn ends
                for entry in &mut self.entries {
                    if let Entry::Question(_, answered @ None) = entry {
                        *answered = Some("Cancelled".to_string());
                    }
                }
            }
            Event::Exited { .. } => {
                // the reason came with an `Error`; the agent's standard error is not shown
                self.push(Entry::Note("The agent ended.".to_string()));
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
                let content = std::mem::take(&mut view.content);
                *view = call;
                if view.content.is_empty() {
                    view.content = content;
                }
            }
            None => self.push(Entry::Tool(call)),
        }
    }

    /// The agent's plan replaces its earlier plan of the same turn.
    fn plan(&mut self, steps: Vec<PlanStep>) {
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
            Some(old) => *old = steps,
            None => self.push(Entry::Plan(steps)),
        }
    }
}
