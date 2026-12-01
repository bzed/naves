// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ACP client: starts an agent as a child process in the project folder, speaks ACP version 1 to it over its
//! standard input and output, opens a conversation that can reach the editor's MCP server, and ends the agent.
//!
//! The session runs as one task on the agent runtime. The GUI talks to it through [`AgentClient`]: commands go in
//! through an unbounded channel (they are small), events come out through [`AgentClient::try_event`] and every
//! event calls the `wake` function given at the start, so that the GUI repaints.
//!
//! The agent is untrusted: lines are capped by the transport, and everything it says is parsed by the SDK.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema as v1;
use agent_client_protocol::{Client, ConnectTo, ConnectionTermination};
use base64::Engine as _;
use naves_core::prefs::AgentCommand;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command as Process};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use super::events::{
    AgentState, AuthMethodView, Chosen, Command, Event, PlanStep, QuestionOption, QuestionView,
    SettingChoice, SettingKind, SettingValue, SettingView, ToolCallView, ToolContentView,
};
use super::transport;

/// How long `initialize` may take.
const INITIALIZE_DEADLINE: Duration = Duration::from_secs(30);
/// How long a probe (the Test button) may take in all: `initialize` and the end of the agent.
const PROBE_DEADLINE: Duration = Duration::from_secs(33);
/// How long `session/new` may take.
const SESSION_DEADLINE: Duration = Duration::from_secs(30);
/// How long `authenticate` may take; the user may have to use a browser.
const AUTH_DEADLINE: Duration = Duration::from_secs(120);
/// How long a light request may take: a change of a setting (spec 5.9).
const LIGHT_DEADLINE: Duration = Duration::from_secs(10);
/// How long the agent has to end a turn after `session/cancel` before a restart is offered.
const CANCEL_GRACE: Duration = Duration::from_secs(5);
/// How long a question answered at the end of a session may take to reach the agent.
const ANSWER_GRACE: Duration = Duration::from_secs(1);
/// How much text of one message is kept.
const MAX_TEXT: usize = 1024 * 1024;
/// The largest picture that is kept, after decoding.
const MAX_IMAGE: usize = 8 * 1024 * 1024;
/// How long a short text of the agent (an error, a name, a title) may be, in bytes.
const MAX_SHORT: usize = 1024;
/// How many parts a list of the agent (tool output, plan steps, options, login methods) may have.
const MAX_ITEMS: usize = 100;
/// How many settings one session may have (spec 5.9).
const MAX_OPTIONS: usize = 16;
/// How many choices one setting may list (spec 5.9).
const MAX_CHOICES: usize = 128;
/// How many messages and tool calls of one turn are tracked.
const MAX_TRACKED: usize = 1000;
/// How many questions may be open at once; the agent's others are answered as cancelled.
const MAX_QUESTIONS: usize = 16;
/// What ends a text that was cut.
const CUT: &str = "… (cut)";
/// How long the child has after its standard input closed before it is killed.
const KILL_AFTER: Duration = Duration::from_secs(3);
/// How long to wait for the end of the child's standard error once the child is gone.
const STDERR_GRACE: Duration = Duration::from_secs(2);
/// How much of the child's standard error is kept.
const STDERR_KEEP: usize = 64 * 1024;

/// The note when the agent is started while editor access is switched off.
pub const NO_EDITOR_NOTE: &str =
    "The agent cannot see the map: Settings → Agent → Let agents use the editor is off.";
/// The note when editor access is on but the editor's connection did not start.
pub const EDITOR_FAILED_NOTE: &str =
    "The agent cannot see the map: the editor's connection did not start. See Settings → Agent.";
/// The note for a prompt that a cancel dropped while the session was still starting.
const NOT_SENT_NOTE: &str = "Not sent: you stopped it before the agent was ready.";
/// The note when the agent kept its turn after it was asked to cancel it: the chat offers to start it again.
pub const NOT_STOPPED_NOTE: &str = "The agent did not stop. Start it again?";

/// How an MCP client starts the bridge to this editor.
#[derive(Clone, PartialEq, Eq)]
pub struct McpEntry {
    /// The program: this executable.
    pub command: PathBuf,
    /// Its arguments; they name the editor, so they are never logged.
    pub args: Vec<String>,
    /// Its environment; holds the token, so it is never logged.
    pub env: Vec<(String, String)>,
    /// The guide of the editor's host (spec 5.9): what the agent is told about the project, its data and its
    /// tools. Long, and no secret, so it is neither cut nor hidden, but it is never logged.
    pub guide: String,
}

impl McpEntry {
    /// What must never reach a log: the values of the environment and the arguments that follow `--attach`
    /// (the endpoint).
    fn secrets(&self) -> Vec<String> {
        let endpoint = self
            .args
            .iter()
            .skip_while(|a| *a != "--attach")
            .skip(1)
            .cloned();
        self.env
            .iter()
            .map(|(_, v)| v.clone())
            .chain(endpoint)
            .collect()
    }
}

impl std::fmt::Debug for McpEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // the arguments and the values of the environment name or open the editor: not shown
        f.debug_struct("McpEntry")
            .field("command", &self.command)
            .field("args", &format_args!("<{} hidden>", self.args.len()))
            .field(
                "env",
                &self.env.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("guide", &format_args!("<{} bytes>", self.guide.len()))
            .finish()
    }
}

/// How many bytes of events may wait for the GUI. The GUI does not read while its window is hidden or a frame is
/// long; an agent that floods it is then held back (the handlers wait, so the SDK stops reading its output) instead
/// of filling memory. The limit is soft by one message: the one that crossed it is still queued.
const QUEUE_CAP: usize = 16 * 1024 * 1024;

/// What is queued for the GUI, shared by the session and the client.
#[derive(Default)]
struct Queue {
    /// The weight of the events that were sent and not yet taken.
    queued: AtomicUsize,
    /// Set when the client was dropped: nobody reads any more, so nobody waits.
    closed: AtomicBool,
    /// Wakes the handlers that wait for room.
    room: tokio::sync::Notify,
}

/// Sends events to the GUI and wakes it.
#[derive(Clone)]
struct Emitter {
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    budget: Arc<Queue>,
}

impl Emitter {
    fn emit(&self, event: Event) {
        let weight = event.weight();
        self.budget.queued.fetch_add(weight, Ordering::SeqCst);
        // a GUI that dropped its client no longer listens; the session ends with its commands
        if self.events.send(event).is_ok() {
            (self.wake)();
        } else {
            self.budget.queued.fetch_sub(weight, Ordering::SeqCst);
        }
    }

    fn state(&self, state: AgentState) {
        self.emit(Event::State(state));
    }

    /// Waits until the GUI has taken enough events for more to be queued. The handlers of what the agent sends
    /// call it first: while it waits, the SDK does not read the agent's output, and the agent's pipe fills.
    async fn room(&self) {
        loop {
            let notified = self.budget.room.notified();
            tokio::pin!(notified);
            // registered before the check, so that a wake between the check and the wait is not lost
            notified.as_mut().enable();
            if self.budget.closed.load(Ordering::SeqCst)
                || self.budget.queued.load(Ordering::SeqCst) <= QUEUE_CAP
            {
                return;
            }
            notified.await;
        }
    }
}

/// What the session knows about its start.
struct Session {
    emit: Emitter,
    project: PathBuf,
    mcp: Option<McpEntry>,
    /// The agent program, for the texts that name it.
    program: String,
    /// What the conversation says when there is no editor entry for the agent.
    no_editor_note: &'static str,
    /// The values the user chose for the agent's settings in an earlier session (spec 5.9), by option id.
    chosen: Vec<(String, Chosen)>,
    /// Only `initialize`: the session ends after the agent said who it is, without opening a conversation (the
    /// Test button of Settings → Agent).
    probe: bool,
}

impl Session {
    /// The guide this session's agent is told (spec 5.9), when there is one: without the editor's entry the agent
    /// has no tools, so the guide has nothing to explain.
    fn guide(&self) -> Option<&str> {
        self.mcp
            .as_ref()
            .map(|entry| entry.guide.as_str())
            .filter(|guide| !guide.is_empty())
    }
}

/// How the guide reaches the agent (spec 5.9). An agent that advertises `sessionCapabilities.systemPrompt` gets it
/// with `session/new`; the others get it in front of the first prompt of each conversation, because the protocol
/// forbids sending it to them.
struct Guide {
    /// Whether the agent takes it as its system prompt.
    as_system_prompt: bool,
    /// Whether the conversation that is open still owes it to its first prompt.
    owed: bool,
}

impl Guide {
    /// What the agent's answer to `initialize` says about it.
    fn new(init: &v1::InitializeResponse) -> Self {
        Self {
            as_system_prompt: init
                .agent_capabilities
                .session_capabilities
                .system_prompt
                .is_some(),
            owed: false,
        }
    }
}

/// How the session ended.
#[derive(Debug)]
enum End {
    /// The GUI asked for it.
    Asked,
    /// The agent's side of the connection is gone; the text says why when the SDK knows.
    Lost(Option<String>),
    /// The session could not be set up; the error was reported already.
    Failed,
}

/// The ways to start differ in tests only.
struct Options {
    /// How long the child has after its standard input closed.
    kill_after: Duration,
    /// Ends the session right after `initialize`: no conversation is opened.
    probe: bool,
    /// Receives how the child ended, once it is gone and before `Stopped`.
    #[cfg(test)]
    child_end: Option<tokio::sync::oneshot::Sender<ChildEnd>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            kill_after: KILL_AFTER,
            probe: false,
            #[cfg(test)]
            child_end: None,
        }
    }
}

/// How a child ended, for the tests.
#[cfg(test)]
struct ChildEnd {
    status: Option<std::process::ExitStatus>,
    stderr_tail: String,
}

/// A running agent session. Dropping it ends the agent in a task of its own; [`AgentClient::stop`] hands the wait
/// to the GUI instead.
pub struct AgentClient {
    commands: UnboundedSender<Command>,
    events: Receiver<Event>,
    budget: Arc<Queue>,
    /// How the session ends: its process group, and the end of the session task.
    ending: Option<Ending>,
}

/// How a session ends, as `Drop` and [`Stopping`] see it: the leader of the process group, and a channel that
/// closes when the session task is over (the child is reaped by then).
struct Ending {
    /// The leader of the group that [`super::process::kill_group`] ends; `None` for a session without a child
    /// process (an in-process agent in the tests).
    leader: Option<u32>,
    over: Receiver<()>,
}

/// An agent that was told to stop and is still leaving: the session task closes its standard input, waits
/// [`KILL_AFTER`] and then kills its whole group. The editor holds it and drops it once [`Stopping::is_over`] says
/// the session is over, so that stopping never holds up a frame.
pub struct Stopping {
    ending: Option<Ending>,
}

impl Stopping {
    /// Whether the session task is over; the agent is gone then. Does not wait.
    pub fn is_over(&mut self) -> bool {
        self.ending.as_mut().is_none_or(|ending| {
            // the sender lives in the session task, so its end is the end of the session
            !matches!(ending.over.try_recv(), Err(mpsc::TryRecvError::Empty))
        })
    }

    /// Drops the agents of `list` whose session is over and keeps those still leaving; does not wait.
    pub fn prune(list: &mut Vec<Self>) {
        list.retain_mut(|stopping| !stopping.is_over());
    }

    /// Ends the agent now, for the editor's exit: the runtime goes away right after, which would cut the grace
    /// short. Waits at most [`DROP_WAIT`] for the agent to leave after its standard input closed, then kills it
    /// together with everything it started.
    pub fn finish_now(self) {
        let Some(ending) = self.ending else { return };
        let Some(leader) = ending.leader else { return };
        if matches!(
            ending.over.recv_timeout(DROP_WAIT),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            super::process::kill_group(leader);
        }
    }
}

/// How long dropping a client waits for the agent to leave after its standard input closed. The editor closes the
/// runtime right after, so an agent that is still there after this is killed with its group.
const DROP_WAIT: Duration = Duration::from_millis(500);

impl AgentClient {
    /// Starts `agent` in `project` and opens a conversation. The program is looked up and spawned here; the
    /// protocol runs in a task on `rt`, so this does not wait for the agent. `mcp` is the editor's entry for
    /// `session/new`; without one the conversation says `no_editor_note`. `chosen` is what the user last picked
    /// for the agent's settings: it is sent once a conversation is open (spec 5.9). `wake` is called after every
    /// event.
    ///
    /// # Errors
    ///
    /// The program was not found or could not be started.
    pub fn start(
        rt: &Handle,
        agent: &AgentCommand,
        project: &Path,
        mcp: Option<McpEntry>,
        no_editor_note: &'static str,
        chosen: Vec<(String, Chosen)>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        Self::start_with(
            rt,
            agent,
            project,
            mcp,
            no_editor_note,
            chosen,
            wake,
            Options::default(),
        )
    }

    /// Starts `agent` in `dir`, asks it who it is (`initialize`, at most [`INITIALIZE_DEADLINE`]) and ends it again;
    /// no conversation is opened. For **Test** in Settings → Agent. Runs on the agent runtime, so that the button
    /// never holds up a frame.
    ///
    /// # Errors
    ///
    /// Why the agent did not answer: its program was not found or could not be started, it answered with an error,
    /// or it ended before it said who it is.
    pub async fn probe(
        rt: &Handle,
        agent: &AgentCommand,
        dir: &Path,
    ) -> Result<(String, Option<String>), String> {
        let notify = Arc::new(tokio::sync::Notify::new());
        let wake = {
            let notify = Arc::clone(&notify);
            move || notify.notify_one()
        };
        let mut client = Self::start_with(
            rt,
            agent,
            dir,
            None,
            NO_EDITOR_NOTE,
            Vec::new(),
            wake,
            Options {
                probe: true,
                ..Options::default()
            },
        )?;
        let answer = client.await_answer(&notify).await;
        // standard input closed, a short wait, then the group: off the runtime's workers, since the wait blocks
        let stopping = client.stop();
        if let Err(error) = tokio::task::spawn_blocking(move || stopping.finish_now()).await {
            tracing::warn!(%error, "ending the probed agent failed");
        }
        answer
    }

    /// Waits for what the agent says about itself, whatever else the session reports meanwhile.
    async fn await_answer(
        &mut self,
        notify: &tokio::sync::Notify,
    ) -> Result<(String, Option<String>), String> {
        let end = tokio::time::Instant::now() + PROBE_DEADLINE;
        // what the session says itself when `initialize` is not answered; a session that says nothing at all is
        // given up on after the same time
        let too_slow = || {
            format!(
                "The agent did not answer within {} seconds.",
                INITIALIZE_DEADLINE.as_secs()
            )
        };
        let mut end_text = None;
        loop {
            while let Some(event) = self.try_event() {
                match event {
                    Event::Started { name, version } => return Ok((name, version)),
                    Event::Error(reason) => return Err(reason),
                    Event::Exited { stderr_tail } => {
                        end_text = Some(stderr_tail);
                    }
                    Event::State(AgentState::Stopped) => {
                        return Err(ended_before_answer(end_text.as_deref().unwrap_or_default()));
                    }
                    _ => {}
                }
            }
            let left = end.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() || tokio::time::timeout(left, notify.notified()).await.is_err() {
                return Err(too_slow());
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per thing a start needs, plus the options of the tests"
    )]
    fn start_with(
        rt: &Handle,
        agent: &AgentCommand,
        project: &Path,
        mcp: Option<McpEntry>,
        no_editor_note: &'static str,
        chosen: Vec<(String, Chosen)>,
        wake: impl Fn() + Send + Sync + 'static,
        options: Options,
    ) -> Result<Self, String> {
        let program = &agent.command;
        let missing = || {
            format!(
                "Cannot start {}: the program was not found. Set its path in Settings → Agent.",
                program.display()
            )
        };
        let cwd = std::env::current_dir().unwrap_or_default();
        let found =
            which::which_in(program, std::env::var_os("PATH"), cwd).map_err(|_| missing())?;
        let _guard = rt.enter();
        let mut process = Process::new(found);
        process
            .args(&agent.args)
            .current_dir(project)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // its own process group, so that the end can take what the agent started with it
        super::process::lead_group(process.as_std_mut());
        let mut child = process.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                missing()
            } else {
                format!("Cannot start {}: {e}", program.display())
            }
        })?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(format!("Cannot start {}: no pipes", program.display()));
        };
        let program = program.file_name().map_or_else(
            || program.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let secrets = mcp.as_ref().map(McpEntry::secrets).unwrap_or_default();
        let (mut client, session, commands) = Self::channels(
            wake,
            project,
            mcp,
            no_editor_note,
            chosen,
            program,
            options.probe,
        );
        let tail = Arc::new(Mutex::new(Vec::new()));
        let reader = rt.spawn(read_stderr(stderr, Arc::clone(&tail), secrets));
        let (over_tx, over) = mpsc::channel::<()>();
        client.ending = Some(Ending {
            leader: child.id(),
            over,
        });
        rt.spawn(async move {
            // closes when the task ends, after the child is reaped
            let _over = over_tx;
            let end = run_session(transport::lines(stdout, stdin), &session, commands).await;
            finish_child(child, end, reader, tail, &session.emit, options).await;
        });
        Ok(client)
    }

    /// The channels of a client and the parts the session task needs.
    fn channels(
        wake: impl Fn() + Send + Sync + 'static,
        project: &Path,
        mcp: Option<McpEntry>,
        no_editor_note: &'static str,
        chosen: Vec<(String, Chosen)>,
        program: String,
        probe: bool,
    ) -> (Self, Session, UnboundedReceiver<Command>) {
        let (event_tx, event_rx) = mpsc::channel();
        let (command_tx, command_rx) = unbounded_channel();
        let budget = Arc::new(Queue::default());
        let emit = Emitter {
            events: event_tx,
            wake: Arc::new(wake),
            budget: Arc::clone(&budget),
        };
        let session = Session {
            emit,
            project: project.to_path_buf(),
            mcp,
            program,
            no_editor_note,
            chosen,
            probe,
        };
        (
            Self {
                commands: command_tx,
                events: event_rx,
                budget,
                ending: None,
            },
            session,
            command_rx,
        )
    }

    /// Like [`AgentClient::start`], over an in-memory stream instead of a child process.
    #[cfg(test)]
    pub fn start_in_process(
        rt: &Handle,
        io: (
            impl AsyncRead + Send + Unpin + 'static,
            impl tokio::io::AsyncWrite + Send + Unpin + 'static,
        ),
        project: &Path,
        mcp: Option<McpEntry>,
        no_editor_note: &'static str,
        chosen: Vec<(String, Chosen)>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (mut client, session, commands) = Self::channels(
            wake,
            project,
            mcp,
            no_editor_note,
            chosen,
            "fake".to_owned(),
            false,
        );
        let (over_tx, over) = mpsc::channel::<()>();
        client.ending = Some(Ending { leader: None, over });
        rt.spawn(async move {
            // closes when the task ends
            let _over = over_tx;
            let end = run_session(transport::lines(io.0, io.1), &session, commands).await;
            report_end(&end, &session.emit, None);
        });
        client
    }

    /// Sends a command to the session. A session that ended ignores it.
    pub fn send(&self, command: Command) {
        // a closed channel means the session is over; there is nobody to tell
        let _ = self.commands.send(command);
    }

    /// The next event, when there is one.
    pub fn try_event(&mut self) -> Option<Event> {
        let event = self.events.try_recv().ok()?;
        self.budget
            .queued
            .fetch_sub(event.weight(), Ordering::SeqCst);
        self.budget.room.notify_waiters();
        Some(event)
    }

    /// Ends the agent without waiting for it, for Stop in the chat: the session task closes its standard input,
    /// waits [`KILL_AFTER`] and then kills the agent's whole group. The returned [`Stopping`] says when that is
    /// over, so that the GUI can check each frame instead of standing still.
    pub fn stop(mut self) -> Stopping {
        self.ask_to_end();
        Stopping {
            ending: self.ending.take(),
        }
    }

    /// Tells the session to end and closes the queue: a closed channel means the session ended already.
    fn ask_to_end(&self) {
        // the end (standard input closed, 3 s, kill) runs in the session's own task
        let _ = self.commands.send(Command::Stop);
        // nobody reads any more: a handler that waits for room must not
        self.budget.closed.store(true, Ordering::SeqCst);
        self.budget.room.notify_waiters();
    }
}

impl Drop for AgentClient {
    fn drop(&mut self) {
        self.ask_to_end();
        // The editor closes the runtime right after this, which would cut the 3 s short and leave the agent
        // behind. So wait a little for it to leave, and kill its whole group when it does not.
        Stopping {
            ending: self.ending.take(),
        }
        .finish_now();
    }
}

/// Takes the secrets of the MCP entry out of the agent's standard error: an agent that prints its MCP settings
/// would otherwise put the token and the endpoint into the log and the kept tail. It works on the assembled
/// stream, not on the raw chunks: the end of a chunk that could be the start of a secret is held back until the
/// next chunk says whether it was.
struct Redactor {
    secrets: Vec<Vec<u8>>,
    held: Vec<u8>,
}

/// What replaces a secret.
const REDACTED: &str = "…";
/// Secrets shorter than this are not worth hiding, and would damage ordinary text.
const MIN_SECRET: usize = 4;

impl Redactor {
    fn new(secrets: &[String]) -> Self {
        let mut forms: Vec<String> = Vec::new();
        for secret in secrets.iter().filter(|secret| secret.len() >= MIN_SECRET) {
            // an agent that prints the settings it was given logs them as JSON, which escapes the backslashes
            // and the quotes of a Windows pipe name: that form must be hidden as well
            if let Some(escaped) = json_escaped(secret)
                && escaped.len() >= MIN_SECRET
                && escaped != *secret
            {
                forms.push(escaped);
            }
            forms.push(secret.clone());
        }
        // the longer form first: replacing the plain one could otherwise cut an escaped one in two
        forms.sort_by_key(|form| std::cmp::Reverse(form.len()));
        Self {
            secrets: forms.into_iter().map(String::into_bytes).collect(),
            held: Vec::new(),
        }
    }

    /// Takes in a chunk; returns what is safe to show now.
    fn feed(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.held.extend_from_slice(chunk);
        let held = std::mem::take(&mut self.held);
        let mut text = self.replace(held);
        // the end may be the start of a secret that the next chunk completes
        let keep = (1..=text.len())
            .rev()
            .find(|&k| {
                text.get(text.len() - k..).is_some_and(|end| {
                    self.secrets
                        .iter()
                        .any(|secret| secret.len() > k && secret.starts_with(end))
                })
            })
            .unwrap_or(0);
        self.held = text.split_off(text.len() - keep);
        text
    }

    /// The end of the stream: nothing more completes what is held.
    fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.held)
    }

    fn replace(&self, mut text: Vec<u8>) -> Vec<u8> {
        for secret in &self.secrets {
            let mut out = Vec::with_capacity(text.len());
            let mut rest = text.as_slice();
            while let Some(at) = rest
                .windows(secret.len())
                .position(|w| w == secret.as_slice())
            {
                out.extend_from_slice(rest.get(..at).unwrap_or_default());
                out.extend_from_slice(REDACTED.as_bytes());
                rest = rest.get(at + secret.len()..).unwrap_or_default();
            }
            out.extend_from_slice(rest);
            text = out;
        }
        text
    }
}

/// The form of `secret` that a JSON document shows: the same text, with the backslashes and quotes it may hold
/// escaped. Removing the quotes of `serde_json::to_string` leaves just that.
fn json_escaped(secret: &str) -> Option<String> {
    let json = serde_json::to_string(secret).ok()?;
    let body = json
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))?;
    Some(body.to_owned())
}

/// Keeps the last [`STDERR_KEEP`] bytes.
fn keep_tail(tail: &Mutex<Vec<u8>>, piece: &[u8]) {
    if piece.is_empty() {
        return;
    }
    tracing::debug!(target: "naves::agent::stderr", "{}", String::from_utf8_lossy(piece).trim_end());
    let Ok(mut kept) = tail.lock() else { return };
    kept.extend_from_slice(piece);
    if kept.len() > STDERR_KEEP {
        let excess = kept.len() - STDERR_KEEP;
        kept.drain(..excess);
    }
}

/// Reads the child's standard error into the last [`STDERR_KEEP`] bytes, without the `secrets`. It is logged at
/// `debug` only, also without them.
async fn read_stderr(
    mut stderr: impl AsyncRead + Unpin,
    tail: Arc<Mutex<Vec<u8>>>,
    secrets: Vec<String>,
) {
    let mut redactor = Redactor::new(&secrets);
    let mut buffer = [0u8; 8192];
    while let Ok(n @ 1..) = stderr.read(&mut buffer).await {
        let safe = redactor.feed(buffer.get(..n).unwrap_or_default());
        keep_tail(&tail, &safe);
    }
    keep_tail(&tail, &redactor.finish());
}

/// Waits for the child after its standard input closed, kills it when it stays, and reports the end.
async fn finish_child(
    mut child: Child,
    end: End,
    reader: tokio::task::JoinHandle<()>,
    tail: Arc<Mutex<Vec<u8>>>,
    emit: &Emitter,
    mut options: Options,
) {
    // the transport is dropped with the session, so the child's standard input is closed now
    let status = if let Ok(status) = tokio::time::timeout(options.kill_after, child.wait()).await {
        status.ok()
    } else {
        // the whole group first: the agent may be a wrapper around the program that stays
        if let Some(leader) = child.id() {
            super::process::kill_group(leader);
        }
        // `kill` kills and then waits
        if let Err(error) = child.kill().await {
            tracing::debug!("could not kill the agent: {error}");
        }
        // the status of the child that was just reaped
        child.wait().await.ok()
    };
    // a grandchild may hold the pipe open; the tail is what arrived until the grace ended
    if tokio::time::timeout(STDERR_GRACE, reader).await.is_err() {
        tracing::debug!("the agent's standard error did not end");
    }
    let stderr_tail = tail
        .lock()
        .map(|kept| String::from_utf8_lossy(&kept).into_owned())
        .unwrap_or_default();
    #[cfg(test)]
    if let Some(sender) = options.child_end.take() {
        // the test may have given up waiting
        let _ = sender.send(ChildEnd {
            status,
            stderr_tail: stderr_tail.clone(),
        });
    }
    #[cfg(not(test))]
    let _ = (status, &mut options);
    report_end(&end, emit, Some(stderr_tail));
}

/// Reports how the session ended: the error when there is one, `Exited` for an end nobody asked for, `Stopped`.
fn report_end(end: &End, emit: &Emitter, stderr_tail: Option<String>) {
    match end {
        End::Lost(reason) => {
            if let Some(reason) = reason {
                emit.emit(Event::Error(reason.clone()));
            }
            emit.emit(Event::Exited {
                stderr_tail: stderr_tail.unwrap_or_default(),
            });
        }
        End::Asked | End::Failed => {}
    }
    emit.state(AgentState::Stopped);
}

/// Runs the protocol over `transport` until the GUI stops it or the agent goes away.
async fn run_session(
    transport: impl ConnectTo<Client> + 'static,
    session: &Session,
    commands: UnboundedReceiver<Command>,
) -> End {
    session.emit.state(AgentState::Starting);
    let mut inbox = Inbox::new(commands);
    let shared = Arc::new(Shared::new(session.emit.clone()));
    let for_updates = Arc::clone(&shared);
    let for_questions = Arc::clone(&shared);
    let outcome = Client
        .v1()
        .on_receive_notification(
            async move |notification: v1::SessionNotification, _cx| {
                for_updates.emit.room().await;
                for_updates.update(&notification.session_id, notification.update);
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |request: v1::RequestPermissionRequest, responder, cx| {
                for_questions.emit.room().await;
                for_questions.ask(&request, &cx, move |response| responder.respond(response))
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(transport, async |cx| {
            Ok(drive(&cx, session, &shared, &mut inbox).await)
        })
        .await;
    match outcome {
        Ok(end) => end,
        Err(error) => End::Lost(Some(describe_lost(&error))),
    }
}

type Connection = agent_client_protocol::v1::ConnectionTo<agent_client_protocol::Agent>;

/// The session proper: `initialize`, `session/new`, then the commands.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per command of the session, and the protocol defines seven"
)]
async fn drive(cx: &Connection, session: &Session, shared: &Shared, inbox: &mut Inbox) -> End {
    let emit = &session.emit;
    let request = v1::InitializeRequest::new(ProtocolVersion::V1)
        .client_info(v1::Implementation::new("naves", env!("CARGO_PKG_VERSION")));
    let init = match wait_for(
        cx.send_request(request).block_task(),
        INITIALIZE_DEADLINE,
        inbox,
        emit,
    )
    .await
    {
        Waited::Done(Ok(init)) => init,
        Waited::Done(Err(error)) => return failed_init(cx, emit, &error),
        Waited::TimedOut => {
            return failed_now(
                emit,
                "The agent did not answer within 30 seconds.".to_owned(),
            );
        }
        Waited::Stop => return stopped(emit),
    };
    if init.protocol_version != ProtocolVersion::V1 {
        return failed_now(emit, other_version(&init.protocol_version.to_string()));
    }
    let (name, version) = init.agent_info.as_ref().map_or_else(
        || (String::from("the agent"), None),
        |info| (short(&info.name), Some(short(&info.version))),
    );
    emit.emit(Event::Started { name, version });
    if session.probe {
        // the Test button asked who the agent is: there is no conversation to open, and the probe ends the agent
        return End::Asked;
    }
    let methods: Vec<AuthMethodView> = init
        .auth_methods
        .iter()
        .filter(|method| method.id().to_string().len() <= MAX_SHORT)
        .take(MAX_ITEMS)
        .map(|method| AuthMethodView {
            id: method.id().to_string(),
            name: short(method.name()),
            description: method.description().map(short),
        })
        .collect();
    let mut guide = Guide::new(&init);

    let mut conversation =
        match open_session(cx, session, shared, &methods, inbox, &mut guide).await {
            Ok(id) => id,
            Err(end) => return end,
        };
    loop {
        tokio::select! {
            command = inbox.next() => match command {
                None | Some(Command::Stop) => {
                    settle(shared.cancel_pending()).await;
                    return stopped(emit);
                }
                Some(Command::NewChat) => {
                    settle(shared.cancel_pending()).await;
                    conversation =
                        match open_session(cx, session, shared, &methods, inbox, &mut guide).await {
                            Ok(id) => id,
                            Err(end) => return end,
                        };
                }
                Some(Command::Authenticate { method }) => {
                    conversation =
                        match log_in(cx, session, shared, &methods, inbox, method, &mut guide)
                            .await
                        {
                            Ok(id) => id,
                            Err(end) => return end,
                        };
                }
                Some(Command::Prompt {
                    text,
                    context,
                    earlier,
                }) => match &conversation {
                    Some(id) => {
                        // the first message of the conversation carries the guide when the agent takes no system
                        // prompt; the one after it goes without it
                        let before = Before {
                            guide: std::mem::take(&mut guide.owed),
                            earlier,
                            context,
                        };
                        if let Err(end) = turn(cx, session, shared, inbox, id, text, before).await {
                            return end;
                        }
                    }
                    None => emit.emit(Event::Error(
                        "There is no conversation yet: log in first.".to_owned(),
                    )),
                },
                Some(Command::Answer { request, option }) => shared.answer(request, option),
                Some(Command::SetSetting { id, value }) => {
                    let ended =
                        change_setting(cx, session, inbox, conversation.as_ref(), id, &value).await;
                    if let Some(end) = ended {
                        return end;
                    }
                }
                Some(Command::Cancel) => tracing::debug!("a cancel without a running turn"),
            },
            termination = cx.terminated() => return lost(&termination),
        }
    }
}

/// What goes in front of the user's text of a prompt, in this order (spec 5.9 and 5.6).
struct Before {
    /// The guide, when the conversation still owes it to this prompt because the agent takes no system prompt.
    guide: bool,
    /// The conversation the user had with another agent before a switch, when this is the first message after it.
    earlier: String,
    /// What the editor shows: the selection, the view and the level.
    context: String,
}

/// One turn: the prompt goes out, and the answer is awaited while the commands are still handled. `Cancel`,
/// `Answer` and `Stop` act at once; `NewChat` cancels the turn and runs afterwards; the rest waits its turn in
/// the inbox. The turn has no deadline of its own: the user ends it, and a cancel that the agent ignores for
/// [`CANCEL_GRACE`] makes the restart offer. Returns the end of the session when it ended meanwhile.
async fn turn(
    cx: &Connection,
    session: &Session,
    shared: &Shared,
    inbox: &mut Inbox,
    id: &v1::SessionId,
    text: String,
    before: Before,
) -> Result<(), End> {
    // What arrived while the agent was starting and waits behind this prompt (a cancel, for example) belongs to
    // this turn: it is handled first, in order. What the turn does not use goes back to the inbox.
    let mut early = std::mem::take(&mut inbox.queued);
    let result = turn_loop(cx, session, shared, inbox, &mut early, id, text, &before).await;
    while let Some(command) = early.pop_back() {
        inbox.queued.push_front(command);
    }
    result
}

#[expect(
    clippy::too_many_arguments,
    reason = "the turn's context, passed on from `turn`"
)]
async fn turn_loop(
    cx: &Connection,
    session: &Session,
    shared: &Shared,
    inbox: &mut Inbox,
    early: &mut VecDeque<Command>,
    id: &v1::SessionId,
    text: String,
    before: &Before,
) -> Result<(), End> {
    let emit = &session.emit;
    emit.state(AgentState::Working);
    shared.begin_turn();
    let mut blocks = Vec::new();
    // what the agent has to know first: the guide, when its session could not carry it, then the conversation it
    // gets from the agent before, then what the editor shows, and last what the user wrote
    if before.guide
        && let Some(text) = session.guide()
    {
        blocks.push(v1::ContentBlock::from(text.to_owned()));
    }
    if !before.earlier.is_empty() {
        blocks.push(v1::ContentBlock::from(before.earlier.clone()));
    }
    if !before.context.is_empty() {
        blocks.push(v1::ContentBlock::from(before.context.clone()));
    }
    blocks.push(v1::ContentBlock::from(text));
    let mut request = std::pin::pin!(
        cx.send_request(v1::PromptRequest::new(id.clone(), blocks))
            .block_task()
    );
    let mut restart_at: Option<tokio::time::Instant> = None;
    loop {
        tokio::select! {
            answer = &mut request => return turn_over(cx, emit, shared, answer),
            command = next_in_turn(early, inbox) => match command {
                None | Some(Command::Stop) => {
                    settle(shared.cancel_pending()).await;
                    return Err(stopped(emit));
                }
                Some(Command::Cancel) => {
                    cancel_turn(cx, shared, id);
                    restart_at.get_or_insert_with(|| tokio::time::Instant::now() + CANCEL_GRACE);
                }
                Some(Command::NewChat) => {
                    cancel_turn(cx, shared, id);
                    restart_at.get_or_insert_with(|| tokio::time::Instant::now() + CANCEL_GRACE);
                    inbox.defer(Command::NewChat);
                }
                Some(Command::Answer { request, option }) => shared.answer(request, option),
                Some(other) => inbox.defer(other),
            },
            () = at(restart_at) => {
                restart_at = None;
                emit.emit(Event::Note(NOT_STOPPED_NOTE.to_owned()));
            },
            termination = cx.terminated() => return Err(lost(&termination)),
        }
    }
}

/// The next command of a turn: the ones that waited for it first, then the channel. Cancel safe.
async fn next_in_turn(early: &mut VecDeque<Command>, inbox: &mut Inbox) -> Option<Command> {
    match early.pop_front() {
        Some(command) => Some(command),
        None => inbox.incoming().await,
    }
}

/// Sleeps until `when`; never when there is none.
async fn at(when: Option<tokio::time::Instant>) {
    match when {
        Some(when) => tokio::time::sleep_until(when).await,
        None => std::future::pending().await,
    }
}

/// Asks the agent to stop the turn, and answers what it still asks as cancelled.
fn cancel_turn(cx: &Connection, shared: &Shared, id: &v1::SessionId) {
    // what the agent asks from now on is answered as cancelled, too
    shared.set_cancelling();
    // the answers are on their way; the agent ends the turn by itself
    drop(shared.cancel_pending());
    if let Err(error) = cx.send_notification(v1::CancelNotification::new(id.clone())) {
        tracing::debug!("could not send the cancel: {}", error.message);
    }
}

/// The agent answered the prompt, or the connection broke.
fn turn_over(
    cx: &Connection,
    emit: &Emitter,
    shared: &Shared,
    answer: Result<v1::PromptResponse, agent_client_protocol::Error>,
) -> Result<(), End> {
    // a question that is still open belongs to the turn that is over
    drop(shared.cancel_pending());
    match answer {
        Ok(response) => {
            emit.emit(Event::TurnEnded {
                stop: snake(&response.stop_reason),
            });
        }
        Err(error)
            if agent_client_protocol::is_incoming_transport_closed(&error)
                || cx.termination().is_some() =>
        {
            return Err(failed(cx, emit, &error));
        }
        Err(error) => {
            emit.emit(Event::Error(describe(&error)));
            emit.emit(Event::TurnEnded {
                stop: "error".to_owned(),
            });
        }
    }
    emit.state(AgentState::Ready);
    Ok(())
}

/// Waits (briefly) until the agent has been told the answers that [`Shared::cancel_pending`] gave up.
async fn settle(told: Vec<oneshot::Receiver<()>>) {
    // one deadline for all of them; an error means the task that answers is gone, which is as good
    let _ = tokio::time::timeout(ANSWER_GRACE, futures::future::join_all(told)).await;
}

/// `authenticate` with a method the agent offered, then `session/new` again.
async fn log_in(
    cx: &Connection,
    session: &Session,
    shared: &Shared,
    methods: &[AuthMethodView],
    inbox: &mut Inbox,
    method: String,
    guide: &mut Guide,
) -> Result<Option<v1::SessionId>, End> {
    let emit = &session.emit;
    let login_failed = |why: &str| {
        failed_now(
            emit,
            format!(
                "Log in with {} itself first, then start again: {why}",
                session.program
            ),
        )
    };
    match wait_for(
        cx.send_request(v1::AuthenticateRequest::new(method))
            .block_task(),
        AUTH_DEADLINE,
        inbox,
        emit,
    )
    .await
    {
        Waited::Done(Ok(_)) => open_session(cx, session, shared, methods, inbox, guide).await,
        Waited::Done(Err(error))
            if agent_client_protocol::is_incoming_transport_closed(&error)
                || cx.termination().is_some() =>
        {
            Err(failed(cx, emit, &error))
        }
        Waited::Done(Err(error)) => Err(login_failed(&describe(&error))),
        Waited::TimedOut => Err(login_failed("the agent did not answer within 120 seconds")),
        Waited::Stop => Err(stopped(emit)),
    }
}

/// `session/new` with the folder, the editor's MCP server and, when the agent takes one, the guide as its system
/// prompt. On "authentication required" the methods go to the GUI and the session waits for a login.
async fn open_session(
    cx: &Connection,
    session: &Session,
    shared: &Shared,
    methods: &[AuthMethodView],
    inbox: &mut Inbox,
    guide: &mut Guide,
) -> Result<Option<v1::SessionId>, End> {
    let emit = &session.emit;
    shared.set_session(None);
    let servers = if let Some(entry) = &session.mcp {
        let env = entry
            .env
            .iter()
            .map(|(name, value)| v1::EnvVariable::new(name, value))
            .collect();
        vec![v1::McpServer::Stdio(
            v1::McpServerStdio::new("naves", entry.command.clone())
                .args(entry.args.clone())
                .env(env),
        )]
    } else {
        emit.emit(Event::Note(session.no_editor_note.to_owned()));
        Vec::new()
    };
    let mut request = v1::NewSessionRequest::new(session.project.clone()).mcp_servers(servers);
    if guide.as_system_prompt
        && let Some(text) = session.guide()
    {
        request = request.system_prompt(v1::SystemPrompt::new(vec![v1::ContentBlock::from(
            text.to_owned(),
        )]));
    }
    match wait_for(
        cx.send_request(request).block_task(),
        SESSION_DEADLINE,
        inbox,
        emit,
    )
    .await
    {
        Waited::Done(Ok(opened)) => {
            shared.set_session(Some(opened.session_id.clone()));
            // an agent that takes no system prompt is told the guide with its first prompt instead
            guide.owed = session.guide().is_some() && !guide.as_system_prompt;
            let list = settings(opened.config_options.as_deref().unwrap_or_default());
            emit.emit(Event::Settings(list.clone()));
            // what the user chose in an earlier session goes out before the first prompt that waits for a session
            remembered_values(cx, session, inbox, &opened.session_id, list).await?;
            emit.state(AgentState::Ready);
            Ok(Some(opened.session_id))
        }
        Waited::Done(Err(error)) if error.code == v1::ErrorCode::AuthRequired => {
            emit.emit(Event::AuthNeeded(methods.to_vec()));
            Ok(None)
        }
        Waited::Done(Err(error)) => Err(failed(cx, emit, &error)),
        Waited::TimedOut => Err(failed_now(
            emit,
            "The agent did not open a conversation within 30 seconds.".to_owned(),
        )),
        Waited::Stop => Err(stopped(emit)),
    }
}

/// The commands of the session task: the channel, and the commands that arrived while it waited for the agent
/// (a prompt sent right after the start, for example). Those are handled first and in order.
struct Inbox {
    commands: UnboundedReceiver<Command>,
    queued: VecDeque<Command>,
}

impl Inbox {
    fn new(commands: UnboundedReceiver<Command>) -> Self {
        Self {
            commands,
            queued: VecDeque::new(),
        }
    }

    /// The next command: a queued one first, then the channel. `None` when the client is gone. Cancel safe.
    async fn next(&mut self) -> Option<Command> {
        match self.queued.pop_front() {
            Some(command) => Some(command),
            None => self.commands.recv().await,
        }
    }
}

impl Inbox {
    /// The next command from the channel only, for a wait that handles the commands itself; the queue is for
    /// what such a wait leaves for later. Cancel safe.
    async fn incoming(&mut self) -> Option<Command> {
        self.commands.recv().await
    }

    /// Keeps a command for the main loop.
    fn defer(&mut self, command: Command) {
        self.queued.push_back(command);
    }

    /// A cancel while the session is not open yet: the prompts that wait are never sent, and it says so for each
    /// of them. The other commands keep their order.
    fn drop_waiting_prompts(&mut self, emit: &Emitter) {
        let mut kept = VecDeque::with_capacity(self.queued.len());
        for command in self.queued.drain(..) {
            if matches!(command, Command::Prompt { .. }) {
                emit.emit(Event::Note(NOT_SENT_NOTE.to_owned()));
            } else {
                kept.push_back(command);
            }
        }
        self.queued = kept;
    }
}

/// How a wait for an answer ended.
enum Waited<T> {
    /// The agent answered (or the connection broke, which is an error answer).
    Done(Result<T, agent_client_protocol::Error>),
    /// The deadline passed.
    TimedOut,
    /// The GUI asked to stop, or dropped the client.
    Stop,
}

/// Awaits a request under a deadline while watching the commands, so that a Stop (or a dropped client) is
/// honoured at once and not after the deadline. Every wait for the agent goes through here; other commands that
/// arrive meanwhile are queued in the inbox and handled, in order, when the wait is over. A `Cancel` while the
/// session is still starting can choose not to send what waits: the prompts that were queued so far are dropped.
async fn wait_for<T>(
    request: impl Future<Output = Result<T, agent_client_protocol::Error>>,
    deadline: Duration,
    inbox: &mut Inbox,
    emit: &Emitter,
) -> Waited<T> {
    let mut request = std::pin::pin!(tokio::time::timeout(deadline, request));
    loop {
        tokio::select! {
            done = &mut request => return match done {
                Ok(answer) => Waited::Done(answer),
                Err(_) => Waited::TimedOut,
            },
            command = inbox.incoming() => match command {
                None | Some(Command::Stop) => return Waited::Stop,
                // the session is not open yet: a prompt that was asked for is never sent
                Some(Command::Cancel) => inbox.drop_waiting_prompts(emit),
                // kept in order; the main loop handles it once the wait is over
                Some(other) => inbox.defer(other),
            },
        }
    }
}

/// What the agent tells without being asked: the state the handlers of the connection keep between them and the
/// session task. Everything the agent sends is capped here.
struct Shared {
    emit: Emitter,
    state: Mutex<Tracked>,
}

/// What [`Shared`] tracks.
#[derive(Default)]
struct Tracked {
    /// The open conversation; what the agent says about another one is ignored.
    session: Option<v1::SessionId>,
    /// The turn is being cancelled: the agent's new questions are answered as cancelled.
    cancelling: bool,
    next_request: u64,
    /// Questions the agent waits for an answer to.
    pending: BTreeMap<u64, Pending>,
    next_message: u64,
    /// The message ids of the agent (text or thought, id) and the numbers they got.
    messages: BTreeMap<(bool, String), u64>,
    /// The message the chunks without an id belong to (text, thought).
    current: [Option<u64>; 2],
    /// How much of each message may still be kept.
    budgets: BTreeMap<u64, Budget>,
    /// What the tool calls of the turn showed last: title, kind, status.
    tools: BTreeMap<String, (String, String, String)>,
}

/// A question that waits.
struct Pending {
    /// The option ids that were offered.
    offered: Vec<String>,
    /// Gives the answer to the task that answers the agent.
    answer: oneshot::Sender<Option<String>>,
    /// Ends when that task has handed the answer to the connection.
    finished: oneshot::Receiver<()>,
}

/// How much text may still be kept, and whether some was cut.
#[derive(Debug, Clone, Copy)]
struct Budget {
    left: usize,
    cut: bool,
}

impl Budget {
    const fn new(left: usize) -> Self {
        Self { left, cut: false }
    }

    /// The part of `text` that fits, with [`CUT`] after it when not all of it did. `None` once text was cut.
    fn take(&mut self, text: &str) -> Option<String> {
        if self.cut {
            return None;
        }
        if text.len() <= self.left {
            self.left -= text.len();
            return Some(text.to_owned());
        }
        let mut end = self.left;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.left = 0;
        self.cut = true;
        Some(format!("{}{CUT}", text.get(..end).unwrap_or_default()))
    }
}

impl Tracked {
    fn fresh(&mut self) -> u64 {
        self.next_message = self.next_message.saturating_add(1);
        self.next_message
    }

    /// The number of a message; `None` when the turn already has too many.
    fn message(&mut self, thought: bool, wire: Option<&str>) -> Option<u64> {
        let slot = usize::from(thought);
        if let Some(wire) = wire {
            // an id of any length would be kept as a key: too long ones are not tracked
            if wire.len() > MAX_SHORT {
                return None;
            }
            let key = (thought, wire.to_owned());
            if let Some(id) = self.messages.get(&key) {
                return Some(*id);
            }
            if self.messages.len() >= MAX_TRACKED {
                return None;
            }
            let id = self.fresh();
            self.messages.insert(key, id);
            return Some(id);
        }
        if let Some(id) = self.current.get(slot).copied().flatten() {
            return Some(id);
        }
        let id = self.fresh();
        if let Some(current) = self.current.get_mut(slot) {
            *current = Some(id);
        }
        Some(id)
    }
}

impl Shared {
    fn new(emit: Emitter) -> Self {
        Self {
            emit,
            state: Mutex::new(Tracked::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Tracked> {
        // a handler that panicked leaves nothing half done that matters here
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The conversation that is open now (`None` while there is none).
    fn set_session(&self, session: Option<v1::SessionId>) {
        self.lock().session = session;
    }

    /// The turn is being cancelled.
    fn set_cancelling(&self) {
        self.lock().cancelling = true;
    }

    /// A new turn: messages and tool calls start afresh.
    fn begin_turn(&self) {
        let mut state = self.lock();
        state.cancelling = false;
        state.messages.clear();
        state.current = [None, None];
        state.budgets.clear();
        state.tools.clear();
    }

    /// One `session/update` for `session`.
    fn update(&self, session: &v1::SessionId, update: v1::SessionUpdate) {
        if self.lock().session.as_ref() != Some(session) {
            tracing::debug!("a session update for another conversation");
            return;
        }
        match update {
            v1::SessionUpdate::AgentMessageChunk(chunk) => self.chunk(chunk, false),
            v1::SessionUpdate::AgentThoughtChunk(chunk) => self.chunk(chunk, true),
            v1::SessionUpdate::ToolCall(call) => self.tool_call(&call),
            v1::SessionUpdate::ToolCallUpdate(update) => self.tool_update(&update),
            v1::SessionUpdate::Plan(plan) => {
                let steps = plan
                    .entries
                    .iter()
                    .take(MAX_ITEMS)
                    .map(|entry| PlanStep {
                        text: short(&entry.content),
                        status: snake(&entry.status),
                    })
                    .collect();
                self.emit.emit(Event::Plan(steps));
            }
            v1::SessionUpdate::ConfigOptionUpdate(update) => {
                self.emit
                    .emit(Event::Settings(settings(&update.config_options)));
            }
            _ => tracing::debug!("a session update that Náves does not show"),
        }
    }

    /// A piece of the agent's message or thoughts.
    fn chunk(&self, chunk: v1::ContentChunk, thought: bool) {
        let v1::ContentBlock::Text(block) = chunk.content else {
            tracing::debug!("a message part that is not text");
            return;
        };
        let wire = chunk.message_id.as_ref().map(|id| id.0.to_string());
        let event = {
            let mut state = self.lock();
            let Some(message) = state.message(thought, wire.as_deref()) else {
                return;
            };
            state
                .budgets
                .entry(message)
                .or_insert_with(|| Budget::new(MAX_TEXT))
                .take(&block.text)
                .filter(|text| !text.is_empty())
                .map(|text| {
                    if thought {
                        Event::Thought { message, text }
                    } else {
                        Event::Text { message, text }
                    }
                })
        };
        if let Some(event) = event {
            self.emit.emit(event);
        }
    }

    /// A new tool call.
    fn tool_call(&self, call: &v1::ToolCall) {
        if call.tool_call_id.0.len() > MAX_SHORT {
            tracing::debug!("a tool call with a very long id");
            return;
        }
        let view = ToolCallView {
            id: call.tool_call_id.0.to_string(),
            title: short(&call.title),
            kind: snake(&call.kind),
            status: snake(&call.status),
            content: content_views(&call.content),
        };
        self.show_tool(view);
    }

    /// A change to a tool call: what it does not say stays as the call showed it.
    fn tool_update(&self, update: &v1::ToolCallUpdate) {
        if update.tool_call_id.0.len() > MAX_SHORT {
            tracing::debug!("a tool call with a very long id");
            return;
        }
        let id = update.tool_call_id.0.to_string();
        let known = self
            .lock()
            .tools
            .get(&id)
            .cloned()
            .unwrap_or_else(|| (String::new(), "other".to_owned(), "pending".to_owned()));
        let fields = &update.fields;
        let view = ToolCallView {
            title: fields.title.as_deref().map_or(known.0, short),
            kind: fields.kind.as_ref().map_or(known.1, snake),
            status: fields.status.as_ref().map_or(known.2, snake),
            content: fields
                .content
                .as_deref()
                .map(content_views)
                .unwrap_or_default(),
            id,
        };
        self.show_tool(view);
    }

    fn show_tool(&self, view: ToolCallView) {
        {
            let mut state = self.lock();
            // the text after a tool call is a new message
            state.current = [None, None];
            if state.tools.len() < MAX_TRACKED || state.tools.contains_key(&view.id) {
                state.tools.insert(
                    view.id.clone(),
                    (view.title.clone(), view.kind.clone(), view.status.clone()),
                );
            }
        }
        self.emit.emit(Event::ToolCall(view));
    }

    /// The agent asks the user; `respond` hands the answer to the connection. The question waits in a task of its
    /// own, so the connection goes on reading (the agent may cancel its own request, and the turn may end).
    fn ask(
        &self,
        request: &v1::RequestPermissionRequest,
        cx: &Connection,
        respond: impl FnOnce(v1::RequestPermissionResponse) -> Result<(), agent_client_protocol::Error>
        + Send
        + 'static,
    ) -> Result<(), agent_client_protocol::Error> {
        let refuse = {
            let state = self.lock();
            if state.session.as_ref() != Some(&request.session_id) {
                Some("a question for another conversation")
            } else if state.cancelling {
                Some("a question while the turn is being cancelled")
            } else if state.pending.len() >= MAX_QUESTIONS {
                Some("too many open questions")
            } else {
                None
            }
        };
        if let Some(why) = refuse {
            tracing::debug!("{why}: answered as cancelled");
            return respond(v1::RequestPermissionResponse::new(
                v1::RequestPermissionOutcome::Cancelled,
            ));
        }
        let options: Vec<QuestionOption> = request
            .options
            .iter()
            .filter(|option| option.option_id.0.len() <= MAX_SHORT)
            .take(MAX_ITEMS)
            .map(|option| QuestionOption {
                id: option.option_id.0.to_string(),
                name: short(&option.name),
                kind: snake(&option.kind),
            })
            .collect();
        let (answer, answered) = oneshot::channel::<Option<String>>();
        let (finish, finished) = oneshot::channel::<()>();
        let number = {
            let mut state = self.lock();
            state.next_request = state.next_request.saturating_add(1);
            let number = state.next_request;
            state.pending.insert(
                number,
                Pending {
                    offered: options.iter().map(|option| option.id.clone()).collect(),
                    answer,
                    finished,
                },
            );
            number
        };
        let title = request
            .tool_call
            .fields
            .title
            .as_deref()
            .map_or_else(|| "The agent asks for permission".to_owned(), short);
        self.emit.emit(Event::Question(QuestionView {
            request: number,
            title,
            options,
        }));
        cx.spawn(async move {
            // a dropped sender is a question that was given up: cancelled
            let chosen = answered.await.ok().flatten();
            let outcome = match chosen {
                Some(option) => v1::RequestPermissionOutcome::Selected(
                    v1::SelectedPermissionOutcome::new(option),
                ),
                None => v1::RequestPermissionOutcome::Cancelled,
            };
            if let Err(error) = respond(v1::RequestPermissionResponse::new(outcome)) {
                tracing::debug!("could not answer a question: {}", error.message);
            }
            // nobody may wait for this any more
            let _ = finish.send(());
            Ok(())
        })
    }

    /// The user's answer. An unknown question (answered before, or given up) and an option that was not offered
    /// are ignored.
    fn answer(&self, request: u64, option: Option<String>) {
        let mut state = self.lock();
        let Some(pending) = state.pending.get(&request) else {
            tracing::debug!("an answer to a question that is not open");
            return;
        };
        if option
            .as_ref()
            .is_some_and(|option| !pending.offered.contains(option))
        {
            tracing::debug!("an answer that was not offered");
            return;
        }
        if let Some(pending) = state.pending.remove(&request) {
            // the task that answers is gone when the connection ended
            let _ = pending.answer.send(option);
        }
    }

    /// Answers every open question as cancelled. The result ends when the agent has been told.
    fn cancel_pending(&self) -> Vec<oneshot::Receiver<()>> {
        let pending = std::mem::take(&mut self.lock().pending);
        pending
            .into_values()
            .map(|pending| {
                // the task that answers is gone when the connection ended
                let _ = pending.answer.send(None);
                pending.finished
            })
            .collect()
    }
}

/// The name a serialisable enum of the protocol has on the wire (`in_progress`, `end_turn`, ...).
fn snake(value: &impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|name| name.as_str().map(str::to_owned))
        .unwrap_or_else(|| "other".to_owned())
}

/// `text`, cut to [`MAX_SHORT`] bytes with an ellipsis when longer.
fn short(text: &str) -> String {
    if text.len() <= MAX_SHORT {
        return text.to_owned();
    }
    let mut end = MAX_SHORT - '…'.len_utf8();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", text.get(..end).unwrap_or_default())
}

/// The agent's settings as the GUI shows them (spec 5.9). What the agent sends is untrusted: at most
/// [`MAX_OPTIONS`] settings with at most [`MAX_CHOICES`] choices each, and every text cut like the other short
/// texts of the client.
fn settings(options: &[v1::SessionConfigOption]) -> Vec<SettingView> {
    options
        .iter()
        .filter(|option| fits(&option.id.to_string()))
        .take(MAX_OPTIONS)
        .filter_map(|option| {
            let value = match &option.kind {
                v1::SessionConfigKind::Select(select) => {
                    let current = select.current_value.to_string();
                    if !fits(&current) {
                        tracing::debug!("a setting whose value is too long to send back");
                        return None;
                    }
                    SettingValue::Select {
                        current,
                        choices: choices(&select.options),
                    }
                }
                v1::SessionConfigKind::Boolean(toggle) => {
                    SettingValue::Toggle(toggle.current_value)
                }
                _ => {
                    tracing::debug!("a setting of a kind that Náves does not know");
                    return None;
                }
            };
            Some(SettingView {
                id: option.id.to_string(),
                name: short(&option.name),
                kind: setting_kind(option),
                value,
            })
        })
        .collect()
}

/// The choices of a select, grouped ones flattened with the name of their group (spec 5.9).
fn choices(options: &v1::SessionConfigSelectOptions) -> Vec<SettingChoice> {
    let mut choices = Vec::new();
    match options {
        v1::SessionConfigSelectOptions::Ungrouped(list) => {
            for choice in list {
                if !push_choice(&mut choices, choice, None) {
                    break;
                }
            }
        }
        v1::SessionConfigSelectOptions::Grouped(groups) => {
            'groups: for group in groups {
                for choice in &group.options {
                    if !push_choice(&mut choices, choice, Some(&group.name)) {
                        break 'groups;
                    }
                }
            }
        }
        _ => tracing::debug!("choices of a shape that Náves does not know"),
    }
    choices
}

/// Adds one choice unless there are [`MAX_CHOICES`] already; says whether there was room.
fn push_choice(
    choices: &mut Vec<SettingChoice>,
    choice: &v1::SessionConfigSelectOption,
    group: Option<&str>,
) -> bool {
    if choices.len() >= MAX_CHOICES {
        return false;
    }
    let value = choice.value.to_string();
    if !fits(&value) {
        // a cut value sent back would name nothing: the choice is left out
        return true;
    }
    choices.push(SettingChoice {
        value,
        name: short(&choice.name),
        group: group.map(short),
    });
    true
}

/// Whether an id or value of the agent can be shown and sent back as it is: not empty and at most [`MAX_SHORT`]
/// bytes. Names are cut for showing; ids and values cannot be, since they go back to the agent.
fn fits(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_SHORT
}

/// What a setting is for: its category first, then its id (spec 5.9).
fn setting_kind(option: &v1::SessionConfigOption) -> SettingKind {
    let category = option
        .category
        .as_ref()
        .map(category_name)
        .unwrap_or_default();
    let id = option.id.to_string();
    let either = |names: &[&str]| names.contains(&category) || names.contains(&id.as_str());
    if either(&["model"]) {
        SettingKind::Model
    } else if either(&["thinking", "thought_level", "reasoning", "effort"]) {
        SettingKind::Thinking
    } else if either(&["mode"]) {
        SettingKind::Mode
    } else {
        SettingKind::Other
    }
}

/// The name a category has on the wire.
fn category_name(category: &v1::SessionConfigOptionCategory) -> &str {
    match category {
        v1::SessionConfigOptionCategory::Mode => "mode",
        v1::SessionConfigOptionCategory::Model => "model",
        v1::SessionConfigOptionCategory::ModelConfig => "model_config",
        v1::SessionConfigOptionCategory::ThoughtLevel => "thought_level",
        v1::SessionConfigOptionCategory::Other(name) => name.as_str(),
        _ => "other",
    }
}

/// A chosen value in the form the protocol sends.
fn protocol_value(value: &Chosen) -> v1::SessionConfigOptionValue {
    match value {
        Chosen::Value(value) => {
            v1::SessionConfigOptionValue::value_id(v1::SessionConfigValueId::new(value.clone()))
        }
        Chosen::Toggle(value) => v1::SessionConfigOptionValue::boolean(*value),
    }
}

/// Whether the agent offers `value` for `setting` now.
fn offers(setting: &SettingView, value: &Chosen) -> bool {
    match (&setting.value, value) {
        (SettingValue::Select { choices, .. }, Chosen::Value(value)) => {
            choices.iter().any(|choice| choice.value == *value)
        }
        (SettingValue::Toggle(_), Chosen::Toggle(_)) => true,
        _ => false,
    }
}

/// The remembered values the agent offers, in the order of spec 5.9: the model first, then the rest in the
/// agent's order. A value the agent no longer offers is left out without a note.
fn remembered(list: &[SettingView], chosen: &[(String, Chosen)]) -> Vec<(String, Chosen)> {
    let mut order: Vec<&SettingView> = list.iter().collect();
    // a stable sort: everything but the model stays in the agent's order
    order.sort_by_key(|setting| u8::from(setting.kind != SettingKind::Model));
    order
        .into_iter()
        .filter_map(|setting| {
            let (_, value) = chosen.iter().find(|(id, _)| *id == setting.id)?;
            offers(setting, value).then(|| (setting.id.clone(), value.clone()))
        })
        .collect()
}

/// A change of one of the agent's settings that the GUI asked for (spec 5.9); the end of the session when it
/// ended meanwhile.
async fn change_setting(
    cx: &Connection,
    session: &Session,
    inbox: &mut Inbox,
    conversation: Option<&v1::SessionId>,
    option: String,
    value: &Chosen,
) -> Option<End> {
    let Some(id) = conversation else {
        // a login is missing: there is no conversation whose setting could change
        tracing::debug!("a setting before the conversation is open");
        return None;
    };
    set_config(cx, session, inbox, id, option, value)
        .await
        .err()
}

/// Sends one change of a setting and reports the list the agent answers with. `Ok(None)` is a refusal: the note
/// says so and the session goes on with the agent's own value.
async fn set_config(
    cx: &Connection,
    session: &Session,
    inbox: &mut Inbox,
    id: &v1::SessionId,
    option: String,
    value: &Chosen,
) -> Result<Option<Vec<SettingView>>, End> {
    let emit = &session.emit;
    let request = v1::SetSessionConfigOptionRequest::new(
        id.clone(),
        v1::SessionConfigId::new(option),
        protocol_value(value),
    );
    match wait_for(
        cx.send_request(request).block_task(),
        LIGHT_DEADLINE,
        inbox,
        emit,
    )
    .await
    {
        Waited::Done(Ok(answer)) => {
            let list = settings(&answer.config_options);
            emit.emit(Event::Settings(list.clone()));
            Ok(Some(list))
        }
        Waited::Done(Err(error))
            if agent_client_protocol::is_incoming_transport_closed(&error)
                || cx.termination().is_some() =>
        {
            Err(failed(cx, emit, &error))
        }
        Waited::Done(Err(error)) => {
            emit.emit(Event::SettingRefused(describe(&error)));
            Ok(None)
        }
        Waited::TimedOut => {
            emit.emit(Event::SettingRefused(format!(
                "the agent did not answer within {} seconds",
                LIGHT_DEADLINE.as_secs()
            )));
            Ok(None)
        }
        Waited::Stop => Err(stopped(emit)),
    }
}

/// Sends what the user chose in an earlier session (spec 5.9), one value at a time; a refusal is a note, and the
/// ones after it are still sent.
async fn remembered_values(
    cx: &Connection,
    session: &Session,
    inbox: &mut Inbox,
    id: &v1::SessionId,
    mut list: Vec<SettingView>,
) -> Result<(), End> {
    let mut sent: Vec<String> = Vec::new();
    // one at a time: the answer of one may change what the next one may be
    while let Some((option, value)) = remembered(&list, &session.chosen)
        .into_iter()
        .find(|(option, _)| !sent.contains(option))
    {
        sent.push(option.clone());
        if let Some(shown) = set_config(cx, session, inbox, id, option, &value).await? {
            list = shown;
        }
    }
    Ok(())
}

/// The output of a tool call. All text of one message together is capped at [`MAX_TEXT`], the pictures at
/// [`MAX_IMAGE`].
fn content_views(content: &[v1::ToolCallContent]) -> Vec<ToolContentView> {
    let mut text = Budget::new(MAX_TEXT);
    let mut image_room = MAX_IMAGE;
    let mut views = Vec::new();
    for item in content.iter().take(MAX_ITEMS) {
        match item {
            v1::ToolCallContent::Content(content) => match &content.content {
                v1::ContentBlock::Text(block) => {
                    if let Some(shown) = text.take(&block.text) {
                        views.push(ToolContentView::Text(shown));
                    }
                }
                v1::ContentBlock::Image(image) => {
                    views.push(image_view(image, &mut image_room));
                }
                _ => tracing::debug!("tool output that is not text or a picture"),
            },
            v1::ToolCallContent::Diff(diff) => {
                let path = short(&diff.path.display().to_string());
                // the budget is shared with the text of the message; what it runs out on here is what this
                // change lost
                let before = text.cut;
                let old = diff.old_text.as_deref().map(|old| text.take(old));
                let new = text.take(&diff.new_text);
                let cut = text.cut && !before;
                match (old, new) {
                    (Some(None), _) | (_, None) => views.push(ToolContentView::Text(format!(
                        "The change to {path} is too large and was left out."
                    ))),
                    (old, Some(new)) => views.push(ToolContentView::Diff {
                        path,
                        old: old.flatten(),
                        new,
                        cut,
                    }),
                }
            }
            _ => tracing::debug!("tool output that Náves does not show"),
        }
    }
    views
}

/// A picture of a tool call, or the note that it was left out. `room` is what the call may still hold.
fn image_view(image: &v1::ImageContent, room: &mut usize) -> ToolContentView {
    let too_big = || {
        ToolContentView::Text(format!(
            "A picture was left out: it is larger than {} MiB.",
            MAX_IMAGE / (1024 * 1024)
        ))
    };
    // the text is base64: 4 characters for 3 bytes. Checked before decoding, so that nothing big is allocated
    if image.data.len() > MAX_IMAGE.div_ceil(3).saturating_mul(4) {
        return too_big();
    }
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&image.data) else {
        return ToolContentView::Text("A picture was left out: it could not be read.".to_owned());
    };
    if bytes.len() > *room {
        return too_big();
    }
    *room -= bytes.len();
    ToolContentView::Image {
        mime: short(&image.mime_type),
        bytes,
    }
}

/// What a probe says when the agent ended before it said who it is.
fn ended_before_answer(tail: &str) -> String {
    let tail = tail.trim();
    if tail.is_empty() {
        "The agent ended before it said who it is.".to_string()
    } else {
        format!("The agent ended before it said who it is. It printed: {tail}")
    }
}

/// The GUI asked for the end.
fn stopped(emit: &Emitter) -> End {
    emit.state(AgentState::Stopping);
    End::Asked
}

/// The error for an agent that speaks another version of the protocol.
fn other_version(version: &str) -> String {
    format!(
        "The agent speaks ACP version {version}; Náves speaks version 1. Update the agent or Náves."
    )
}

/// An error answering `initialize`. The SDK refuses another protocol version itself and says so in the data of
/// its error ("required ACP protocol version 1 but peer negotiated 2; ...").
fn failed_init(cx: &Connection, emit: &Emitter, error: &agent_client_protocol::Error) -> End {
    let version = error
        .data
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .and_then(|data| data.split_once("but peer negotiated "))
        .and_then(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next())
        .filter(|digits| !digits.is_empty());
    match version {
        Some(version) => failed_now(emit, other_version(version)),
        None => failed(cx, emit, error),
    }
}

/// An error the agent answered with, or a connection that broke while the request was out.
fn failed(cx: &Connection, emit: &Emitter, error: &agent_client_protocol::Error) -> End {
    if agent_client_protocol::is_incoming_transport_closed(error) {
        return End::Lost(cx.termination().and_then(|t| lost_reason(&t)));
    }
    if let Some(termination) = cx.termination() {
        return lost(&termination);
    }
    failed_now(emit, describe(error))
}

/// What an error of the agent says, cut to a sane length: the message, and the data when it is text.
fn describe(error: &agent_client_protocol::Error) -> String {
    let detail = error.data.as_ref().and_then(serde_json::Value::as_str);
    short(&detail.map_or_else(
        || error.message.clone(),
        |d| format!("{}: {d}", error.message),
    ))
}

/// Why a connection broke. A transport error (a line over the cap, something that is not JSON) is an internal
/// error of the SDK with our text as its data: the text alone is what the user should read.
fn describe_lost(error: &agent_client_protocol::Error) -> String {
    match error.data.as_ref().and_then(serde_json::Value::as_str) {
        Some(text) if error.code == v1::ErrorCode::InternalError => short(text),
        _ => describe(error),
    }
}

/// Reports an error and ends the session.
fn failed_now(emit: &Emitter, message: String) -> End {
    emit.emit(Event::Error(message));
    End::Failed
}

/// The end of a connection nobody asked for.
fn lost(termination: &ConnectionTermination) -> End {
    End::Lost(lost_reason(termination))
}

/// Why a connection ended, when it did not end cleanly.
fn lost_reason(termination: &ConnectionTermination) -> Option<String> {
    termination.error().map(describe_lost)
}

#[cfg(test)]
mod tests {
    use super::super::events::{
        PlanStep, QuestionOption, QuestionView, ToolCallView, ToolContentView,
    };
    use super::*;
    use agent_client_protocol::Agent;
    use std::time::Instant;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    use tokio::sync::{Notify, oneshot};

    const DEADLINE: Duration = Duration::from_secs(20);

    /// A client under test with the events it has seen.
    struct Harness {
        client: AgentClient,
        notify: Arc<Notify>,
        seen: Vec<Event>,
        deadline: Duration,
    }

    impl Harness {
        fn new(client: AgentClient, notify: Arc<Notify>) -> Self {
            Self {
                client,
                notify,
                seen: Vec::new(),
                deadline: DEADLINE,
            }
        }

        fn waker() -> (Arc<Notify>, impl Fn() + Send + Sync + 'static) {
            let notify = Arc::new(Notify::new());
            let wake = Arc::clone(&notify);
            (notify, move || wake.notify_one())
        }

        /// Waits (with a deadline) for an event that `pred` accepts and returns it.
        async fn until(&mut self, pred: impl Fn(&Event) -> bool) -> Event {
            let end = Instant::now() + self.deadline;
            loop {
                while let Some(event) = self.client.try_event() {
                    self.seen.push(event.clone());
                    if pred(&event) {
                        return event;
                    }
                }
                let left = end.saturating_duration_since(Instant::now());
                assert!(
                    tokio::time::timeout(left, self.notify.notified())
                        .await
                        .is_ok(),
                    "no such event within the deadline; seen: {:?}",
                    self.seen
                );
            }
        }
    }

    fn mcp() -> McpEntry {
        McpEntry {
            command: PathBuf::from("/usr/bin/naves"),
            args: vec!["mcp".into(), "--attach".into(), "the-endpoint".into()],
            env: vec![("NAVES_MCP_TOKEN".into(), "the-token".into())],
            guide: "the guide".into(),
        }
    }

    type Requests = Arc<Mutex<Vec<v1::NewSessionRequest>>>;

    /// What the fake agent does with a prompt.
    #[derive(Clone)]
    enum Mode {
        /// No prompt is expected.
        Quiet,
        /// Sends these updates, then ends the turn.
        Updates(Vec<v1::SessionUpdate>),
        /// Asks for permission and ends the turn: "cancelled" when the question was, else "`end_turn`".
        Ask,
        /// Never answers the prompt and ignores `session/cancel`.
        Hang,
        /// Asks this many questions at once, then ends the turn.
        Many(usize),
        /// Sends an update and a question for a conversation that is not the open one, then ends the turn.
        OtherSession,
        /// Asks a question and ends the turn before it is answered.
        EndWhileAsking,
    }

    /// How the fake agent behaves.
    #[expect(
        clippy::struct_excessive_bools,
        reason = "one switch per behaviour of the fake agent: login, a hanging login, a question while stopping, and the system prompt"
    )]
    #[derive(Clone)]
    struct Script {
        mode: Mode,
        /// `session/new` answers "authentication required" until `authenticate` succeeded.
        auth: bool,
        /// `authenticate` fails with this message.
        auth_error: Option<&'static str>,
        /// `authenticate` never answers.
        auth_hangs: bool,
        /// A `session/cancel` is answered with a question (the agent keeps asking while it stops).
        ask_on_cancel: bool,
        /// `initialize` advertises `sessionCapabilities.systemPrompt` (`{}`), so that `session/new` may carry the
        /// guide as the agent's system prompt.
        system_prompt: bool,
        /// `session/new` answers only when the test releases a permit.
        gate: Option<Arc<tokio::sync::Semaphore>>,
        /// The settings `session/new` answers with.
        options: Vec<v1::SessionConfigOption>,
        /// The settings `session/set_config_option` answers with; the ones of `options` when it says nothing.
        set_reply: Option<Vec<v1::SessionConfigOption>>,
        /// `session/set_config_option` is refused with this message.
        set_refuses: Option<&'static str>,
        /// The prompt is answered only when the test releases a permit.
        prompt_gate: Option<Arc<tokio::sync::Semaphore>>,
    }

    impl Script {
        fn new(mode: Mode) -> Self {
            Self {
                mode,
                auth: false,
                auth_error: None,
                auth_hangs: false,
                ask_on_cancel: false,
                system_prompt: false,
                gate: None,
                options: Vec::new(),
                set_reply: None,
                set_refuses: None,
                prompt_gate: None,
            }
        }
    }

    /// What the fake agent saw.
    #[derive(Clone, Default)]
    struct Seen {
        sessions: Requests,
        prompts: Arc<Mutex<Vec<v1::PromptRequest>>>,
        outcomes: Arc<Mutex<Vec<v1::RequestPermissionOutcome>>>,
        cancels: Arc<std::sync::atomic::AtomicUsize>,
        logins: Arc<Mutex<Vec<String>>>,
        /// The changes of its settings that it was asked for.
        sets: Arc<Mutex<Vec<v1::SetSessionConfigOptionRequest>>>,
        /// What reached it, in order: `prompt` and `set`.
        log: Arc<Mutex<Vec<&'static str>>>,
        changed: Arc<Notify>,
    }

    impl Seen {
        /// Waits until the agent has `count` answers to its questions.
        async fn outcomes_reach(&self, count: usize) -> Vec<v1::RequestPermissionOutcome> {
            loop {
                {
                    let outcomes = self.outcomes.lock().unwrap();
                    if outcomes.len() >= count {
                        return outcomes.clone();
                    }
                }
                tokio::time::timeout(DEADLINE, self.changed.notified())
                    .await
                    .expect("the agent got too few answers to its questions");
            }
        }

        /// The first answer to a question, once there is one.
        async fn outcome(&self) -> v1::RequestPermissionOutcome {
            loop {
                if let Some(outcome) = self.outcomes.lock().unwrap().first().cloned() {
                    return outcome;
                }
                tokio::time::timeout(DEADLINE, self.changed.notified())
                    .await
                    .expect("the agent got no answer to its question");
            }
        }
    }

    fn permission_request(session: &str) -> v1::RequestPermissionRequest {
        v1::RequestPermissionRequest::new(
            session.to_owned(),
            v1::ToolCallUpdate::new("t1", v1::ToolCallUpdateFields::new().title("Run the tool")),
            vec![
                v1::PermissionOption::new(
                    "allow-once",
                    "Allow once",
                    v1::PermissionOptionKind::AllowOnce,
                ),
                v1::PermissionOption::new(
                    "reject-once",
                    "Reject",
                    v1::PermissionOptionKind::RejectOnce,
                ),
            ],
        )
    }

    fn chunk(text: &str) -> v1::SessionUpdate {
        v1::SessionUpdate::AgentMessageChunk(
            v1::ContentChunk::new(text.into()).message_id(v1::MessageId::new("m1")),
        )
    }

    /// An in-process agent that does what `script` says.
    #[expect(
        clippy::too_many_lines,
        reason = "one fake agent: its handlers in a row"
    )]
    fn scripted_agent(script: Script) -> (tokio::io::DuplexStream, Seen) {
        let (client_end, agent_end) = tokio::io::duplex(64 * 1024);
        let (ar, aw) = tokio::io::split(agent_end);
        let seen = Seen::default();
        let authed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // read before the script goes into the handlers below
        let system_prompt = script.system_prompt;
        let (for_new, for_auth, for_prompt, for_set, for_cancel) = (
            (seen.clone(), script.clone(), Arc::clone(&authed)),
            (seen.clone(), script.clone(), Arc::clone(&authed)),
            (seen.clone(), script.clone()),
            (seen.clone(), script.clone()),
            (seen.clone(), script),
        );
        tokio::spawn(
            Agent
                .v1()
                .on_receive_request(
                    async move |_: v1::InitializeRequest, responder, _cx| {
                        let mut response = v1::InitializeResponse::new(ProtocolVersion::V1)
                            .agent_info(v1::Implementation::new("fake", "9.9"));
                        response.auth_methods = vec![v1::AuthMethod::Agent(
                            v1::AuthMethodAgent::new("key", "API key"),
                        )];
                        if system_prompt {
                            response.agent_capabilities = v1::AgentCapabilities::new()
                                .session_capabilities(
                                    v1::SessionCapabilities::new()
                                        .system_prompt(v1::SessionSystemPromptCapabilities::new()),
                                );
                        }
                        responder.respond(response)
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |request: v1::NewSessionRequest, responder, _cx| {
                        let (seen, script, authed) = &for_new;
                        seen.sessions.lock().unwrap().push(request);
                        if let Some(gate) = &script.gate {
                            // answers only when the test releases one
                            gate.acquire().await.unwrap().forget();
                        }
                        if script.auth && !authed.load(std::sync::atomic::Ordering::SeqCst) {
                            responder
                                .respond_with_error(agent_client_protocol::Error::auth_required())
                        } else {
                            responder.respond(
                                v1::NewSessionResponse::new("s1")
                                    .config_options(script.options.clone()),
                            )
                        }
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |request: v1::AuthenticateRequest, responder, _cx| {
                        let (seen, script, authed) = &for_auth;
                        seen.logins
                            .lock()
                            .unwrap()
                            .push(request.method_id.to_string());
                        if script.auth_hangs {
                            std::future::pending::<()>().await;
                        }
                        if let Some(message) = script.auth_error {
                            return responder.respond_with_error(
                                agent_client_protocol::Error::internal_error().data(message),
                            );
                        }
                        authed.store(true, std::sync::atomic::Ordering::SeqCst);
                        responder.respond(v1::AuthenticateResponse::new())
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |request: v1::SetSessionConfigOptionRequest, responder, _cx| {
                        let (seen, script) = &for_set;
                        seen.log.lock().unwrap().push("set");
                        seen.sets.lock().unwrap().push(request);
                        if let Some(message) = script.set_refuses {
                            return responder.respond_with_error(
                                agent_client_protocol::Error::internal_error().data(message),
                            );
                        }
                        let reply = script
                            .set_reply
                            .clone()
                            .unwrap_or_else(|| script.options.clone());
                        responder.respond(v1::SetSessionConfigOptionResponse::new(reply))
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |request: v1::PromptRequest, responder, cx| {
                        let (seen, script) = for_prompt.clone();
                        seen.log.lock().unwrap().push("prompt");
                        seen.prompts.lock().unwrap().push(request);
                        let connection = cx.clone();
                        // the handler must return so that the agent keeps reading
                        cx.spawn(async move {
                            if let Some(gate) = &script.prompt_gate {
                                // answers only when the test releases one
                                gate.acquire().await.unwrap().forget();
                            }
                            let mut stop = v1::StopReason::EndTurn;
                            match script.mode {
                                Mode::Quiet => {}
                                Mode::Updates(updates) => {
                                    for update in updates {
                                        connection.send_notification(
                                            v1::SessionNotification::new("s1", update),
                                        )?;
                                    }
                                }
                                Mode::Ask => {
                                    let question = permission_request("s1");
                                    let answer = connection
                                        .send_request(question)
                                        .block_task()
                                        .await?
                                        .outcome;
                                    if matches!(answer, v1::RequestPermissionOutcome::Cancelled) {
                                        stop = v1::StopReason::Cancelled;
                                    }
                                    seen.outcomes.lock().unwrap().push(answer);
                                    seen.changed.notify_one();
                                }
                                Mode::Hang => std::future::pending::<()>().await,
                                Mode::Many(count) => {
                                    let asked = (0..count).map(|_| async {
                                        let answer = connection
                                            .send_request(permission_request("s1"))
                                            .block_task()
                                            .await?;
                                        seen.outcomes.lock().unwrap().push(answer.outcome);
                                        seen.changed.notify_one();
                                        Ok::<(), agent_client_protocol::Error>(())
                                    });
                                    for done in futures::future::join_all(asked).await {
                                        done?;
                                    }
                                }
                                Mode::OtherSession => {
                                    connection.send_notification(v1::SessionNotification::new(
                                        "other",
                                        chunk("not for this conversation"),
                                    ))?;
                                    let answer = connection
                                        .send_request(permission_request("other"))
                                        .block_task()
                                        .await?
                                        .outcome;
                                    seen.outcomes.lock().unwrap().push(answer);
                                    seen.changed.notify_one();
                                }
                                Mode::EndWhileAsking => {
                                    let asked = connection
                                        .send_request(permission_request("s1"))
                                        .block_task();
                                    responder.respond(v1::PromptResponse::new(stop))?;
                                    let answer = asked.await?.outcome;
                                    seen.outcomes.lock().unwrap().push(answer);
                                    seen.changed.notify_one();
                                    return Ok(());
                                }
                            }
                            responder.respond(v1::PromptResponse::new(stop))
                        })
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_notification(
                    async move |_: v1::CancelNotification, cx| {
                        let (seen, script) = for_cancel.clone();
                        seen.cancels
                            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if script.ask_on_cancel {
                            let connection = cx.clone();
                            cx.spawn(async move {
                                let answer = connection
                                    .send_request(permission_request("s1"))
                                    .block_task()
                                    .await?
                                    .outcome;
                                seen.outcomes.lock().unwrap().push(answer);
                                seen.changed.notify_one();
                                Ok(())
                            })?;
                        }
                        Ok(())
                    },
                    agent_client_protocol::on_receive_notification!(),
                )
                .connect_to(transport::lines(ar, aw)),
        );
        (client_end, seen)
    }

    /// An agent that only opens conversations.
    fn fake_agent(
        auth: bool,
        gate: Option<Arc<tokio::sync::Semaphore>>,
    ) -> (tokio::io::DuplexStream, Requests) {
        let mut script = Script::new(Mode::Quiet);
        script.auth = auth;
        script.gate = gate;
        let (end, seen) = scripted_agent(script);
        (end, seen.sessions)
    }

    fn in_process(auth: bool, mcp: Option<McpEntry>) -> (Harness, Requests) {
        let mut script = Script::new(Mode::Quiet);
        script.auth = auth;
        let (h, seen) = in_process_with(script, mcp);
        (h, seen.sessions)
    }

    fn in_process_with(script: Script, mcp: Option<McpEntry>) -> (Harness, Seen) {
        in_process_with_chosen(script, mcp, Vec::new())
    }

    /// [`in_process_with`] with the values the user chose for the agent's settings.
    fn in_process_with_chosen(
        script: Script,
        mcp: Option<McpEntry>,
        chosen: Vec<(String, Chosen)>,
    ) -> (Harness, Seen) {
        let (end, seen) = scripted_agent(script);
        let (notify, wake) = Harness::waker();
        let client = AgentClient::start_in_process(
            &Handle::current(),
            tokio::io::split(end),
            Path::new("/work/project"),
            mcp,
            NO_EDITOR_NOTE,
            chosen,
            wake,
        );
        (Harness::new(client, notify), seen)
    }

    /// The example binary, built by `cargo test` next to the test executable.
    fn fake_agent_program() -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        let name = format!("fake_acp_agent{}", std::env::consts::EXE_SUFFIX);
        let path = exe
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("examples")
            .join(name);
        assert!(
            path.exists(),
            "{} is missing; run `cargo build --examples`",
            path.display()
        );
        path
    }

    fn command(script: &[&str]) -> AgentCommand {
        AgentCommand {
            id: "fake".into(),
            name: "Fake".into(),
            command: fake_agent_program(),
            args: script.iter().map(|s| (*s).to_owned()).collect(),
            chosen: BTreeMap::default(),
            models: Vec::new(),
        }
    }

    /// Starts the fake agent as a child in a temporary folder.
    fn child(
        script: &[&str],
        mcp: Option<McpEntry>,
        kill_after: Duration,
    ) -> (Harness, oneshot::Receiver<ChildEnd>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (notify, wake) = Harness::waker();
        let (tx, rx) = oneshot::channel();
        let options = Options {
            kill_after,
            child_end: Some(tx),
            ..Options::default()
        };
        let client = AgentClient::start_with(
            &Handle::current(),
            &command(script),
            dir.path(),
            mcp,
            NO_EDITOR_NOTE,
            Vec::new(),
            wake,
            options,
        )
        .unwrap();
        (Harness::new(client, notify), rx, dir)
    }

    #[tokio::test]
    async fn a_session_starts_and_reports_the_agent() {
        let (mut h, _) = in_process(false, Some(mcp()));
        let started = h.until(|e| matches!(e, Event::Started { .. })).await;
        assert_eq!(
            started,
            Event::Started {
                name: "fake".into(),
                version: Some("9.9".into())
            }
        );
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        assert_eq!(h.seen.first(), Some(&Event::State(AgentState::Starting)));
        h.client.send(Command::Stop);
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
        assert!(h.seen.contains(&Event::State(AgentState::Stopping)));
    }

    #[tokio::test]
    async fn another_protocol_version_is_refused() {
        // The SDK answers `initialize` with the version it negotiated itself, so this agent writes the line.
        let (client_end, agent_end) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let (read, mut write) = tokio::io::split(agent_end);
            let mut line = String::new();
            tokio::io::BufReader::new(read)
                .read_line(&mut line)
                .await
                .unwrap();
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            let answer = serde_json::json!({
                "jsonrpc": "2.0",
                "id": request["id"],
                "result": {"protocolVersion": 2},
            });
            write
                .write_all(format!("{answer}\n").as_bytes())
                .await
                .unwrap();
            // keep the stream open: the refusal must not depend on its end
            std::future::pending::<()>().await;
        });
        let (notify, wake) = Harness::waker();
        let client = AgentClient::start_in_process(
            &Handle::current(),
            tokio::io::split(client_end),
            Path::new("/work/project"),
            None,
            NO_EDITOR_NOTE,
            Vec::new(),
            wake,
        );
        let mut h = Harness::new(client, notify);
        let error = h.until(|e| matches!(e, Event::Error(_))).await;
        assert_eq!(
            error,
            Event::Error(
                "The agent speaks ACP version 2; Náves speaks version 1. Update the agent or Náves."
                    .into()
            )
        );
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
    }

    #[tokio::test]
    async fn a_missing_program_is_named() {
        let agent = AgentCommand {
            id: "x".into(),
            name: "X".into(),
            command: PathBuf::from("no-such-agent"),
            args: Vec::new(),
            chosen: BTreeMap::default(),
            models: Vec::new(),
        };
        let dir = tempfile::tempdir().unwrap();
        let Err(error) = AgentClient::start(
            &Handle::current(),
            &agent,
            dir.path(),
            None,
            NO_EDITOR_NOTE,
            Vec::new(),
            || {},
        ) else {
            panic!("a missing program started");
        };
        assert_eq!(
            error,
            "Cannot start no-such-agent: the program was not found. Set its path in Settings → Agent."
        );
    }

    #[tokio::test]
    async fn session_new_carries_the_folder_and_naves() {
        let (mut h, requests) = in_process(false, Some(mcp()));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        let requests = requests.lock().unwrap();
        let request = requests.first().unwrap();
        assert_eq!(request.cwd, Path::new("/work/project"));
        let [v1::McpServer::Stdio(server)] = request.mcp_servers.as_slice() else {
            panic!("expected one stdio server, got {:?}", request.mcp_servers);
        };
        assert_eq!(server.name, "naves");
        assert_eq!(server.command, Path::new("/usr/bin/naves"));
        assert_eq!(server.args, ["mcp", "--attach", "the-endpoint"]);
        assert_eq!(server.env.len(), 1);
        assert_eq!(server.env[0].name, "NAVES_MCP_TOKEN");
        assert_eq!(server.env[0].value, "the-token");
    }

    #[tokio::test]
    async fn without_editor_access_the_list_is_empty() {
        let (mut h, requests) = in_process(false, None);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        assert_eq!(requests.lock().unwrap()[0].mcp_servers.len(), 0);
        assert!(h.seen.contains(&Event::Note(NO_EDITOR_NOTE.into())));
    }

    #[tokio::test]
    async fn a_new_chat_opens_another_session() {
        let (mut h, requests) = in_process(false, Some(mcp()));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.client.send(Command::NewChat);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        assert_eq!(requests.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_command_sent_while_the_session_opens_is_kept() {
        // the agent answers `session/new` only when the test releases it
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let (end, requests) = fake_agent(false, Some(Arc::clone(&gate)));
        let (notify, wake) = Harness::waker();
        let client = AgentClient::start_in_process(
            &Handle::current(),
            tokio::io::split(end),
            Path::new("/work/project"),
            None,
            NO_EDITOR_NOTE,
            Vec::new(),
            wake,
        );
        let mut h = Harness::new(client, notify);
        h.until(|e| matches!(e, Event::Started { .. })).await;
        h.client.send(Command::NewChat);
        gate.add_permits(2);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        // the NewChat that came in while the first session was opening is replayed afterwards
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        assert_eq!(requests.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_login_request_lists_the_methods() {
        let (mut h, _) = in_process(true, Some(mcp()));
        let event = h.until(|e| matches!(e, Event::AuthNeeded(_))).await;
        assert_eq!(
            event,
            Event::AuthNeeded(vec![AuthMethodView {
                id: "key".into(),
                name: "API key".into(),
                description: None
            }])
        );
        assert!(!h.seen.contains(&Event::State(AgentState::Ready)));
    }

    #[test]
    fn the_entry_does_not_show_its_secrets() {
        let text = format!("{:?}", mcp());
        assert!(!text.contains("the-token"), "{text}");
        assert!(!text.contains("the-endpoint"), "{text}");
    }

    #[tokio::test]
    async fn a_child_that_will_not_leave_is_killed() {
        // `tokio::time::pause` would also skip the wait for the child's pipes; a short real deadline instead
        let (mut h, end, _dir) = child(
            &["ignore-stdin-close"],
            Some(mcp()),
            Duration::from_millis(300),
        );
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.client.send(Command::Stop);
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
        let end = end.await.unwrap();
        // killed: it did not leave by itself with code 0
        assert!(end.status.is_some_and(|s| !s.success()), "{:?}", end.status);
    }

    /// Whether the process exists (a zombie that nobody has reaped yet counts, so callers poll).
    #[cfg(unix)]
    fn alive(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    /// Waits until the process is gone, up to a generous deadline.
    #[cfg(unix)]
    async fn gone(pid: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while alive(pid) {
            assert!(
                std::time::Instant::now() < deadline,
                "process {pid} is still there"
            );
            tokio::task::yield_now().await;
        }
    }

    /// An agent that starts a program of its own and stays when its standard input closes.
    #[cfg(unix)]
    fn with_grandchild(
        kill_after: Duration,
    ) -> (
        Harness,
        oneshot::Receiver<ChildEnd>,
        PathBuf,
        tempfile::TempDir,
    ) {
        let files = tempfile::tempdir().unwrap();
        let pid_file = files.path().join("pid");
        let script = pid_file.to_string_lossy().into_owned();
        let (h, end, _dir) = child(&["with-grandchild", &script], Some(mcp()), kill_after);
        (h, end, pid_file, files)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_programs_the_agent_started_are_killed_with_it() {
        let (mut h, end, pid_file, _files) = with_grandchild(Duration::from_millis(300));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        assert!(alive(&pid), "the program the agent started is not running");
        h.client.send(Command::Stop);
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
        end.await.unwrap();
        gone(&pid).await;
    }

    /// Dropping the client at the end of the editor must not leave the agent running: the runtime goes away right
    /// after, so the agent is ended before the drop returns, and the drop does not wait for long.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dropping_the_client_ends_a_stubborn_agent_and_what_it_started() {
        let (mut h, _end, pid_file, _files) = with_grandchild(Duration::from_secs(60));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        assert!(alive(&pid), "the program the agent started is not running");
        let started = std::time::Instant::now();
        drop(h.client);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the drop waited {:?}",
            started.elapsed()
        );
        gone(&pid).await;
    }

    /// Only the agents that are gone leave the list; one that is still leaving stays, so that the editor's exit
    /// can still end it.
    #[test]
    fn prune_keeps_the_agents_still_leaving() {
        let (alive_tx, alive) = mpsc::channel::<()>();
        let (gone_tx, gone) = mpsc::channel::<()>();
        drop(gone_tx);
        let mut list = vec![
            Stopping {
                ending: Some(Ending {
                    leader: None,
                    over: alive,
                }),
            },
            Stopping {
                ending: Some(Ending {
                    leader: None,
                    over: gone,
                }),
            },
        ];
        Stopping::prune(&mut list);
        assert_eq!(list.len(), 1);
        assert!(!list[0].is_over());
        drop(alive_tx);
        Stopping::prune(&mut list);
        assert!(list.is_empty());
    }

    /// Stopping an agent from the chat must not hold up the frame: the grace runs in the session's own task.
    #[tokio::test]
    async fn stop_returns_at_once_and_keeps_the_grace() {
        // `tokio::time::pause` would also skip the wait for the child's pipes; a short real grace instead
        let kill_after = Duration::from_secs(1);
        let (mut h, end, _dir) = child(&["ignore-stdin-close"], Some(mcp()), kill_after);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        let started = std::time::Instant::now();
        let mut stopping = h.client.stop();
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "stop() waited {:?}",
            started.elapsed()
        );
        assert!(
            !stopping.is_over(),
            "the agent was ended at once, not after a grace"
        );
        let deadline = std::time::Instant::now() + DEADLINE;
        while !stopping.is_over() {
            assert!(
                std::time::Instant::now() < deadline,
                "the agent did not end within the deadline"
            );
            tokio::task::yield_now().await;
        }
        // the child ignores its closed standard input: it was killed, and only after the grace
        assert!(
            started.elapsed() >= kill_after / 2,
            "the grace was cut short: {:?}",
            started.elapsed()
        );
        let end = tokio::time::timeout(Duration::from_secs(5), end)
            .await
            .expect("the end of the child was not reported")
            .unwrap();
        assert!(end.status.is_some_and(|s| !s.success()), "{:?}", end.status);
    }

    /// Stop (or dropping the client) while the agent never answers must end the child at once, not after the
    /// 30 s of the request deadline.
    async fn a_hung_start_ends(script: &str, ready_first: bool, drop_client: bool) {
        let (mut h, end, _dir) = child(&[script], Some(mcp()), Duration::from_millis(300));
        if ready_first {
            h.until(|e| matches!(e, Event::Started { .. })).await;
        } else {
            h.until(|e| *e == Event::State(AgentState::Starting)).await;
        }
        if drop_client {
            drop(h.client);
        } else {
            h.client.send(Command::Stop);
        }
        let end = tokio::time::timeout(Duration::from_secs(5), end)
            .await
            .expect("the child was still there 5 s after Stop")
            .unwrap();
        assert!(end.status.is_some_and(|s| !s.success()), "{:?}", end.status);
    }

    #[tokio::test]
    async fn stop_ends_an_agent_that_never_answers_initialize() {
        a_hung_start_ends("hang-on-init", false, false).await;
    }

    #[tokio::test]
    async fn dropping_ends_an_agent_that_never_answers_initialize() {
        a_hung_start_ends("hang-on-init", false, true).await;
    }

    #[tokio::test]
    async fn stop_ends_an_agent_that_never_answers_session_new() {
        a_hung_start_ends("hang-on-session", true, false).await;
    }

    #[tokio::test]
    async fn dropping_ends_an_agent_that_never_answers_session_new() {
        a_hung_start_ends("hang-on-session", true, true).await;
    }

    #[tokio::test]
    async fn probe_reports_name_and_version() {
        let dir = tempfile::tempdir().unwrap();
        let answer = AgentClient::probe(&Handle::current(), &command(&[]), dir.path()).await;
        assert_eq!(
            answer,
            Ok(("fake-acp-agent".to_string(), Some("1.2.3".to_string())))
        );
        // no conversation is opened: the probe ends the agent after `initialize`
        let answer = AgentClient::probe(&Handle::current(), &command(&[]), dir.path()).await;
        assert!(answer.is_ok(), "{answer:?}");
    }

    #[tokio::test]
    async fn probe_names_a_missing_program() {
        let dir = tempfile::tempdir().unwrap();
        let missing = AgentCommand {
            id: "none".into(),
            name: "None".into(),
            command: "no-such-agent".into(),
            args: Vec::new(),
            chosen: BTreeMap::default(),
            models: Vec::new(),
        };
        assert_eq!(
            AgentClient::probe(&Handle::current(), &missing, dir.path()).await,
            Err("Cannot start no-such-agent: the program was not found. Set its path in Settings → Agent."
                .to_string())
        );
    }

    #[tokio::test]
    async fn probe_says_when_the_agent_ends_first() {
        let dir = tempfile::tempdir().unwrap();
        let answer = AgentClient::probe(
            &Handle::current(),
            &command(&["exit-after-init", "3"]),
            dir.path(),
        )
        .await;
        assert!(
            matches!(&answer, Err(text) if text.contains("ended")),
            "{answer:?}"
        );
    }

    #[tokio::test]
    async fn a_child_that_dies_is_reported() {
        let (mut h, _end, _dir) = child(&["exit-after-init", "3"], None, KILL_AFTER);
        let exited = h.until(|e| matches!(e, Event::Exited { .. })).await;
        let Event::Exited { stderr_tail } = exited else {
            unreachable!()
        };
        assert!(stderr_tail.contains("oops"), "{stderr_tail}");
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
    }

    #[tokio::test]
    async fn the_agents_standard_error_never_holds_the_secrets() {
        // the fake agent prints the MCP entry it was given
        let (mut h, end, _dir) = child(&[], Some(mcp()), Duration::from_secs(60));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.client.send(Command::Stop);
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
        let tail = end.await.unwrap().stderr_tail;
        assert!(tail.contains("\"name\":\"naves\""), "{tail}");
        assert!(tail.contains(REDACTED), "{tail}");
        assert!(!tail.contains("the-token"), "{tail}");
        assert!(!tail.contains("the-endpoint"), "{tail}");
    }

    #[test]
    fn a_secret_split_over_chunks_is_still_hidden() {
        let secrets = ["the-token".to_owned(), "the-endpoint".to_owned()];
        let mut redactor = Redactor::new(&secrets);
        let mut out = Vec::new();
        for chunk in ["a the-to", "ken and the-end", "point\n", "the-t"] {
            out.extend(redactor.feed(chunk.as_bytes()));
        }
        // what looked like the start of a secret is let go when it turns out to be something else
        out.extend(redactor.feed(b"ea"));
        out.extend(redactor.finish());
        assert_eq!(String::from_utf8(out).unwrap(), "a … and …\nthe-tea");
    }

    #[test]
    fn a_json_escaped_secret_is_hidden() {
        // the Windows pipe name of the editor's endpoint, as an agent's JSON log prints it
        let secret = r"\\.\pipe\naves-0123abcd".to_owned();
        let json = serde_json::to_string(&secret).unwrap();
        let escaped = json
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
            .expect("a JSON string is quoted");
        assert_ne!(escaped, secret, "the escaping changes the secret");
        let mut redactor = Redactor::new(&[secret]);
        let mut out = Vec::new();
        // split inside the escaped pipe name: its start waits for the rest
        let (head, tail) = escaped.split_at(escaped.len() - 8);
        out.extend(redactor.feed(format!("{{\"endpoint\":\"{head}").as_bytes()));
        out.extend(redactor.feed(format!("{tail}\"}}").as_bytes()));
        out.extend(redactor.finish());
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains("naves-0123abcd"), "{text}");
        assert_eq!(text, format!("{{\"endpoint\":\"{REDACTED}\"}}"));
    }

    #[test]
    fn only_the_endpoint_after_attach_is_a_secret() {
        let mut entry = mcp();
        entry.args = vec!["mcp".into(), "--attach".into(), "/run/x.sock".into()];
        assert_eq!(entry.secrets(), ["the-token", "/run/x.sock"]);
        entry.args = vec!["mcp".into(), "--attach".into()];
        assert_eq!(entry.secrets(), ["the-token"]);
    }

    #[tokio::test]
    async fn the_real_child_gets_the_folder() {
        // a generous deadline: the child leaves by itself, and a slow machine must not turn that into a kill
        let (mut h, end, dir) = child(&[], Some(mcp()), Duration::from_secs(60));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.client.send(Command::Stop);
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
        let end = end.await.unwrap();
        // it left by itself when its standard input closed
        assert!(end.status.is_some_and(|s| s.success()), "{:?}", end.status);
        // On Windows `canonicalize` adds `\\?\` and expands short names; the client sends the path as it is.
        let cwd = if cfg!(windows) {
            dir.path().to_path_buf()
        } else {
            dir.path().canonicalize().unwrap()
        };
        assert!(
            end.stderr_tail.contains(&format!("cwd={}", cwd.display())),
            "{}",
            end.stderr_tail
        );
        assert!(
            end.stderr_tail.contains("\"name\":\"naves\""),
            "{}",
            end.stderr_tail
        );
        assert!(!h.seen.iter().any(|e| matches!(e, Event::Exited { .. })));
    }

    // ---- prompts, streamed updates, questions, cancel, login ----

    /// A client with the fake agent, ready for a prompt.
    async fn ready(script: Script) -> (Harness, Seen) {
        let (mut h, seen) = in_process_with(script, None);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        (h, seen)
    }

    fn prompt(text: &str) -> Command {
        Command::Prompt {
            text: text.into(),
            context: "the context".into(),
            earlier: String::new(),
        }
    }

    /// A prompt that carries the conversation the user had with another agent (spec 5.9).
    fn carried(text: &str) -> Command {
        Command::Prompt {
            text: text.into(),
            context: "the context".into(),
            earlier: "the earlier conversation".into(),
        }
    }

    /// The text of the events of one message, in order.
    fn text_of(events: &[Event]) -> String {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_streamed_answer_arrives_in_order() {
        let updates = vec![chunk("Hel"), chunk("lo, "), chunk("world")];
        let (mut h, _) = ready(Script::new(Mode::Updates(updates))).await;
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        assert_eq!(text_of(&h.seen), "Hello, world");
        let ids: std::collections::BTreeSet<u64> = h
            .seen
            .iter()
            .filter_map(|e| match e {
                Event::Text { message, .. } => Some(*message),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), 1, "one message id for the three chunks");
        let working = h
            .seen
            .iter()
            .position(|e| *e == Event::State(AgentState::Working))
            .unwrap();
        let first = h
            .seen
            .iter()
            .position(|e| matches!(e, Event::Text { .. }))
            .unwrap();
        assert!(working < first);
        assert_eq!(
            h.seen.last(),
            Some(&Event::TurnEnded {
                stop: "end_turn".into()
            })
        );
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
    }

    #[tokio::test]
    async fn a_prompt_sent_at_once_is_kept() {
        let (mut h, _) = in_process_with(Script::new(Mode::Updates(vec![chunk("ok")])), None);
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        assert_eq!(text_of(&h.seen), "ok");
    }

    /// An agent that floods: `count` messages of 1 MiB each, every one with an id of its own.
    fn flood(count: usize) -> Script {
        let updates = (0..count)
            .map(|i| {
                v1::SessionUpdate::AgentMessageChunk(
                    v1::ContentChunk::new("x".repeat(1024 * 1024).into())
                        .message_id(v1::MessageId::new(format!("m{i}"))),
                )
            })
            .collect();
        Script::new(Mode::Updates(updates))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_that_floods_is_held_back_until_the_gui_reads() {
        let count = 3 * QUEUE_CAP / (1024 * 1024);
        let (mut h, _) = in_process_with(flood(count), None);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.client.send(prompt("go"));
        // the GUI does not read: the queue fills up to the limit and stays there
        let budget = Arc::clone(&h.client.budget);
        let queued = move || budget.queued.load(Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(60);
        while queued() < QUEUE_CAP {
            assert!(Instant::now() < deadline, "the queue never filled");
            tokio::task::yield_now().await;
        }
        // it stays there while the agent has plenty left to send: watch for a while, and fail at once if it grows
        let watch = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < watch {
            // soft by the message that crossed the limit (and the one already on its way)
            assert!(
                queued() <= QUEUE_CAP + 3 * 1024 * 1024,
                "{} bytes are queued",
                queued()
            );
            tokio::task::yield_now().await;
        }
        // reading lets the agent go on, and nothing is lost
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        let texts = h
            .seen
            .iter()
            .filter(|e| matches!(e, Event::Text { .. }))
            .count();
        assert_eq!(texts, count);
    }

    #[tokio::test]
    async fn a_dropped_client_does_not_hold_a_waiting_handler() {
        let (notify, wake) = Harness::waker();
        let _ = notify;
        let (client, session, _commands) = AgentClient::channels(
            wake,
            Path::new("/work/project"),
            None,
            NO_EDITOR_NOTE,
            Vec::new(),
            "fake".to_owned(),
            false,
        );
        for _ in 0..=QUEUE_CAP / (1024 * 1024) {
            session.emit.emit(Event::Note("x".repeat(1024 * 1024)));
        }
        let mut waiting = Box::pin(session.emit.room());
        assert!(futures::poll!(waiting.as_mut()).is_pending());
        drop(client);
        waiting.await;
    }

    #[tokio::test]
    async fn the_context_goes_before_the_text() {
        let (mut h, seen) = ready(Script::new(Mode::Updates(Vec::new()))).await;
        h.client.send(prompt("the question"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        let prompts = seen.prompts.lock().unwrap();
        let request = prompts.first().unwrap();
        assert_eq!(request.session_id.to_string(), "s1");
        let blocks = serde_json::to_value(&request.prompt).unwrap();
        assert_eq!(
            blocks,
            serde_json::json!([
                {"type": "text", "text": "the context"},
                {"type": "text", "text": "the question"},
            ])
        );
    }

    /// The text blocks of a prompt, as JSON: what goes on the wire, in order.
    fn blocks(request: &v1::PromptRequest) -> serde_json::Value {
        serde_json::to_value(&request.prompt).unwrap()
    }

    #[tokio::test]
    async fn an_agent_that_takes_a_system_prompt_gets_the_guide_there() {
        let mut script = Script::new(Mode::Quiet);
        script.system_prompt = true;
        let (mut h, seen) = in_process_with(script, Some(mcp()));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        let system_prompt = seen.sessions.lock().unwrap()[0]
            .system_prompt
            .clone()
            .expect("the guide as the system prompt of the session");
        assert_eq!(
            serde_json::to_value(&system_prompt).unwrap(),
            serde_json::json!({
                "mode": "append",
                "content": [{"type": "text", "text": "the guide"}],
            })
        );
        // the guide is the agent's already: the first message goes without it
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        let prompts = seen.prompts.lock().unwrap();
        assert_eq!(
            blocks(&prompts[0]),
            serde_json::json!([
                {"type": "text", "text": "the context"},
                {"type": "text", "text": "hi"},
            ])
        );
    }

    #[tokio::test]
    async fn an_agent_that_takes_no_system_prompt_gets_the_guide_with_the_first_message() {
        let (mut h, seen) = in_process_with(Script::new(Mode::Quiet), Some(mcp()));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        // the protocol forbids sending it to an agent that does not advertise it
        assert!(seen.sessions.lock().unwrap()[0].system_prompt.is_none());
        h.client.send(prompt("first"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.client.send(prompt("second"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        {
            let prompts = seen.prompts.lock().unwrap();
            assert_eq!(prompts.len(), 2);
            assert_eq!(
                blocks(&prompts[0]),
                serde_json::json!([
                    {"type": "text", "text": "the guide"},
                    {"type": "text", "text": "the context"},
                    {"type": "text", "text": "first"},
                ])
            );
            assert_eq!(
                blocks(&prompts[1]),
                serde_json::json!([
                    {"type": "text", "text": "the context"},
                    {"type": "text", "text": "second"},
                ])
            );
        }
        // the next conversation is told again
        h.client.send(Command::NewChat);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.client.send(prompt("third"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        let prompts = seen.prompts.lock().unwrap();
        assert_eq!(
            blocks(&prompts[2]),
            serde_json::json!([
                {"type": "text", "text": "the guide"},
                {"type": "text", "text": "the context"},
                {"type": "text", "text": "third"},
            ])
        );
    }

    #[tokio::test]
    async fn the_carried_conversation_goes_after_the_guide_and_before_the_context() {
        let (mut h, seen) = in_process_with(Script::new(Mode::Quiet), Some(mcp()));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        // the first prompt of the conversation owes the guide, and carries the conversation of the agent before
        h.client.send(carried("first"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        // the message after it carries no block again
        h.client.send(prompt("second"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        let prompts = seen.prompts.lock().unwrap();
        assert_eq!(prompts.len(), 2);
        assert_eq!(
            blocks(&prompts[0]),
            serde_json::json!([
                {"type": "text", "text": "the guide"},
                {"type": "text", "text": "the earlier conversation"},
                {"type": "text", "text": "the context"},
                {"type": "text", "text": "first"},
            ])
        );
        assert_eq!(
            blocks(&prompts[1]),
            serde_json::json!([
                {"type": "text", "text": "the context"},
                {"type": "text", "text": "second"},
            ])
        );
    }

    #[tokio::test]
    async fn without_the_editor_the_agent_is_not_told_the_guide() {
        let mut script = Script::new(Mode::Quiet);
        script.system_prompt = true;
        let (mut h, seen) = in_process_with(script, None);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        assert!(seen.sessions.lock().unwrap()[0].system_prompt.is_none());
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        let prompts = seen.prompts.lock().unwrap();
        assert_eq!(
            blocks(&prompts[0]),
            serde_json::json!([
                {"type": "text", "text": "the context"},
                {"type": "text", "text": "hi"},
            ])
        );
    }

    /// One choice of a select.
    fn choice(value: &str, name: &str) -> v1::SessionConfigSelectOption {
        v1::SessionConfigSelectOption::new(value.to_owned(), name.to_owned())
    }

    /// The settings `vibe-acp` 3.1.5 answers `session/new` with (spec 5.9).
    fn vibe_options() -> Vec<v1::SessionConfigOption> {
        use v1::SessionConfigOptionCategory as Category;
        vec![
            v1::SessionConfigOption::select(
                "mode",
                "Mode",
                "accept_edits",
                vec![
                    choice("ask", "Ask"),
                    choice("accept_edits", "Accept Edits"),
                    choice("smart_approve", "Smart Approve"),
                    choice("auto_approve", "Auto Approve"),
                ],
            )
            .category(Some(Category::Mode)),
            v1::SessionConfigOption::select(
                "model",
                "Model",
                "mistral-large-4",
                vec![
                    choice("mistral-large-4", "Mistral Large 4"),
                    choice("zai-glm-5-3", "GLM 5.3"),
                    choice("zai-glm-5-3-flash", "GLM 5.3 Flash"),
                    choice("deepseek-v4-1-flash", "DeepSeek V4.1 Flash"),
                ],
            )
            .category(Some(Category::Model)),
            v1::SessionConfigOption::select(
                "thinking",
                "Thinking",
                "high",
                vec![
                    choice("off", "Off"),
                    choice("low", "Low"),
                    choice("high", "High"),
                    choice("max", "Max"),
                ],
            )
            .category(Some(Category::Other("thinking".to_owned()))),
        ]
    }

    /// `options` with the value of `id` at `value`: what a change answers with.
    fn with_current(
        mut options: Vec<v1::SessionConfigOption>,
        id: &str,
        value: &str,
    ) -> Vec<v1::SessionConfigOption> {
        for option in &mut options {
            if option.id.to_string() == id
                && let v1::SessionConfigKind::Select(select) = &option.kind
            {
                option.kind = v1::SessionConfigKind::Select(v1::SessionConfigSelect::new(
                    value.to_owned(),
                    select.options.clone(),
                ));
            }
        }
        options
    }

    /// The list of an `Event::Settings`.
    fn settings_of(event: &Event) -> &[SettingView] {
        match event {
            Event::Settings(list) => list,
            other => panic!("not the agent's settings: {other:?}"),
        }
    }

    /// The ids the fake agent was asked to change, in the order it was asked.
    fn changed_ids(seen: &Seen) -> Vec<String> {
        seen.sets
            .lock()
            .unwrap()
            .iter()
            .map(|set| set.config_id.to_string())
            .collect()
    }

    #[tokio::test]
    async fn the_agents_settings_are_reported() {
        let mut script = Script::new(Mode::Quiet);
        script.options = vibe_options();
        let (mut h, _) = in_process_with(script, Some(mcp()));
        let event = h.until(|e| matches!(e, Event::Settings(_))).await;
        let list = settings_of(&event);
        // the kinds, in the agent's order
        assert_eq!(
            list.iter().map(|s| s.kind).collect::<Vec<_>>(),
            [SettingKind::Mode, SettingKind::Model, SettingKind::Thinking]
        );
        assert_eq!(
            list.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["mode", "model", "thinking"]
        );
        // the agent's name for it, its current value and its choices
        assert_eq!(list[1].name, "Model");
        let SettingValue::Select { current, choices } = &list[1].value else {
            panic!("the model is not a select");
        };
        assert_eq!(current, "mistral-large-4");
        assert_eq!(
            choices.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(),
            [
                "mistral-large-4",
                "zai-glm-5-3",
                "zai-glm-5-3-flash",
                "deepseek-v4-1-flash"
            ]
        );
        assert_eq!(choices[1].name, "GLM 5.3");
        assert!(choices.iter().all(|c| c.group.is_none()));
    }

    #[tokio::test]
    async fn a_setting_is_changed() {
        let mut script = Script::new(Mode::Quiet);
        script.options = vibe_options();
        script.set_reply = Some(with_current(vibe_options(), "model", "zai-glm-5-3"));
        let (mut h, seen) = in_process_with(script, Some(mcp()));
        h.until(|e| matches!(e, Event::Settings(_))).await;
        h.client.send(Command::SetSetting {
            id: "model".into(),
            value: Chosen::Value("zai-glm-5-3".into()),
        });
        // the list of its answer is what the menus show
        let event = h.until(|e| matches!(e, Event::Settings(_))).await;
        let SettingValue::Select { current, .. } = &settings_of(&event)[1].value else {
            panic!("the model is not a select");
        };
        assert_eq!(current, "zai-glm-5-3");
        // and the agent was asked with the option's id and the value
        let sets = seen.sets.lock().unwrap().clone();
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].config_id.to_string(), "model");
        assert_eq!(
            sets[0].value,
            v1::SessionConfigOptionValue::value_id("zai-glm-5-3")
        );
    }

    #[test]
    fn a_toggle_goes_to_the_agent_as_a_boolean() {
        assert_eq!(
            serde_json::to_value(protocol_value(&Chosen::Toggle(true))).unwrap(),
            serde_json::json!({"type": "boolean", "value": true})
        );
        assert_eq!(
            serde_json::to_value(protocol_value(&Chosen::Value("high".into()))).unwrap(),
            serde_json::json!({"value": "high"})
        );
    }

    #[tokio::test]
    async fn a_refused_setting_is_a_note_and_the_session_goes_on() {
        let mut script = Script::new(Mode::Quiet);
        script.options = vibe_options();
        script.set_refuses = Some("the model is gone");
        let (mut h, _) = in_process_with(script, Some(mcp()));
        h.until(|e| matches!(e, Event::Settings(_))).await;
        h.client.send(Command::SetSetting {
            id: "model".into(),
            value: Chosen::Value("gone".into()),
        });
        let refused = h.until(|e| matches!(e, Event::SettingRefused(_))).await;
        assert_eq!(
            refused,
            Event::SettingRefused("Internal error: the model is gone".into())
        );
        // the session goes on
        h.client.send(prompt("still there?"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
    }

    #[tokio::test]
    async fn a_setting_update_of_the_agent_is_reported() {
        let update = v1::SessionUpdate::ConfigOptionUpdate(v1::ConfigOptionUpdate::new(
            with_current(vibe_options(), "thinking", "max"),
        ));
        let (mut h, seen) = ready(Script::new(Mode::Updates(vec![update]))).await;
        h.client.send(prompt("think harder"));
        let event = h.until(|e| matches!(e, Event::Settings(_))).await;
        let list = settings_of(&event);
        assert_eq!(list[2].id, "thinking");
        let SettingValue::Select { current, .. } = &list[2].value else {
            panic!("the thinking level is not a select");
        };
        assert_eq!(current, "max");
        // nothing was changed: the agent said it itself
        assert_eq!(changed_ids(&seen), Vec::<String>::new());
    }

    #[tokio::test]
    async fn remembered_values_are_sent_model_first() {
        let mut script = Script::new(Mode::Quiet);
        script.options = vibe_options();
        let chosen = vec![
            ("thinking".to_owned(), Chosen::Value("low".to_owned())),
            ("model".to_owned(), Chosen::Value("zai-glm-5-3".to_owned())),
            ("mode".to_owned(), Chosen::Value("auto_approve".to_owned())),
        ];
        let (mut h, seen) = in_process_with_chosen(script, Some(mcp()), chosen);
        // the first message is sent while the session is still opening: the values go out before it
        h.client.send(prompt("first"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        assert_eq!(
            seen.log.lock().unwrap().clone(),
            ["set", "set", "set", "prompt"]
        );
        // the model first, then the rest in the agent's order
        assert_eq!(changed_ids(&seen), ["model", "mode", "thinking"]);
        // and nothing was refused
        assert!(!h.seen.iter().any(|e| matches!(e, Event::Note(_))));
    }

    #[tokio::test]
    async fn a_remembered_value_the_agent_no_longer_offers_is_skipped() {
        let mut script = Script::new(Mode::Quiet);
        script.options = vibe_options();
        let chosen = vec![
            (
                "model".to_owned(),
                Chosen::Value("claude-opus-5-5".to_owned()),
            ),
            ("thinking".to_owned(), Chosen::Value("low".to_owned())),
            ("gone".to_owned(), Chosen::Value("whatever".to_owned())),
        ];
        let (mut h, seen) = in_process_with_chosen(script, Some(mcp()), chosen);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        // the option it does not have and the value it does not offer are left alone, without a note
        assert_eq!(changed_ids(&seen), ["thinking"]);
        assert!(!h.seen.iter().any(|e| matches!(e, Event::Note(_))));
    }

    #[tokio::test]
    async fn a_setting_during_a_turn_waits_for_the_turn() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let mut script = Script::new(Mode::Quiet);
        script.options = vibe_options();
        script.prompt_gate = Some(Arc::clone(&gate));
        let (mut h, seen) = in_process_with(script, Some(mcp()));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.client.send(prompt("a long question"));
        h.until(|e| *e == Event::State(AgentState::Working)).await;
        h.client.send(Command::SetSetting {
            id: "thinking".into(),
            value: Chosen::Value("max".into()),
        });
        gate.add_permits(1);
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| matches!(e, Event::Settings(_))).await;
        // the turn came first
        assert_eq!(seen.log.lock().unwrap().clone(), ["prompt", "set"]);
        assert_eq!(changed_ids(&seen), ["thinking"]);
    }

    #[tokio::test]
    async fn a_setting_before_the_session_is_open_waits_for_it() {
        // the agent answers `session/new` only when the test releases it
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let mut script = Script::new(Mode::Quiet);
        script.options = vibe_options();
        script.gate = Some(Arc::clone(&gate));
        let (mut h, seen) = in_process_with(script, Some(mcp()));
        h.until(|e| *e == Event::State(AgentState::Starting)).await;
        h.client.send(Command::SetSetting {
            id: "model".into(),
            value: Chosen::Value("zai-glm-5-3".into()),
        });
        gate.add_permits(1);
        // the session's own list, then the one its answer brings
        h.until(|e| matches!(e, Event::Settings(_))).await;
        h.until(|e| matches!(e, Event::Settings(_))).await;
        assert_eq!(changed_ids(&seen), ["model"]);
    }

    #[test]
    fn hostile_settings_do_not_panic() {
        // 10 000 options: 16 are kept
        let many: Vec<v1::SessionConfigOption> = (0..10_000)
            .map(|i| {
                v1::SessionConfigOption::boolean(format!("o{i}"), format!("Option {i}"), false)
            })
            .collect();
        assert_eq!(settings(&many).len(), MAX_OPTIONS);

        // 10 000 choices: 128 are kept
        let choices: Vec<v1::SessionConfigSelectOption> = (0..10_000)
            .map(|i| v1::SessionConfigSelectOption::new(format!("v{i}"), format!("Choice {i}")))
            .collect();
        let option = v1::SessionConfigOption::select("model", "Model", "v0", choices);
        let view = settings(std::slice::from_ref(&option));
        let SettingValue::Select { choices, .. } = &view[0].value else {
            panic!("the model is not a select");
        };
        assert_eq!(choices.len(), MAX_CHOICES);

        // an id and a name over the limit are cut like every other short text
        let long = "x".repeat(MAX_SHORT * 2);
        // an id that would have to be cut is dropped: sent back cut, it would name nothing
        let view = settings(&[
            v1::SessionConfigOption::boolean(long.clone(), "too long", true),
            v1::SessionConfigOption::boolean("fast", long, true),
        ]);
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].id, "fast");
        assert!(view[0].name.ends_with('…'));
        assert_eq!(view[0].value, SettingValue::Toggle(true));

        // a current value that is not among the choices stays the current value
        let view = settings(&[v1::SessionConfigOption::select(
            "model",
            "Model",
            "gone",
            vec![choice("a", "A")],
        )]);
        let SettingValue::Select { current, choices } = &view[0].value else {
            panic!("the model is not a select");
        };
        assert_eq!(current, "gone");
        assert_eq!(choices.len(), 1);

        // grouped choices are flattened, and an empty group shows nothing
        let groups = vec![
            v1::SessionConfigSelectGroup::new("g1", "Fast", vec![choice("a", "A")]),
            v1::SessionConfigSelectGroup::new("g2", "Nothing", Vec::new()),
            v1::SessionConfigSelectGroup::new("g3", "Slow", vec![choice("b", "B")]),
        ];
        let view = settings(&[v1::SessionConfigOption::select(
            "model", "Model", "a", groups,
        )]);
        let SettingValue::Select { choices, .. } = &view[0].value else {
            panic!("the model is not a select");
        };
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].group.as_deref(), Some("Fast"));
        assert_eq!(choices[1].value, "b");
        assert_eq!(choices[1].group.as_deref(), Some("Slow"));

        // an empty id names nothing and is dropped; an empty name is kept as it is
        let view = settings(&[
            v1::SessionConfigOption::select("", "Nameless id", "v", vec![choice("v", "V")]),
            v1::SessionConfigOption::select(
                "z",
                "",
                "v",
                vec![choice("v", "V"), choice("", "Empty")],
            ),
        ]);
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].id, "z");
        assert_eq!(view[0].name, "");
        assert_eq!(view[0].kind, SettingKind::Other);
        let SettingValue::Select { choices, .. } = &view[0].value else {
            panic!("a select");
        };
        assert_eq!(choices.len(), 1, "a choice with an empty value is left out");

        // the kind comes from the category first, then from the id
        let none = Vec::<v1::SessionConfigSelectOption>::new();
        let view = settings(&[
            v1::SessionConfigOption::select("effort", "Effort", "high", none.clone()),
            v1::SessionConfigOption::select("x", "X", "a", none.clone())
                .category(Some(v1::SessionConfigOptionCategory::ThoughtLevel)),
            v1::SessionConfigOption::select("y", "Y", "a", none)
                .category(Some(v1::SessionConfigOptionCategory::ModelConfig)),
        ]);
        assert_eq!(view[0].kind, SettingKind::Thinking);
        assert_eq!(view[1].kind, SettingKind::Thinking);
        assert_eq!(view[2].kind, SettingKind::Other);
    }

    fn tool_updates() -> Vec<v1::SessionUpdate> {
        use v1::{ToolCallContent, ToolCallStatus, ToolCallUpdateFields, ToolKind};
        vec![
            v1::SessionUpdate::ToolCall(
                v1::ToolCall::new("t1", "Edit the file")
                    .kind(ToolKind::Edit)
                    .status(ToolCallStatus::InProgress),
            ),
            v1::SessionUpdate::ToolCallUpdate(v1::ToolCallUpdate::new(
                "t1",
                ToolCallUpdateFields::new()
                    .status(ToolCallStatus::Completed)
                    .content(vec![
                        ToolCallContent::Diff(
                            v1::Diff::new("/work/a.txt", "new text").old_text("old text"),
                        ),
                        ToolCallContent::from("done"),
                        ToolCallContent::from(v1::ContentBlock::Image(v1::ImageContent::new(
                            "AQID",
                            "image/png",
                        ))),
                    ]),
            )),
            v1::SessionUpdate::Plan(v1::Plan::new(vec![
                v1::PlanEntry::new(
                    "Read the file",
                    v1::PlanEntryPriority::High,
                    v1::PlanEntryStatus::Completed,
                ),
                v1::PlanEntry::new(
                    "Change it",
                    v1::PlanEntryPriority::Low,
                    v1::PlanEntryStatus::InProgress,
                ),
            ])),
        ]
    }

    #[tokio::test]
    async fn tool_calls_and_plans_become_events() {
        let (mut h, _) = ready(Script::new(Mode::Updates(tool_updates()))).await;
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        let calls: Vec<&ToolCallView> = h
            .seen
            .iter()
            .filter_map(|e| match e {
                Event::ToolCall(call) => Some(call),
                _ => None,
            })
            .collect();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0],
            &ToolCallView {
                id: "t1".into(),
                title: "Edit the file".into(),
                kind: "edit".into(),
                status: "in_progress".into(),
                content: Vec::new(),
            }
        );
        // the update keeps the title and the kind of the call
        assert_eq!(
            calls[1],
            &ToolCallView {
                id: "t1".into(),
                title: "Edit the file".into(),
                kind: "edit".into(),
                status: "completed".into(),
                content: vec![
                    ToolContentView::Diff {
                        path: "/work/a.txt".into(),
                        old: Some("old text".into()),
                        new: "new text".into(),
                        cut: false,
                    },
                    ToolContentView::Text("done".into()),
                    ToolContentView::Image {
                        mime: "image/png".into(),
                        bytes: vec![1, 2, 3]
                    },
                ],
            }
        );
        assert!(h.seen.contains(&Event::Plan(vec![
            PlanStep {
                text: "Read the file".into(),
                status: "completed".into()
            },
            PlanStep {
                text: "Change it".into(),
                status: "in_progress".into()
            },
        ])));
    }

    #[tokio::test]
    async fn a_cut_diff_says_so() {
        let updates = vec![
            v1::SessionUpdate::ToolCall(v1::ToolCall::new("t1", "Write").content(vec![
                v1::ToolCallContent::Diff(v1::Diff::new("/work/big.txt", "n".repeat(2 * MAX_TEXT))),
            ])),
            v1::SessionUpdate::ToolCall(v1::ToolCall::new("t2", "Write").content(vec![
                v1::ToolCallContent::Diff(
                    v1::Diff::new("/work/small.txt", "new text").old_text("old text"),
                ),
            ])),
        ];
        let (mut h, _) = ready(Script::new(Mode::Updates(updates))).await;
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        let calls: Vec<&ToolCallView> = h
            .seen
            .iter()
            .filter_map(|e| match e {
                Event::ToolCall(call) => Some(call),
                _ => None,
            })
            .collect();
        assert_eq!(calls.len(), 2);
        let [ToolContentView::Diff { new, cut, .. }] = calls[0].content.as_slice() else {
            panic!("not one change: {:?}", calls[0].content);
        };
        assert!(new.ends_with(CUT), "the text is cut short");
        assert!(*cut, "the cut of the change is marked");
        let [ToolContentView::Diff { new, cut, .. }] = calls[1].content.as_slice() else {
            panic!("not one change: {:?}", calls[1].content);
        };
        assert_eq!(new, "new text");
        assert!(!*cut, "a change that fits is not marked");
    }

    #[tokio::test]
    async fn an_oversize_image_becomes_a_note() {
        use base64::Engine as _;
        let big = base64::engine::general_purpose::STANDARD.encode(vec![7u8; 9 * 1024 * 1024]);
        let update = v1::SessionUpdate::ToolCall(v1::ToolCall::new("t1", "Look").content(vec![
            v1::ToolCallContent::from(v1::ContentBlock::Image(v1::ImageContent::new(
                big,
                "image/png",
            ))),
        ]));
        let (mut h, _) = ready(Script::new(Mode::Updates(vec![update]))).await;
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        let Some(Event::ToolCall(call)) = h.seen.iter().find(|e| matches!(e, Event::ToolCall(_)))
        else {
            panic!("no tool call: {:?}", h.seen);
        };
        let [ToolContentView::Text(note)] = call.content.as_slice() else {
            panic!("expected one note, got {:?}", call.content.len());
        };
        assert!(note.contains("8 MiB"), "{note}");
    }

    #[tokio::test]
    async fn text_from_the_agent_that_is_long_is_cut_short() {
        let long = "t".repeat(5000);
        let update = v1::SessionUpdate::ToolCall(v1::ToolCall::new("t1", long));
        let (mut h, _) = ready(Script::new(Mode::Updates(vec![update]))).await;
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        let Some(Event::ToolCall(call)) = h.seen.iter().find(|e| matches!(e, Event::ToolCall(_)))
        else {
            panic!("no tool call");
        };
        assert!(call.title.len() <= 1024, "{}", call.title.len());
        assert!(call.title.ends_with('…'));
    }

    /// Waits for the question and returns it.
    async fn question(h: &mut Harness) -> QuestionView {
        let Event::Question(question) = h.until(|e| matches!(e, Event::Question(_))).await else {
            unreachable!()
        };
        question
    }

    #[tokio::test]
    async fn a_question_gets_the_users_answer() {
        let (mut h, seen) = ready(Script::new(Mode::Ask)).await;
        h.client.send(prompt("hi"));
        let asked = question(&mut h).await;
        assert_eq!(asked.title, "Run the tool");
        assert_eq!(
            asked.options,
            vec![
                QuestionOption {
                    id: "allow-once".into(),
                    name: "Allow once".into(),
                    kind: "allow_once".into()
                },
                QuestionOption {
                    id: "reject-once".into(),
                    name: "Reject".into(),
                    kind: "reject_once".into()
                },
            ]
        );
        // an option that was not offered changes nothing; the first real answer counts, the second is ignored
        h.client.send(Command::Answer {
            request: asked.request,
            option: Some("nonsense".into()),
        });
        h.client.send(Command::Answer {
            request: asked.request,
            option: Some("allow-once".into()),
        });
        h.client.send(Command::Answer {
            request: asked.request,
            option: Some("reject-once".into()),
        });
        let outcome = seen.outcome().await;
        let v1::RequestPermissionOutcome::Selected(selected) = outcome else {
            panic!("expected a selection, got {outcome:?}");
        };
        assert_eq!(selected.option_id.to_string(), "allow-once");
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        assert_eq!(seen.outcomes.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn declining_a_question_cancels_it() {
        let (mut h, seen) = ready(Script::new(Mode::Ask)).await;
        h.client.send(prompt("hi"));
        let asked = question(&mut h).await;
        h.client.send(Command::Answer {
            request: asked.request,
            option: None,
        });
        assert!(matches!(
            seen.outcome().await,
            v1::RequestPermissionOutcome::Cancelled
        ));
    }

    #[tokio::test]
    async fn a_question_is_cancelled_when_the_turn_is_cancelled() {
        let (mut h, seen) = ready(Script::new(Mode::Ask)).await;
        h.client.send(prompt("hi"));
        question(&mut h).await;
        h.client.send(Command::Cancel);
        assert!(matches!(
            seen.outcome().await,
            v1::RequestPermissionOutcome::Cancelled
        ));
        let ended = h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        assert_eq!(
            ended,
            Event::TurnEnded {
                stop: "cancelled".into()
            }
        );
        assert_eq!(seen.cancels.load(std::sync::atomic::Ordering::SeqCst), 1);
        // the agent stopped by itself: no note about a stuck agent
        assert!(!h.seen.contains(&Event::Note(
            "The agent did not stop. Start it again?".into()
        )));
    }

    #[tokio::test]
    async fn a_question_is_cancelled_by_a_new_chat() {
        let (mut h, seen) = ready(Script::new(Mode::Ask)).await;
        h.client.send(prompt("hi"));
        question(&mut h).await;
        h.client.send(Command::NewChat);
        assert!(matches!(
            seen.outcome().await,
            v1::RequestPermissionOutcome::Cancelled
        ));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        // the second Ready is the new conversation
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        assert_eq!(seen.sessions.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_question_is_cancelled_by_stop() {
        let (mut h, seen) = ready(Script::new(Mode::Ask)).await;
        h.client.send(prompt("hi"));
        question(&mut h).await;
        h.client.send(Command::Stop);
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
        assert!(matches!(
            seen.outcome().await,
            v1::RequestPermissionOutcome::Cancelled
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn a_stuck_cancel_offers_a_restart() {
        let (mut h, seen) = ready(Script::new(Mode::Hang)).await;
        h.client.send(prompt("hi"));
        h.until(|e| *e == Event::State(AgentState::Working)).await;
        let start = tokio::time::Instant::now();
        h.client.send(Command::Cancel);
        let note = h.until(|e| matches!(e, Event::Note(_))).await;
        assert_eq!(
            note,
            Event::Note("The agent did not stop. Start it again?".into())
        );
        assert!(
            start.elapsed() >= Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(seen.cancels.load(std::sync::atomic::Ordering::SeqCst), 1);
        // still working: only the restart is offered
        assert_eq!(
            h.seen.iter().rev().find(|e| matches!(e, Event::State(_))),
            Some(&Event::State(AgentState::Working))
        );
    }

    #[tokio::test]
    async fn a_flood_stays_within_the_caps() {
        let mib = 1024 * 1024;
        let updates = vec![
            chunk(&"a".repeat(mib)),
            chunk(&"b".repeat(mib)),
            chunk("more"),
        ];
        let (mut h, _) = ready(Script::new(Mode::Updates(updates))).await;
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        let text = text_of(&h.seen);
        assert_eq!(text.len(), mib + "… (cut)".len());
        assert!(text.starts_with("aaaa"));
        assert!(text.ends_with("a… (cut)"), "the cut comes once, at the cap");
        assert!(!text.contains('b'));
    }

    /// An agent written by hand: answers `initialize` and `session/new`, then writes `after`.
    async fn raw_agent(end: tokio::io::DuplexStream, after: Vec<u8>) {
        let (read, mut write) = tokio::io::split(end);
        let mut lines = tokio::io::BufReader::new(read).lines();
        for result in [
            serde_json::json!({"protocolVersion": 1}),
            serde_json::json!({"sessionId": "s1"}),
        ] {
            let line = lines.next_line().await.unwrap().unwrap();
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            let answer =
                serde_json::json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
            write
                .write_all(format!("{answer}\n").as_bytes())
                .await
                .unwrap();
        }
        // the reader may stop before the end of a long line: a broken pipe is expected then
        let _ = write.write_all(&after).await;
        // the stream stays open: the session must end because of what was written
        std::future::pending::<()>().await;
    }

    fn with_raw_agent(after: Vec<u8>) -> Harness {
        let (client_end, agent_end) = tokio::io::duplex(64 * 1024);
        tokio::spawn(raw_agent(agent_end, after));
        let (notify, wake) = Harness::waker();
        let client = AgentClient::start_in_process(
            &Handle::current(),
            tokio::io::split(client_end),
            Path::new("/work/project"),
            None,
            NO_EDITOR_NOTE,
            Vec::new(),
            wake,
        );
        Harness::new(client, notify)
    }

    #[tokio::test]
    async fn a_line_over_16_mib_ends_the_session() {
        let mut line = vec![b'a'; 16 * 1024 * 1024 + 1];
        line.push(b'\n');
        let mut h = with_raw_agent(line);
        let error = h.until(|e| matches!(e, Event::Error(_))).await;
        let Event::Error(text) = error else {
            unreachable!()
        };
        assert_eq!(text, "The agent sent a message larger than 16 MiB");
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
        assert!(h.seen.iter().any(|e| matches!(e, Event::Exited { .. })));
    }

    #[tokio::test]
    async fn garbage_from_the_agent_ends_the_session() {
        let mut h = with_raw_agent(b"not json\n".to_vec());
        let error = h.until(|e| matches!(e, Event::Error(_))).await;
        let Event::Error(text) = error else {
            unreachable!()
        };
        assert_eq!(text, "The agent sent something that is not JSON");
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
    }

    #[tokio::test]
    async fn login_is_offered_and_used() {
        let mut script = Script::new(Mode::Quiet);
        script.auth = true;
        let (mut h, seen) = in_process_with(script, None);
        h.until(|e| matches!(e, Event::AuthNeeded(_))).await;
        h.client.send(Command::Authenticate {
            method: "key".into(),
        });
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        assert_eq!(*seen.logins.lock().unwrap(), ["key"]);
        assert_eq!(seen.sessions.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_failed_login_says_what_to_do() {
        let mut script = Script::new(Mode::Quiet);
        script.auth = true;
        script.auth_error = Some("bad key");
        let (mut h, _) = in_process_with(script, None);
        h.until(|e| matches!(e, Event::AuthNeeded(_))).await;
        h.client.send(Command::Authenticate {
            method: "key".into(),
        });
        let error = h.until(|e| matches!(e, Event::Error(_))).await;
        assert_eq!(
            error,
            Event::Error(
                "Log in with fake itself first, then start again: Internal error: bad key".into()
            )
        );
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_login_that_never_answers_ends_after_120_seconds() {
        let mut script = Script::new(Mode::Quiet);
        script.auth = true;
        script.auth_hangs = true;
        let (mut h, _) = in_process_with(script, None);
        h.deadline = Duration::from_secs(600);
        h.until(|e| matches!(e, Event::AuthNeeded(_))).await;
        let start = tokio::time::Instant::now();
        h.client.send(Command::Authenticate {
            method: "key".into(),
        });
        let error = h.until(|e| matches!(e, Event::Error(_))).await;
        assert!(start.elapsed() >= Duration::from_secs(120));
        let Event::Error(text) = error else {
            unreachable!()
        };
        assert!(
            text.starts_with("Log in with fake itself first, then start again: "),
            "{text}"
        );
    }

    #[tokio::test]
    async fn stop_ends_a_login_that_waits() {
        let mut script = Script::new(Mode::Quiet);
        script.auth = true;
        script.auth_hangs = true;
        let (mut h, _) = in_process_with(script, None);
        h.until(|e| matches!(e, Event::AuthNeeded(_))).await;
        h.client.send(Command::Authenticate {
            method: "key".into(),
        });
        h.client.send(Command::Stop);
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
    }

    #[tokio::test]
    async fn ids_that_are_too_long_are_dropped() {
        let long = "m".repeat(2000);
        let updates = vec![
            v1::SessionUpdate::AgentMessageChunk(
                v1::ContentChunk::new("lost".into()).message_id(v1::MessageId::new(long.clone())),
            ),
            v1::SessionUpdate::ToolCall(v1::ToolCall::new(long.clone(), "lost")),
            chunk("kept"),
        ];
        let (mut h, _) = ready(Script::new(Mode::Updates(updates))).await;
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        assert_eq!(text_of(&h.seen), "kept");
        assert!(!h.seen.iter().any(|e| matches!(e, Event::ToolCall(_))));
    }

    #[tokio::test]
    async fn too_many_open_questions_are_cancelled_at_once() {
        let (mut h, seen) = ready(Script::new(Mode::Many(20))).await;
        h.client.send(prompt("hi"));
        // the four over the limit are answered without the user
        let early = seen.outcomes_reach(4).await;
        assert!(
            early
                .iter()
                .all(|o| matches!(o, v1::RequestPermissionOutcome::Cancelled))
        );
        h.client.send(Command::Cancel);
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        let asked = h
            .seen
            .iter()
            .filter(|e| matches!(e, Event::Question(_)))
            .count();
        assert_eq!(asked, 16);
        assert_eq!(seen.outcomes_reach(20).await.len(), 20);
    }

    #[tokio::test]
    async fn a_question_for_another_conversation_is_cancelled() {
        let (mut h, seen) = ready(Script::new(Mode::OtherSession)).await;
        h.client.send(prompt("hi"));
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        assert!(matches!(
            seen.outcome().await,
            v1::RequestPermissionOutcome::Cancelled
        ));
        assert_eq!(text_of(&h.seen), "");
        assert!(!h.seen.iter().any(|e| matches!(e, Event::Question(_))));
    }

    #[tokio::test]
    async fn a_question_asked_after_a_cancel_is_cancelled() {
        let mut script = Script::new(Mode::Hang);
        script.ask_on_cancel = true;
        let (mut h, seen) = ready(script).await;
        h.client.send(prompt("hi"));
        h.until(|e| *e == Event::State(AgentState::Working)).await;
        h.client.send(Command::Cancel);
        assert!(matches!(
            seen.outcome().await,
            v1::RequestPermissionOutcome::Cancelled
        ));
        // the question was answered as cancelled before it could be shown: read what the GUI got, then look
        while let Some(event) = h.client.try_event() {
            h.seen.push(event);
        }
        assert!(
            h.seen
                .iter()
                .any(|e| matches!(e, Event::State(AgentState::Working))),
            "{:?}",
            h.seen
        );
        assert!(!h.seen.iter().any(|e| matches!(e, Event::Question(_))));
    }

    #[tokio::test]
    async fn a_cancel_while_starting_drops_the_queued_prompts() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let mut script = Script::new(Mode::Quiet);
        script.gate = Some(Arc::clone(&gate));
        let (mut h, seen) = in_process_with(script, Some(mcp()));
        // all of them wait in the inbox while `session/new` is not answered
        h.client.send(prompt("a"));
        h.client.send(Command::Cancel);
        h.client.send(prompt("b"));
        h.client.send(prompt("c"));
        // the cancel reached the session while it was starting: the note says what it dropped
        h.until(|e| matches!(e, Event::Note(_))).await;
        gate.add_permits(1);
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        // the prompt before the cancel never went out; those after it keep their order
        let sent: Vec<String> = seen
            .prompts
            .lock()
            .unwrap()
            .iter()
            .filter_map(|request| match request.prompt.last() {
                Some(v1::ContentBlock::Text(text)) => Some(text.text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(sent, ["b", "c"]);
        let notes: Vec<&str> = h
            .seen
            .iter()
            .filter_map(|event| match event {
                Event::Note(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            notes,
            ["Not sent: you stopped it before the agent was ready."]
        );
        // the turn of the dropped prompt is over without the agent having heard of it
        assert_eq!(seen.cancels.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_question_is_cancelled_when_the_agent_ends_the_turn() {
        let (mut h, seen) = ready(Script::new(Mode::EndWhileAsking)).await;
        h.client.send(prompt("hi"));
        question(&mut h).await;
        h.until(|e| matches!(e, Event::TurnEnded { .. })).await;
        assert!(matches!(
            seen.outcome().await,
            v1::RequestPermissionOutcome::Cancelled
        ));
    }
}
