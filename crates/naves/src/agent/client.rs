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

#![cfg_attr(
    not(test),
    expect(dead_code, reason = "the GUI starts the client in a following task")
)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema as v1;
use agent_client_protocol::{Client, ConnectTo, ConnectionTermination};
use naves_core::prefs::AgentCommand;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command as Process};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::events::{AgentState, AuthMethodView, Command, Event};
use super::transport;

/// How long `initialize` may take.
const INITIALIZE_DEADLINE: Duration = Duration::from_secs(30);
/// How long `session/new` may take.
const SESSION_DEADLINE: Duration = Duration::from_secs(30);
/// How long the child has after its standard input closed before it is killed.
const KILL_AFTER: Duration = Duration::from_secs(3);
/// How long to wait for the end of the child's standard error once the child is gone.
const STDERR_GRACE: Duration = Duration::from_secs(2);
/// How much of the child's standard error is kept.
const STDERR_KEEP: usize = 64 * 1024;

/// The note when the agent is started without editor access.
const NO_EDITOR_NOTE: &str =
    "The agent cannot see the map: Settings → Agent → Let agents use the editor is off.";

/// How an MCP client starts the bridge to this editor.
#[derive(Clone, PartialEq, Eq)]
pub struct McpEntry {
    /// The program: this executable.
    pub command: PathBuf,
    /// Its arguments; they name the editor, so they are never logged.
    pub args: Vec<String>,
    /// Its environment; holds the token, so it is never logged.
    pub env: Vec<(String, String)>,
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
            .finish()
    }
}

/// Sends events to the GUI and wakes it.
#[derive(Clone)]
struct Emitter {
    events: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Emitter {
    fn emit(&self, event: Event) {
        // a GUI that dropped its client no longer listens; the session ends with its commands
        if self.events.send(event).is_ok() {
            (self.wake)();
        }
    }

    fn state(&self, state: AgentState) {
        self.emit(Event::State(state));
    }
}

/// What the session knows about its start.
struct Session {
    emit: Emitter,
    project: PathBuf,
    mcp: Option<McpEntry>,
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
    /// Receives how the child ended, once it is gone and before `Stopped`.
    #[cfg(test)]
    child_end: Option<tokio::sync::oneshot::Sender<ChildEnd>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            kill_after: KILL_AFTER,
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

/// A running agent session. Dropping it ends the agent in a task of its own.
pub struct AgentClient {
    commands: UnboundedSender<Command>,
    events: Receiver<Event>,
}

impl AgentClient {
    /// Starts `agent` in `project` and opens a conversation. The program is looked up and spawned here; the
    /// protocol runs in a task on `rt`, so this does not wait for the agent. `mcp` is the editor's entry for
    /// `session/new`, `None` when editor access is off. `wake` is called after every event.
    ///
    /// # Errors
    ///
    /// The program was not found or could not be started.
    pub fn start(
        rt: &Handle,
        agent: &AgentCommand,
        project: &Path,
        mcp: Option<McpEntry>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        Self::start_with(rt, agent, project, mcp, wake, Options::default())
    }

    fn start_with(
        rt: &Handle,
        agent: &AgentCommand,
        project: &Path,
        mcp: Option<McpEntry>,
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
        let mut child = Process::new(found)
            .args(&agent.args)
            .current_dir(project)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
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
        let (client, session, commands) = Self::channels(wake, project, mcp);
        let tail = Arc::new(Mutex::new(Vec::new()));
        let reader = rt.spawn(read_stderr(stderr, Arc::clone(&tail)));
        rt.spawn(async move {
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
    ) -> (Self, Session, UnboundedReceiver<Command>) {
        let (event_tx, event_rx) = mpsc::channel();
        let (command_tx, command_rx) = unbounded_channel();
        let emit = Emitter {
            events: event_tx,
            wake: Arc::new(wake),
        };
        let session = Session {
            emit,
            project: project.to_path_buf(),
            mcp,
        };
        (
            Self {
                commands: command_tx,
                events: event_rx,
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
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (client, session, commands) = Self::channels(wake, project, mcp);
        rt.spawn(async move {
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
        self.events.try_recv().ok()
    }
}

impl Drop for AgentClient {
    fn drop(&mut self) {
        // The end (standard input closed, 3 s, kill) runs in the session's own task; this never waits.
        // A closed channel means the session ended already.
        let _ = self.commands.send(Command::Stop);
    }
}

/// Reads the child's standard error into the last [`STDERR_KEEP`] bytes. It is logged at `debug` only.
async fn read_stderr(mut stderr: impl AsyncRead + Unpin, tail: Arc<Mutex<Vec<u8>>>) {
    let mut buffer = [0u8; 8192];
    while let Ok(n @ 1..) = stderr.read(&mut buffer).await {
        let chunk = buffer.get(..n).unwrap_or_default();
        tracing::debug!(target: "naves::agent::stderr", "{}", String::from_utf8_lossy(chunk).trim_end());
        let Ok(mut kept) = tail.lock() else { break };
        kept.extend_from_slice(chunk);
        if kept.len() > STDERR_KEEP {
            let excess = kept.len() - STDERR_KEEP;
            kept.drain(..excess);
        }
    }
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
    let outcome = Client
        .v1()
        .connect_with(transport, async |cx| {
            Ok(drive(&cx, session, &mut inbox).await)
        })
        .await;
    match outcome {
        Ok(end) => end,
        Err(error) => End::Lost(Some(error.message)),
    }
}

type Connection = agent_client_protocol::v1::ConnectionTo<agent_client_protocol::Agent>;

/// The session proper: `initialize`, `session/new`, then the commands.
async fn drive(cx: &Connection, session: &Session, inbox: &mut Inbox) -> End {
    let emit = &session.emit;
    let request = v1::InitializeRequest::new(ProtocolVersion::V1)
        .client_info(v1::Implementation::new("naves", env!("CARGO_PKG_VERSION")));
    let init = match wait_for(
        cx.send_request(request).block_task(),
        INITIALIZE_DEADLINE,
        inbox,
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
        |info| (info.name.clone(), Some(info.version.clone())),
    );
    emit.emit(Event::Started { name, version });
    let methods: Vec<AuthMethodView> = init
        .auth_methods
        .iter()
        .map(|method| AuthMethodView {
            id: method.id().to_string(),
            name: method.name().to_owned(),
            description: method.description().map(str::to_owned),
        })
        .collect();

    if let Err(end) = open_session(cx, session, &methods, inbox).await {
        return end;
    }
    loop {
        tokio::select! {
            command = inbox.next() => match command {
                None | Some(Command::Stop) => return stopped(emit),
                Some(Command::NewChat) => {
                    if let Err(end) = open_session(cx, session, &methods, inbox).await {
                        return end;
                    }
                }
                Some(other) => tracing::debug!("a command the session does not handle yet: {other:?}"),
            },
            termination = cx.terminated() => return lost(&termination),
        }
    }
}

/// `session/new` with the folder and the editor's MCP server. On "authentication required" the methods go to
/// the GUI and the session waits for a login.
async fn open_session(
    cx: &Connection,
    session: &Session,
    methods: &[AuthMethodView],
    inbox: &mut Inbox,
) -> Result<(), End> {
    let emit = &session.emit;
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
        emit.emit(Event::Note(NO_EDITOR_NOTE.to_owned()));
        Vec::new()
    };
    let request = v1::NewSessionRequest::new(session.project.clone()).mcp_servers(servers);
    match wait_for(
        cx.send_request(request).block_task(),
        SESSION_DEADLINE,
        inbox,
    )
    .await
    {
        Waited::Done(Ok(_)) => {
            emit.state(AgentState::Ready);
            Ok(())
        }
        Waited::Done(Err(error)) if error.code == v1::ErrorCode::AuthRequired => {
            emit.emit(Event::AuthNeeded(methods.to_vec()));
            Ok(())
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
/// arrive meanwhile are queued in the inbox and handled, in order, when the wait is over (the following task
/// adds Cancel and the login here).
async fn wait_for<T>(
    request: impl Future<Output = Result<T, agent_client_protocol::Error>>,
    deadline: Duration,
    inbox: &mut Inbox,
) -> Waited<T> {
    let mut request = std::pin::pin!(tokio::time::timeout(deadline, request));
    loop {
        tokio::select! {
            done = &mut request => return match done {
                Ok(answer) => Waited::Done(answer),
                Err(_) => Waited::TimedOut,
            },
            command = inbox.commands.recv() => match command {
                None | Some(Command::Stop) => return Waited::Stop,
                // kept in order; the main loop handles it once the wait is over
                Some(other) => inbox.queued.push_back(other),
            },
        }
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
    let detail = error.data.as_ref().and_then(serde_json::Value::as_str);
    failed_now(
        emit,
        detail.map_or_else(
            || error.message.clone(),
            |d| format!("{}: {d}", error.message),
        ),
    )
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
    termination.error().map(|error| error.message.clone())
}

#[cfg(test)]
mod tests {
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
    }

    impl Harness {
        fn waker() -> (Arc<Notify>, impl Fn() + Send + Sync + 'static) {
            let notify = Arc::new(Notify::new());
            let wake = Arc::clone(&notify);
            (notify, move || wake.notify_one())
        }

        /// Waits (with a deadline) for an event that `pred` accepts and returns it.
        async fn until(&mut self, pred: impl Fn(&Event) -> bool) -> Event {
            let end = Instant::now() + DEADLINE;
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
        }
    }

    type Requests = Arc<Mutex<Vec<v1::NewSessionRequest>>>;

    /// An in-process agent: records the `session/new` requests, and with `auth` answers
    /// them with "authentication required".
    fn fake_agent(
        auth: bool,
        gate: Option<Arc<tokio::sync::Semaphore>>,
    ) -> (tokio::io::DuplexStream, Requests) {
        let (client_end, agent_end) = tokio::io::duplex(64 * 1024);
        let (ar, aw) = tokio::io::split(agent_end);
        let requests: Requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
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
                        responder.respond(response)
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .on_receive_request(
                    async move |request: v1::NewSessionRequest, responder, _cx| {
                        recorded.lock().unwrap().push(request);
                        if let Some(gate) = &gate {
                            // answers only when the test releases one
                            gate.acquire().await.unwrap().forget();
                        }
                        if auth {
                            responder
                                .respond_with_error(agent_client_protocol::Error::auth_required())
                        } else {
                            responder.respond(v1::NewSessionResponse::new("s1"))
                        }
                    },
                    agent_client_protocol::on_receive_request!(),
                )
                .connect_to(transport::lines(ar, aw)),
        );
        (client_end, requests)
    }

    fn in_process(auth: bool, mcp: Option<McpEntry>) -> (Harness, Requests) {
        let (end, requests) = fake_agent(auth, None);
        let (notify, wake) = Harness::waker();
        let client = AgentClient::start_in_process(
            &Handle::current(),
            tokio::io::split(end),
            Path::new("/work/project"),
            mcp,
            wake,
        );
        (
            Harness {
                client,
                notify,
                seen: Vec::new(),
            },
            requests,
        )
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
        };
        let client = AgentClient::start_with(
            &Handle::current(),
            &command(script),
            dir.path(),
            mcp,
            wake,
            options,
        )
        .unwrap();
        (
            Harness {
                client,
                notify,
                seen: Vec::new(),
            },
            rx,
            dir,
        )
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
            wake,
        );
        let mut h = Harness {
            client,
            notify,
            seen: Vec::new(),
        };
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
        };
        let dir = tempfile::tempdir().unwrap();
        let Err(error) = AgentClient::start(&Handle::current(), &agent, dir.path(), None, || {})
        else {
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
            wake,
        );
        let mut h = Harness {
            client,
            notify,
            seen: Vec::new(),
        };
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
    async fn the_real_child_gets_the_folder() {
        // a generous deadline: the child leaves by itself, and a slow machine must not turn that into a kill
        let (mut h, end, dir) = child(&[], Some(mcp()), Duration::from_secs(60));
        h.until(|e| *e == Event::State(AgentState::Ready)).await;
        h.client.send(Command::Stop);
        h.until(|e| *e == Event::State(AgentState::Stopped)).await;
        let end = end.await.unwrap();
        // it left by itself when its standard input closed
        assert!(end.status.is_some_and(|s| s.success()), "{:?}", end.status);
        let cwd = dir.path().canonicalize().unwrap();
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
}
