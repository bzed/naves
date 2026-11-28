// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the GUI sends to the agent session and what the session reports back. The views hold owned strings
//! only, no SDK types, so that the GUI does not depend on the protocol crate.

#![expect(
    dead_code,
    reason = "the prompt, answer and stream parts are used by the following tasks"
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

/// A tool call the agent made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolCallView {
    /// The agent's id for the call.
    pub id: String,
    /// What it shows as a title.
    pub title: String,
    /// `pending`, `in_progress`, `completed` or `failed`.
    pub status: String,
    /// The output, cut to 1 MiB.
    pub output: String,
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
