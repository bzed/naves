// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the GUI sends to the agent session and what the session reports back. The views hold owned strings
//! only, no SDK types, so that the GUI does not depend on the protocol crate.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the GUI uses the commands and events in a following task"
    )
)]

/// What the GUI asks the session to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    /// Send a prompt; `context` is what the editor adds (selection, view).
    Prompt { text: String, context: String },
    /// Answer a question of the agent; `None` declines.
    Answer {
        request: u64,
        option: Option<String>,
    },
    /// Cancel the running turn.
    Cancel,
    /// Log in with one of the methods of [`Event::AuthNeeded`]; the conversation is opened afterwards.
    Authenticate { method: String },
    /// Start a new conversation in the same agent.
    NewChat,
    /// End the agent.
    Stop,
}

/// Where the session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentState {
    /// The agent is starting and has not answered yet.
    Starting,
    /// A conversation is open and waits for a prompt.
    Ready,
    /// A turn is running.
    Working,
    /// The agent is being ended.
    Stopping,
    /// The agent is gone.
    Stopped,
}

/// A tool call the agent made, new or changed. `title`, `kind` and `status` are the merged state of the call;
/// `content` is what the last message brought (empty when it brought none, so the conversation keeps what it has).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolCallView {
    /// The agent's id for the call.
    pub id: String,
    /// What it shows as a title.
    pub title: String,
    /// `read`, `edit`, `delete`, `move`, `search`, `execute`, `think`, `fetch`, `switch_mode` or `other`.
    pub kind: String,
    /// `pending`, `in_progress`, `completed` or `failed`.
    pub status: String,
    /// The output: text is cut to 1 MiB per message.
    pub content: Vec<ToolContentView>,
}

/// One piece of a tool call's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToolContentView {
    /// Text, or a note from Náves about something that was left out.
    Text(String),
    /// A picture of at most 8 MiB.
    Image { mime: String, bytes: Vec<u8> },
    /// A change to a file.
    Diff {
        path: String,
        old: Option<String>,
        new: String,
        /// Whether the 1 MiB cap of the message cut what is shown.
        cut: bool,
    },
}

/// One step of the agent's plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanStep {
    /// What the step is.
    pub text: String,
    /// `pending`, `in_progress` or `completed`.
    pub status: String,
}

/// An option of a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuestionOption {
    /// The id sent back.
    pub id: String,
    /// The text shown.
    pub name: String,
    /// `allow_once`, `allow_always`, `reject_once` or `reject_always`.
    pub kind: String,
}

/// A question the agent asks, for example a permission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuestionView {
    /// Passed back in `Command::Answer`.
    pub request: u64,
    /// What is asked.
    pub title: String,
    /// What can be answered.
    pub options: Vec<QuestionOption>,
}

/// A way to log in that the agent offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuthMethodView {
    /// The id sent to `authenticate`.
    pub id: String,
    /// The name shown.
    pub name: String,
    /// More text, when the agent gave some.
    pub description: Option<String>,
}

/// What the session reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event {
    /// The state changed.
    State(AgentState),
    /// The agent answered `initialize`.
    Started {
        name: String,
        version: Option<String>,
    },
    /// A line for the conversation from Náves itself.
    Note(String),
    /// Text of the agent's answer.
    Text { message: u64, text: String },
    /// Text of the agent's thoughts.
    Thought { message: u64, text: String },
    /// A tool call, new or changed.
    ToolCall(ToolCallView),
    /// The agent's plan.
    Plan(Vec<PlanStep>),
    /// The agent asks something.
    Question(QuestionView),
    /// The agent wants a login first.
    AuthNeeded(Vec<AuthMethodView>),
    /// The turn is over.
    TurnEnded { stop: String },
    /// Something failed; the text is for people.
    Error(String),
    /// The agent program ended without being asked to.
    Exited { stderr_tail: String },
}

impl Event {
    /// About how many bytes the event holds, for the budget of the events that wait for the GUI.
    pub(crate) fn weight(&self) -> usize {
        /// What every event costs, whatever it holds.
        const BASE: usize = 64;
        let content = match self {
            Self::State(_) | Self::TurnEnded { .. } => 0,
            Self::Started { name, version } => name.len() + version.as_ref().map_or(0, String::len),
            Self::Note(text)
            | Self::Error(text)
            | Self::Text { text, .. }
            | Self::Thought { text, .. }
            | Self::Exited { stderr_tail: text } => text.len(),
            Self::ToolCall(call) => {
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
            Self::Plan(steps) => steps.iter().map(|s| s.text.len() + s.status.len()).sum(),
            Self::Question(question) => {
                question.title.len()
                    + question
                        .options
                        .iter()
                        .map(|o| o.id.len() + o.name.len() + o.kind.len())
                        .sum::<usize>()
            }
            Self::AuthNeeded(methods) => methods
                .iter()
                .map(|m| m.id.len() + m.name.len() + m.description.as_ref().map_or(0, String::len))
                .sum(),
        };
        BASE.saturating_add(content)
    }
}
