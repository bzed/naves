<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Agent chat, phase 3: the ACP client and the MCP registration — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Náves can start an ACP agent in the project folder, hand it the editor's MCP server, send prompts, and
turn what comes back into a conversation model, with no chat window yet (phase 4 draws it). Agents that the user
starts themselves get the editor by one click on "Add" in Settings → Agent, with a client entry that never changes:
`naves mcp --attach`.

**Architecture:**
- **One shared runtime:** the tokio runtime moves out of `AgentServer` into an `AgentRuntime` that `NavesApp` owns,
  and the MCP server and the ACP client both run on it.
- **Finding the editor:** a running editor writes a small discovery file per open project into a private folder,
  and `naves mcp --attach` without arguments finds the right editor through it.
- **The ACP client** (`crates/naves/src/agent/`, no egui) starts the agent with `tokio::process`. It speaks ACP v1
  through `agent-client-protocol` over newline-delimited JSON with a capped line reader. It talks to the GUI through
  a command channel and an event channel.
- **The GUI side** keeps a `Conversation` (data only, capped). After every turn it reads the project files again.

**Tech Stack:** Rust 1.99; `agent-client-protocol` 5.6.1 (Apache-2.0, protocol v1, **no** features: not `process`,
not `stdio`, no `unstable_*`); tokio (`process`, `io-util`, `time`); `tokio-util` `codec` (`LinesCodec` with a
maximum length, already in the tree through rmcp); rmcp 3.9; egui 0.37.

**Spec:** `docs/superpowers/specs/2026-11-28-agent-chat-design.md`: 5.4 (the ACP client), 5.5, 5.8, 6 (ACP client
tests), and phase 3 of section 7. Changes the maintainer asked for on 2026-11-28 come on top of it: a client entry
that never changes, plus registration through each agent's own `mcp add`. The phase 2 final review named the seams
(runtime split, a connection accessor outside the tests, a drop guard for `EditClaim`). Phases 1 and 2 are on `main`
(`2fcc31b`).

## Global Constraints

- **Project rules:** AGENTS.md in full.
  - Test first, and record RED and GREEN.
  - No panics on untrusted input.
  - `#[expect(lint, reason = "…")]`, not `#[allow]`.
  - `tracing`, not `println!`.
  - Atomic writes.
  - A fuzz target for every parser of untrusted input.
  - Docs and CHANGELOG change in the commit that changes behaviour.
  - Processes start with an argument list, never a shell; a missing program is named up front; long-running tools
    get a timeout.
  - UI work in Task 4 starts by invoking `frontend-design:frontend-design`.
- **Dependencies:** a crate is reviewed before it is used, and the review goes into
  `docs/research/2026-11-04-dependency-reviews.md` and into the commit message. If the review of
  `agent-client-protocol` fails, **stop and ask the maintainer** (spec 5.4).
- **The agent is untrusted.**
  - Every message is parsed by the SDK, and every line we read is capped at **16 MiB**. A longer line ends the
    session with "The agent sent a message larger than 16 MiB".
  - Text and tool output are capped at **1 MiB per message**, with "… (cut)" appended.
  - A conversation holds at most **4 000 entries**; the oldest are dropped.
  - Its standard error is kept as the last **64 KiB**, and logged only at `debug`.
- **Deadlines:** `initialize` 30 s; `session/new` 30 s; `authenticate` 120 s; after `session/cancel`, 5 s before the
  "restart" offer; after its standard input closes, the child has 3 s before it is killed. Registration commands
  get 30 s each. No wait without a deadline.
- **ACP v1 only.** Client capabilities: none (no `fs`, no `terminal`). An answer with another protocol version is
  the error "The agent speaks ACP version {n}; Náves speaks version 1. Update the agent or Náves."
- **The `mcpServers` entry of `session/new`:**
  `{name: "naves", command: <current_exe>, args: ["mcp", "--attach", <endpoint>], env: [{NAVES_MCP_TOKEN: <hex>}]}`.
  It names the exact editor. It is passed only while editor access is on; otherwise the list is empty and the
  conversation gets one note: "The agent cannot see the map: Settings → Agent → Let agents use the editor is off."
- **The child process:**
  - working folder: the project folder;
  - environment: the editor's, unchanged;
  - `kill_on_drop(true)`;
  - a program that is not found gives "Cannot start {program}: the program was not found. Set its path in
    Settings → Agent."
- **Discovery files:**
  - Folder: Unix `<base>/naves-editors/`, where `<base>` is `$XDG_RUNTIME_DIR` when it is set and is a folder, else
    `std::env::temp_dir()`. Windows `%LOCALAPPDATA%\Náves\editors\`.
  - Permissions: the folder has mode `0o700` and each file `0o600` on Unix; on Windows the user-only default ACL of
    `%LOCALAPPDATA%`.
  - One file per running editor, `<16 hex digits>.json`, written atomically and removed when the server stops:
    `{"format": 1, "project": "<abs dir>", "endpoint": "<name>", "token": "<hex>", "started": <unix secs>}`.
  - Files are untrusted input: at most 4 KiB, at most 64 files read, unknown keys refused.
- **Secrets:** neither the token nor the endpoint name ever goes into a log line, an error, a label, the settings
  file or a client's settings. The client entry is `naves mcp --attach`, and it holds no secret.
- **Builds and tests on this machine:** `systemd-run --user --scope -p MemoryMax=24G -p CPUQuota=800% env
  CARGO_BUILD_JOBS=8 <cmd>`, because another session shares the machine (linux-basics skill). Temporary files only
  under `/tmp` or `/var/tmp`. Tests write only under a `TempDir`. No `sleep` to wait for state: use deadlines and
  `tokio::time::pause`. No test starts a real agent or uses the network.

## Review Focus

1. **A child that ignores the closing of its standard input, or hangs:** it is killed after 3 s; closing the editor
   or the project never waits on it; no zombie remains. Tested in Task 6 (`a_child_that_will_not_leave_is_killed`).
2. **A flooding agent:** a line over 16 MiB ends the session with the message; endless updates stay within
   1 MiB per message and 4 000 entries. Tested in Task 7 (`a_flood_stays_within_the_caps`).
3. **A permission question that waits while the user stops, starts a new chat or closes the project:** it is answered
   "cancelled" and nothing hangs. Tested in Task 7 (`a_question_is_cancelled_when_the_turn_ends`).
4. **Discovery files left by an editor that crashed:** the bridge skips them (it cannot connect) and takes a live
   editor; with none it gives the "not running" message; a damaged or huge file is skipped and never panics.
   Tested in Task 3 (`a_stale_editor_is_skipped`).
5. **A registration command that is missing, hangs or fails:** the row says so and names the program and its
   last error line; after 30 s it is killed; no other client's settings are touched. Tested in Task 4
   (`a_failing_add_says_why`).

---

### Task 1: Review and add `agent-client-protocol`

**Files:**
- Modify: `crates/naves/Cargo.toml` (`cargo add agent-client-protocol@5.6.1 --no-default-features -p naves`;
  `tokio-util` with `codec` as a direct dependency if it is not one yet)
- Modify: `docs/research/2026-11-04-dependency-reviews.md`
- Create: `crates/naves/src/agent/mod.rs` (only `pub(crate) mod transport;` for now), `crates/naves/src/agent/transport.rs`
- Test: unit tests in `transport.rs`

**Interfaces:**
- Produces: `agent::transport::lines(read: impl AsyncRead + Send + Unpin + 'static, write: impl AsyncWrite + Send + Unpin + 'static) -> agent_client_protocol::Lines<impl Sink<String, Error = io::Error>, impl Stream<Item = io::Result<String>>>`.
  It wraps `FramedRead::new(read, LinesCodec::new_with_max_length(MAX_LINE))` and `FramedWrite` with `LinesCodec`.
  A `LinesCodecError::MaxLineLengthExceeded` becomes `io::Error` with the text "The agent sent a message larger than
  16 MiB". `pub const MAX_LINE: usize = 16 * 1024 * 1024;`

- [ ] **Step 1: Review the crate** to AGENTS.md *Dependencies*, in its source in `~/.cargo/registry`:
  - every `unsafe`;
  - how it handles bad input (panics, recursion, allocation);
  - the dependency tree it adds to `Cargo.lock` (list the new crates; review any new crate that does real work);
  - licences against `deny.toml`;
  - releases and maintainers;
  - builds on Linux and Windows with Rust 1.99.

  Also record whether it caps line length. It does not, as far as the planner saw (`jsonrpc.rs` `ByteStreams` and
  `Lines`), which is why we cap with `LinesCodec`. If the review fails, stop with BLOCKED and the reason; the
  maintainer decides.
- [ ] **Step 2: Write the failing tests** in `transport.rs`:

  ```rust
  #[tokio::test] async fn a_line_round_trips()             // write "x\n" on one duplex end, read "x" through lines()
  #[tokio::test] async fn a_line_over_the_cap_is_an_error() // a duplex, MAX_LINE + 1 bytes without \n -> an io::Error with the 16 MiB text
  #[tokio::test] async fn a_handshake_against_an_in_process_agent() // Agent.v1() on one duplex half answering InitializeRequest(V1);
                                                           // Client.v1().connect_with(lines(..)) gets protocol V1 back
  ```
- [ ] **Step 3:** Run them and see them fail: `cargo test -p naves --locked --bin naves agent::transport`.
- [ ] **Step 4:** Implement.
- [ ] **Step 5:** Run them: PASS. Then run `make deny` and `make reuse`.
- [ ] **Step 6: Commit** `build: agent-client-protocol for the ACP client, lines capped at 16 MiB`. The review
  summary goes in the message.

---

### Task 2: One agent runtime; the bridge entry; the edit claim guard

**Files:**
- Create: `crates/naves/src/gui/agent_runtime.rs` (`AgentRuntime`)
- Modify: `crates/naves/src/gui/agent_server.rs` (it starts on a runtime handle and no longer owns the runtime),
  `crates/naves/src/gui/mod.rs` (an `agent_runtime: AgentRuntime` field, created lazily)
- Modify: `crates/naves/src/mcp/editor.rs` (a drop guard for `EditClaim`)
- Modify: `crates/naves/src/gui/tests/agent.rs`

**Interfaces:**
- Produces:
  - `AgentRuntime`:
    - `AgentRuntime::handle(&mut self) -> tokio::runtime::Handle` builds the runtime on first use (2 workers, named
      `naves-agent`);
    - its `Drop` calls `shutdown_background`;
    - phase 3's ACP sessions and the MCP server share it.
  - `AgentServer::start(rt: &tokio::runtime::Handle, ctx: &egui::Context) -> Result<(AgentServer, EditorCalls), String>`.
    Its `Drop` stops only its own serve task and removes its endpoint; it does not touch the runtime.
  - `pub struct McpEntry { pub command: PathBuf, pub args: Vec<String>, pub env: Vec<(String, String)> }` with
    `AgentServer::bridge_entry(&self) -> McpEntry` (not `cfg(test)`). `connection_json` is built from it.
    `secrets()` stays test-only.
  - `EditorHost::edit_request`: when the future is dropped while its request waits, a guard calls `claim.cancel()`.
- Rule: `editor_access` off stops the server, but the runtime lives on (chats keep working).

- [ ] **Step 1: Failing tests:**

  ```rust
  #[test] fn the_runtime_outlives_the_server()            // start, switch access off: agent_runtime still has a live handle; spawn on it works
  #[test] fn the_bridge_entry_names_the_running_editor()  // args == ["mcp", "--attach", name]; env has NAVES_MCP_TOKEN = token hex
  #[test] fn a_dropped_edit_call_is_never_applied()       // edit_request future polled once (request queued), dropped; step the GUI: no edit, no undo step
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the agent tests and `gui::`: PASS.
- [ ] **Step 5: Commit** `refactor: one agent runtime for the MCP server and the ACP client`. `fix:` the claim guard
  in its own commit if you prefer.

---

### Task 3: A client entry that never changes: discovery files and `naves mcp --attach`

**Files:**
- Create: `crates/naves-core/src/editor_discovery.rs` (pure: the file format, parse, choose), `pub mod` in `lib.rs`
- Modify: `crates/naves/src/gui/agent_server.rs` (it writes the file on start and removes it on drop),
  `crates/naves/src/mcp/mod.rs` (`attach`), `crates/naves/src/cli.rs` (`Mcp { dir, attach: Option<Option<String>>, project: Option<PathBuf> }`)
- Create: `fuzz/fuzz_targets/editor_discovery.rs` and `fuzz/corpus/editor_discovery/{valid,unknown-key,huge,not-json,bad-format}`;
  `editor_discovery_seeds` in `crates/naves-core/tests/fuzz_seeds.rs`
- Test: `crates/naves-core/tests/editor_discovery.rs`, `crates/naves/tests/mcp_attach.rs`
- Modify: `docs/manual/src/mcp.md`, `docs/manual/src/cli.md`, the `clap` help, `CHANGELOG.md`

**Interfaces:**
- Produces, in `naves_core::editor_discovery`:
  - `pub struct EditorFile { pub project: PathBuf, pub endpoint: String, pub token: String, pub started: u64 }`. Its
    `Debug` hides `endpoint` and `token`. `serde`, `deny_unknown_fields`, `format == 1`.
  - `pub const MAX_FILE: usize = 4096; pub const MAX_FILES: usize = 64;`
  - `pub fn parse(bytes: &[u8]) -> Result<EditorFile, DiscoveryError>` (`thiserror`)
  - `pub fn candidates(files: Vec<EditorFile>, cwd: &Path, project: Option<&Path>) -> Vec<EditorFile>`, in the order
    to try:
    1. with `project`: only files whose `project` equals it (both canonicalised by the caller);
    2. else the files whose `project` contains `cwd`, longest `project` first;
    3. then the rest, newest `started` first.
  - `pub fn folder() -> Option<PathBuf>` (the folder of the Global Constraints)
- Bridge:
  - `naves mcp --attach` with no value reads the folder (at most `MAX_FILES` entries, each at most `MAX_FILE` bytes;
    others skipped with a `debug` log line that names no secret), orders by `candidates`, and connects to the first
    that answers.
  - `naves mcp --attach <endpoint>` with `NAVES_MCP_TOKEN` keeps working as before.
  - `--project <dir>` only with the bare `--attach`.
  - Nothing reachable: the existing "cannot reach the Náves editor…" message.
- The connection that "Copy connection" copies (phase 2) is now the bare `naves mcp --attach` entry, which holds no
  secret. The tab's note "It holds a password…" goes away in Task 4.

- [ ] **Step 1: Failing tests:**

  ```rust
  // naves-core
  #[test] fn a_file_round_trips()                  // serialize, parse, equal; Debug has neither token nor endpoint
  #[test] fn bad_files_are_refused()               // unknown key, format 2, 4097 bytes, not JSON -> Err
  #[test] fn the_editor_of_the_working_folder_comes_first() // cwd inside project B -> B first, then the others newest first
  #[test] fn project_picks_exactly()                // project = A -> only A
  // crates/naves/tests/mcp_attach.rs (fake editors: UnixListeners in a TempDir, XDG_RUNTIME_DIR pointed there)
  #[tokio::test] async fn the_bare_attach_finds_the_editor_of_its_folder()
  #[tokio::test] async fn a_stale_editor_is_skipped()   // a file whose socket is gone + a live one -> the live one gets the token line
  #[tokio::test] async fn a_damaged_file_is_skipped()   // garbage and an 8 KiB file next to a live one -> the live one
  #[tokio::test] async fn no_editor_says_not_running()
  #[tokio::test] async fn the_bare_attach_never_prints_secrets()
  // gui tests
  #[test] fn the_discovery_file_comes_and_goes()   // start: one 0600 file in a 0700 folder with this project; drop: gone
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement. The editor writes with `tempfile::NamedTempFile::new_in(folder)` plus
  `set_permissions(0o600)` before `persist`.
- [ ] **Step 4:** Run the tests: PASS. Run the fuzz target the Makefile's way for 10 s.
- [ ] **Step 5: Document.**
  - `mcp.md`: "In the editor" now says the client entry is `naves mcp --attach`, and how the editor is chosen.
  - `cli.md` and the clap help get `--attach` without a value and `--project`.
  - CHANGELOG → Added: "`naves mcp --attach` finds the running editor by itself; the client entry never changes."
- [ ] **Step 6: Commit** `feat: naves mcp --attach finds the running editor by itself`.

---

### Task 4: "Add" in Settings → Agent

**Files:**
- Create: `crates/naves/src/agent/register.rs` (the agent CLIs and their commands)
- Modify: `crates/naves/src/gui/prefs_window.rs` (`agent_tab`), `crates/naves/src/gui/tests/prefs_window.rs`
- Modify: `docs/manual/src/settings.md`, `docs/manual/src/mcp.md`, `CHANGELOG.md`

**Interfaces:**
- Produces:
  - `pub struct AgentCli { pub id: &'static str, pub name: &'static str, pub program: &'static str }`.
  - `pub const CLIS: [AgentCli; 5]` in this order: Claude Code (`claude`), Codex (`codex`), Gemini CLI (`gemini`),
    Mistral Vibe (`vibe`), OpenCode (`opencode`).
  - `pub fn find(cli: &AgentCli) -> Option<PathBuf>` (a `PATH` lookup, as `naves_export::tools` does).
  - `pub fn commands(cli: &AgentCli, naves: &Path) -> Vec<Vec<OsString>>`: the commands to run in order. A "remove"
    step may fail; the "add" step must succeed.
  - `pub fn add(cli: &AgentCli, program: &Path, naves: &Path) -> Result<(), String>` runs them with
    `std::process::Command` and an argument list, no shell, 30 s each. The error is
    "{program} stopped with code {n}: {last line of its standard error}", or "{program} did not answer within 30 s".
  - `naves` is `"naves"` when `PATH` resolves `naves` to `current_exe()`, else the full path of `current_exe()`.
- The commands. The first two are verified with the installed programs on 2026-11-28; **[verify]** the others with
  their `--help` when building:

  | Agent | Remove (may fail) | Add |
  |---|---|---|
  | Claude Code | `claude mcp remove --scope user naves` | `claude mcp add --scope user naves -- <naves> mcp --attach` |
  | Mistral Vibe | `vibe mcp remove naves` | `vibe mcp add naves --transport stdio --command <naves> --arg mcp --arg --attach` |
  | OpenCode | none; `opencode mcp add` writes the entry anew **[verify]** | `opencode mcp add --global naves -- <naves> mcp --attach` |
  | Codex | `codex mcp remove naves` **[verify]** | `codex mcp add naves -- <naves> mcp --attach` **[verify]** |
  | Gemini CLI | `gemini mcp remove --scope user naves` **[verify]** | `gemini mcp add --scope user naves <naves> mcp --attach` **[verify]** |

  If an agent turns out to have no such command, that row says "Not supported: add `naves mcp --attach` in its
  settings by hand." No config file is written by Náves.
- The section, designed with `frontend-design` on 2026-11-28. Build it as drawn: it replaces phase 2's "Connection"
  block under the state line.

  ```
   ● On: clients with the connection can use this window.

   Use Náves from an agent you start yourself
   Claude Code     [ Add ]        ✓ In your user settings.
   Mistral Vibe    [ Add ]
   OpenCode        [ Add ]        ▲ opencode stopped with code 1: unknown flag --global
   Codex           Not installed
   Gemini CLI      Not installed
   This adds naves mcp --attach to the agent's own settings. An agent started
   in a project folder finds the editor that has that project open.

   Other clients
   [ Copy connection ]  Paste it into the client's user settings.
  ```

  - **Rows:**
    - A two-column grid like External tools: the agent's name in `strong()`, then the button or "Not installed".
    - Installed agents come first, in `CLIS` order; missing ones follow, in `weak()`, with no button.
    - The result sits on the row itself: `✓ In your user settings.` (ink) or `▲ …` (problem colour). There are no
      toasts or pop-ups. After a success the button reads "Add again" (it runs remove and add, to update the entry).
    - The lookup runs once when the tab opens, cached in `PrefsWindow`.
  - **Running:**
    - The button runs `add` on the agent runtime's blocking pool, never on the GUI thread.
    - While it runs, the button is disabled and reads "Adding…".
    - That is the only motion, and it answers the click.
  - **Words:** sentence case, no capitals for labels, no arrows. The heading is a sentence, not a label. A symbol
    plus words for every state, never colour alone, with `WidgetInfo` labels saying the same words.
  - **Access off:** the section still shows; one `weak()` line above the rows: "Agents can be added now; they reach
    the editor once you switch it on."

- [ ] **Step 1: Invoke `frontend-design:frontend-design`** and build to the drawing. Check the three row states and
  the access-off line with the label and role queries the tab tests already use.
- [ ] **Step 2: Failing tests.** Fake CLIs are scripts on a temp `PATH` that write their argv to a file and exit with
  a code the test chooses; they are Unix-only, `#[cfg(unix)]`.

  ```rust
  #[test] fn each_cli_gets_its_commands()      // commands(cli, "/x/naves") for all five equal the table above
  #[test] fn add_runs_remove_then_add()        // fake claude records two argv lines in order; Ok
  #[test] fn a_failing_add_says_why()          // fake exits 1 with "boom" on stderr -> Err("claude stopped with code 1: boom")
  #[test] fn a_hanging_add_is_stopped()        // a fake that waits on a fifo in the TempDir; the 30 s deadline made 1 s by a test-only seam -> Err("claude did not answer within …"), the fake is killed
  #[test] fn missing_clis_have_no_button()     // empty PATH: five "Not installed" rows, no "Add" button
  #[test] fn the_row_says_the_result()         // click Add on a fake that succeeds -> "In your user settings." and "Add again"
  ```
- [ ] **Step 3:** Run them and see them fail.
- [ ] **Step 4:** Implement.
- [ ] **Step 5:** Run them: PASS.
- [ ] **Step 6: Document.**
  - `settings.md`: the section.
  - `mcp.md`: "Adding Náves to an agent".
  - CHANGELOG → Added: "Settings → Agent adds Náves to Claude Code, Codex, Gemini CLI, Mistral Vibe or OpenCode with
    one click."
- [ ] **Step 7: Commit** `feat: add Náves to an agent's MCP settings from Settings → Agent`.

---

### Task 5: Agent settings: which agents Náves can start (data only)

**Files:**
- Modify: `crates/naves-core/src/prefs.rs` (`AgentPrefs` gets `use` and `agents`), the prefs tests,
  `fuzz/corpus/prefs_parse/` (a seed with agents)

**Interfaces:**
- Produces: `AgentPrefs { editor_access, #[serde(rename = "use")] pub use_agent: Option<String>, pub agents: Vec<AgentCommand>, other }`
  and `AgentCommand { pub id: String, pub name: String, pub command: PathBuf, pub args: Vec<String> }` (spec 5.7).
  - Limits: at most 32 agents; `id` 1 to 64 characters of `[a-z0-9-]`; `name` and each argument at most 1 024
    characters; at most 64 arguments.
  - A breach makes the section damaged, reported like the other prefs errors.
  - No environment and no keys in the settings (spec 5.7).
  - A fresh install has no agent.
  - The tab for editing them is phase 4.

- [ ] **Step 1: Failing tests:**

  ```rust
  #[test] fn agents_round_trip()            // two agents, use = "claude": save + load equal; nothing written when empty
  #[test] fn agent_limits_are_checked()     // 33 agents, id "Claude!", 65 args -> Err naming the field
  #[test] fn old_agent_sections_still_load() // a file with only editor_access, and one with unknown [agent] keys: kept
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run them: PASS.
- [ ] **Step 5: Commit** `feat: the settings can list ACP agents to start`. No user-visible change, so no CHANGELOG
  line; settings.md gets the keys in phase 4 with the tab.

---

### Task 6: The ACP client: start, initialize, session, end

**Files:**
- Create: `crates/naves/src/agent/client.rs` (`AgentClient`, the session task), `crates/naves/src/agent/events.rs`
  (`Command`, `Event`), and `crates/naves/examples/fake_acp_agent.rs` (a scripted ACP agent built with the crate;
  it reads its script from an argument)
- Modify: `crates/naves/src/agent/mod.rs`
- Test: unit tests in `client.rs` against an in-process fake (`Agent.v1()` on a duplex), and one test with the child
  process `fake_acp_agent`

**Interfaces:**
- Consumes: Task 1's `transport::lines`, Task 2's `McpEntry` and `AgentRuntime::handle`, and Task 5's `AgentCommand`.
- Produces:
  - `pub enum Command { Prompt { text: String, context: String }, Answer { request: u64, option: Option<String> }, Cancel, NewChat, Stop }`.
  - `pub enum Event { State(AgentState), Started { name: String, version: Option<String> }, Note(String), Text { message: u64, text: String }, Thought { message: u64, text: String }, ToolCall(ToolCallView), Plan(Vec<PlanStep>), Question(QuestionView), AuthNeeded(Vec<AuthMethodView>), TurnEnded { stop: String }, Error(String), Exited { stderr_tail: String } }`.
    The `*View` structs hold owned strings only, not SDK types; phase 4 draws them.
  - `pub enum AgentState { Starting, Ready, Working, Stopping, Stopped }`.
  - `AgentClient::start(rt: &Handle, agent: &AgentCommand, project: &Path, mcp: Option<McpEntry>, wake: impl Fn() + Send + Sync + 'static) -> Result<AgentClient, String>`.
    - The program is looked up first, giving the missing-program message of the Global Constraints.
    - It spawns `tokio::process::Command` with an argument list: the project as working folder, the stdio pipes,
      `kill_on_drop(true)`.
    - Standard error is read into a 64 KiB ring.
    - Then `initialize` (v1, no capabilities, client name `naves` and version), then `session/new` (cwd = project,
      `mcpServers` from `mcp` or empty).
    - It returns a handle with `send(Command)` (an unbounded channel; the commands are small) and
      `try_event() -> Option<Event>`.
    - Every event calls `wake()` (the GUI passes `ctx.request_repaint`).
  - `#[cfg(test)] AgentClient::start_in_process(rt, io: (impl AsyncRead, impl AsyncWrite), project, mcp, wake)` runs
    the same session task over an in-memory stream instead of a child, so that the unit tests and Task 8's GUI tests
    can drive a fake agent.
  - On `NewChat`: a new `session/new` in the same child when it is alive.
  - On `Stop` or drop: close stdin, wait 3 s, then kill. Never block the caller: the end runs in its own task.
  - When the child ends without being asked to, the event is `Exited` with the standard error tail.
  - `session/new` answering "authentication required" gives `AuthNeeded` with the agent's methods. Task 7 adds
    `Command::Authenticate`.

- [ ] **Step 1: Failing tests:**

  ```rust
  #[tokio::test] async fn a_session_starts_and_reports_the_agent()   // in-process fake: Started{name}, State(Ready)
  #[tokio::test] async fn another_protocol_version_is_refused()      // fake answers V2 -> Error with the Global Constraints text
  #[tokio::test] async fn a_missing_program_is_named()               // command "no-such-agent" -> Err containing "no-such-agent" and "Settings → Agent"
  #[tokio::test] async fn session_new_carries_the_folder_and_naves() // fake records the NewSessionRequest: cwd == project, one mcp server "naves" with args mcp --attach <name>
  #[tokio::test] async fn without_editor_access_the_list_is_empty()  // mcp = None: empty mcpServers and the Note text
  #[tokio::test] async fn a_child_that_will_not_leave_is_killed()    // fake_acp_agent with the script "ignore-stdin-close"; Stop; with tokio::time::pause + advance 3 s the child is gone (try_wait is Some)
  #[tokio::test] async fn a_child_that_dies_is_reported()            // script "exit-after-init 3" writing "oops" to stderr -> Exited{stderr_tail contains "oops"}
  #[tokio::test] async fn the_real_child_gets_the_folder()           // fake_acp_agent child: it reports its cwd and its mcpServers via stderr; checked; after Stop the child is gone
  ```
  - The child-process tests find the example binary next to the test executable:
    `std::env::current_exe()` → `../examples/fake_acp_agent`. `cargo test` builds the examples. If the binary is
    missing, the test fails with a message naming `cargo build --examples`.
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run them: PASS.
- [ ] **Step 5: Commit** `feat: an ACP client that starts an agent in the project folder`.

---

### Task 7: The ACP client: prompts, updates, questions, stop, login

**Files:**
- Modify: `crates/naves/src/agent/client.rs`, `crates/naves/src/agent/events.rs`, `crates/naves/examples/fake_acp_agent.rs`

**Interfaces:**
- Produces:
  - **`Prompt { text, context }`:** sends `session/prompt` with two text blocks, `context` first and then `text`
    (spec 5.4). `State(Working)` then follows, and `TurnEnded` with the stop reason when the answer arrives.
  - **`session/update` → events:**
    - agent message chunks → `Text`, appended per message id;
    - thought chunks → `Thought`;
    - `tool_call` and `tool_call_update` → `ToolCall { id, title, kind, status, content: Vec<ToolContentView> }`,
      where `ToolContentView` is `Text`, `Image { mime, bytes }` (image data at most 8 MiB, else a `Text` note) or
      `Diff { path, old, new }`;
    - plans → `Plan`;
    - anything else is ignored with a `debug` log line;
    - per message, text over 1 MiB is cut with "… (cut)" and nothing more of it is kept.
  - **`session/request_permission`:** sends `Question { request, title, options: Vec<(id, name, kind)> }` and waits
    for `Answer { request, option }`. `None` answers "cancelled". So does a `Cancel`, `NewChat`, `Stop` or the end
    of the turn while it waits. A second `Answer` to the same request is ignored.
  - **`Cancel`:** sends `session/cancel`. If no `TurnEnded` comes within 5 s, the event is
    `Note("The agent did not stop. Start it again?")` and the state stays `Working`. Phase 4 offers "Start again".
  - **`Authenticate { method }`:** calls `authenticate` (120 s), then retries `session/new`. A failure gives
    `Error("Log in with {program} itself first, then start again: {message}")`.
- Caps: the 1 MiB text cap per message here. The 4 000-entry cap lives in the conversation (Task 8). The 16 MiB line
  cap comes from Task 1.

- [ ] **Step 1: Failing tests** (in-process fake unless noted):

  ```rust
  #[tokio::test] async fn a_streamed_answer_arrives_in_order()      // three chunks -> Text events concatenating to the fake's text; TurnEnded{stop: "end_turn"}
  #[tokio::test] async fn the_context_goes_before_the_text()        // fake records the PromptRequest blocks: [context, text]
  #[tokio::test] async fn tool_calls_and_plans_become_events()      // a tool_call, an update to completed with a diff, a plan -> matching views
  #[tokio::test] async fn a_question_gets_the_users_answer()        // Question, Answer(Some("allow-once")) -> the fake saw Selected("allow-once")
  #[tokio::test] async fn a_question_is_cancelled_when_the_turn_ends() // Question pending, then Cancel -> the fake saw Cancelled; also NewChat and Stop variants
  #[tokio::test] async fn a_stuck_cancel_offers_a_restart()         // fake ignores session/cancel; paused clock + 5 s -> the Note text
  #[tokio::test] async fn a_flood_stays_within_the_caps()           // 2 MiB of chunks in one message -> its text is 1 MiB + "… (cut)"; a 16 MiB + 1 line -> Error with the 16 MiB text and Exited/Stopped
  #[tokio::test] async fn login_is_offered_and_used()               // session/new answers auth required -> AuthNeeded; Authenticate -> session/new retried -> Ready
  #[tokio::test] async fn garbage_from_the_agent_ends_the_session() // a line "not json" -> Error, no panic
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run them: PASS.
- [ ] **Step 5: Commit** `feat: the ACP client streams answers, tool calls and questions`.

---

### Task 8: The conversation in the editor, and reading the files again after a turn

**Files:**
- Create: `crates/naves/src/gui/conversation.rs` (`Conversation`, data only)
- Create: `crates/naves/src/gui/agent_chat.rs` (`impl NavesApp`: start, send, poll, end)
- Modify: `crates/naves/src/gui/mod.rs` (fields; poll in `tick()`; end on close),
  `crates/naves/src/gui/edit/mod.rs` (`EditSession::adopt(edits: WayEdits) -> one undo step`)
- Create: `crates/naves/src/gui/tests/agent_chat.rs`
- Modify: `CHANGELOG.md` (no manual page yet: nothing to see before phase 4)

**Interfaces:**
- Produces:
  - **`Conversation`:**
    - `entries: VecDeque<Entry>`, at most 4 000; the oldest are dropped and counted in `dropped: usize`;
    - `Entry` is `User { text, context }`, `Agent { message, text }`, `Thought`, `Tool(ToolCallView)`, `Plan`,
      `Question(QuestionView, answered: Option<String>)` or `Note(String)`;
    - `state: AgentState`, `agent_name`.
    - `Conversation::apply(&mut self, event: Event)` is the only way events change it.
  - **`NavesApp` methods:**
    - `agent_start(&mut self, ctx)` uses `prefs.agent.use_agent` in `prefs.agent.agents`. With none, it sets the
      note "No agent is set up. Choose one in Settings → Agent." (spec 5.6).
    - `agent_send(&mut self, text)` builds the context block: the project's name, the view rectangle, the active
      level, the selection and the pointer, one line each, in the words of `view_get`. It starts the agent on the
      first message (spec: "the agent starts with the first message").
    - `agent_answer`, `agent_cancel`, `agent_new_chat`, `agent_stop`. Closing the project or the window stops it.
  - **After every `TurnEnded`** (spec 5.4):
    - If `naves.toml` changed on disk and differs from the form, the form takes it (as `adopt_saved_imagery` does
      for the imagery list) and `settings_changed()` runs.
    - If `edits/ways.toml` changed and differs from the session's edits:
      - when it parses, it becomes one undo step (`EditSession::adopt`);
      - when it does not, it becomes a Problems row "The agent left edits/ways.toml damaged: {error}. The editor
        keeps its edits; Ctrl+Z still works." The file is not overwritten until the next edit.
- Polling: `tick()` drains `try_event` (at most 256 per frame), so it works with the window hidden, like phase 2's
  requests.

- [ ] **Step 1: Failing tests** (`agent_chat.rs`, with the in-process fake agent wired through a test seam
  `AgentClient::start_in_process`):

  ```rust
  #[test] fn the_first_message_starts_the_agent()       // no client before; agent_send -> Starting then Ready; the fake got the prompt
  #[test] fn no_agent_set_up_says_where()               // empty agents -> the Note text, no process
  #[test] fn the_context_block_says_what_is_shown()     // view, level, selection set -> the block lists them
  #[test] fn the_conversation_keeps_its_cap()           // 4 001 events -> 4 000 entries, dropped == 1
  #[test] fn an_edit_file_changed_by_the_agent_is_one_undo_step() // the fake writes edits/ways.toml during the turn; after TurnEnded the session has it; undo restores the old file
  #[test] fn a_damaged_edit_file_is_a_problem()         // the fake writes garbage -> the Problems row text; session edits unchanged
  #[test] fn a_project_changed_by_the_agent_is_read_again() // the fake writes naves.toml with scale.height 0.7 -> form shows it
  #[test] fn closing_the_project_stops_the_agent()      // drop the app: the fake saw its stdin close
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run them, `gui::`, and `--test mcp`: PASS.
- [ ] **Step 5: CHANGELOG** → Added: "The editor can start an ACP agent in the project folder and hand it its MCP
  server (the chat window follows)."
- [ ] **Step 6: Run the whole check.**

  Run: `systemd-run --user --scope -p MemoryMax=24G -p CPUQuota=800% env CARGO_BUILD_JOBS=8 make check`
  Expected: every step passes, and coverage is at or above 85 %.
- [ ] **Step 7: Commit** `feat: the editor keeps the agent's conversation and follows its file changes`.
