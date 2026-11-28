<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Agent chat, phase 2: the editor's MCP server — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The running editor serves its own MCP server on a local endpoint, so that any MCP client given
`naves mcp --attach <endpoint>` works in the open editor: it sees what is shown, moves the view, and its road edits
are drawn at once and undone with Ctrl+Z.

**Architecture:** A second host, `Host::Editor(EditorHost)`, answers every tool call by sending an
`EditorRequest` to the GUI thread over a bounded channel and waiting for a one-shot reply with a deadline. The GUI
drains the requests at the start of each frame and answers from `NavesApp`; heavy work (rendering, counting) still
runs in the tools, on the blocking pool, from the `Arc`s the GUI hands out. A tokio runtime owned by the editor
listens on a Unix socket in a 0700 directory (Windows: a named pipe that rejects remote clients); a client must
send a random token as its first line. `naves mcp --attach` is a byte bridge between standard streams and that
endpoint.

**Tech Stack:** Rust 1.99, egui/eframe 0.37 with `egui_kittest`, tokio (`net`, `io-util`, already enabled through
rmcp's `transport-io`), rmcp 3.9, `getrandom` 0.4 and `subtle` 2.6 (both already in `Cargo.lock`).

**Spec:** `docs/superpowers/specs/2026-11-28-agent-chat-design.md`, sections 5.1, 5.2, 5.3 (`view_get`,
`view_go`, server instructions), 5.7 (`editor_access` only), 5.8, 6 (editor host, endpoint and bridge), 7 phase 2.
Phase 1 is on `main` (`d38842c`): `crates/naves/src/mcp/{mod,host,roads}.rs`.

## Global Constraints

- AGENTS.md in full (test first, no panics on untrusted input, `#[expect(lint, reason = "…")]`, `thiserror` in
  libraries, `tracing` not `println!` in libraries, atomic writes, deterministic output, a fuzz target for every
  parser of untrusted input, docs + CHANGELOG in the commit that changes behaviour). UI work in Task 7 starts by
  invoking the `frontend-design:frontend-design` skill (AGENTS.md, *User interface*).
- Every tool keeps its name, arguments and result shape in both hosts; `crates/naves/tests/mcp.rs` (standalone)
  keeps passing, its tool list unchanged — `view_get` and `view_go` are **not** in the standalone tool list.
- The agent's edits go through `EditSession::apply` (`NavesApp::edit_way`): one edit is one undo step, saved
  atomically, drawn at once, the status line shows "● Edited: press Ctrl+R to rebuild.". No second edit path.
- The GUI never blocks on the agent and never renders or counts for it: a request is answered from state the GUI
  holds (`Arc`s, small values), within a frame.
- Deadlines (spec 5.8): a light request 10 s; a wait for the map, the source or the roads 120 s (**[my call]**:
  the spec names no number; road generation on a 2048 map takes about a minute); a build has no host deadline (it
  has its own); the token line 5 s. A missed deadline is a tool error, never a hang.
- Token: 32 bytes from `getrandom`, written as 64 lower-case hex digits plus `\n`, compared with
  `subtle::ConstantTimeEq`; read at most 128 bytes for the line. Neither the token nor the endpoint name is ever
  logged, put in an error message or in the settings file. The environment variable is `NAVES_MCP_TOKEN`.
- Endpoint: Unix — `mcp.sock` in a new directory made with `tempfile::Builder::new().prefix("naves-")` under
  `$XDG_RUNTIME_DIR` when it is set and is a directory, else under `std::env::temp_dir()`, mode set to `0o700`
  explicitly, removed when the editor closes. Windows — `\\.\pipe\naves-mcp-<32 hex digits from getrandom>`,
  `ServerOptions::new().reject_remote_clients(true)`, `first_pipe_instance(true)` for the first instance. Nothing
  listens on TCP.
- The setting is per user: `[agent] editor_access = true` (default `true`, spec 5.7) in the settings file; unknown
  keys under `[agent]` are kept (phase 4 adds `use` and `agents`).
- Builds and tests on this machine: `CARGO_BUILD_JOBS=12`, wrapped as
  `systemd-run --user --scope -p MemoryMax=24G -p CPUQuota=1200% <cmd>` (linux-basics skill). Temporary files only
  under `/tmp` or `/var/tmp`. Tests write only under a `TempDir`, no `sleep` to wait for state (poll with
  `testing::HANG_GUARD`).

## Review Focus

1. **The editor closes while a tool call waits:** the call ends with "The editor has closed." and the bridge exits;
   nothing hangs. Test in Task 4 (`a_call_after_the_editor_closed_is_an_error`).
2. **An agent edit while the user is drawing or dragging:** the user's half-drawn line and a held drag survive the
   agent's edit, and finishing the line still works. Test in Task 4 (`an_agent_edit_keeps_the_users_drawing`).
3. **The agent deletes the selected way:** the selection must not point at a way that is gone (no panel for a
   missing way, no stale highlight). Test in Task 4 (`an_agent_delete_clears_a_stale_selection`).
4. **A client that connects and never sends the token:** other clients are still served; the silent one is closed
   after 5 s. Test in Task 2 (`a_silent_client_does_not_block_others`).
5. **The token leaks:** the bridge's error output and the editor's log never contain the token, the endpoint name
   or the token's hex. Test in Task 3 (`the_bridge_never_prints_the_token`) and Task 7
   (`the_log_never_holds_the_token`).

---

### Task 1: Shared data the editor can hand out (refactor)

**Files:**
- Modify: `crates/naves/src/gui/worker.rs` (`MapData` fields become `Arc`)
- Modify: `crates/naves/src/gui/edit/mod.rs` (`EditSession.source: Arc<Source>`, `apply` generic)
- Modify: every use site the compiler names (`gui/*.rs`, `gui/levels/*.rs`, `gui/tests/*.rs`)

**Interfaces:**
- Produces:
  - `gui::worker::MapData { pub heightmap: Arc<Heightmap>, pub surfaces: Arc<SurfaceGrid>, pub imagery: Option<Arc<LoadedImagery>> }`
  - `EditSession { pub source: Arc<Source>, … }`; mutation through `Arc::make_mut` in `apply`, `undo`, `redo`
    (`Source: Clone` already); `EditSession::source_arc(&self) -> Arc<Source>`.
  - `EditSession::apply<T>(&mut self, dir: &Path, op: impl FnOnce(&mut WayEdits, &Source) -> Result<T, EditsError>) -> Result<T, String>`
    (same error texts; existing callers use `T = ()`).

- [ ] **Step 1: Make the change.** Fields to `Arc`, construction sites wrap with `Arc::new`; readers keep working
  through `Deref`. `apply` returns the op's value after the save. No behaviour change.
- [ ] **Step 2: Run the GUI and MCP tests**

  Run: `cargo test -p naves --locked --bin naves gui::` and `cargo test -p naves --locked --test mcp`
  Expected: PASS, no test changed except for type adjustments the compiler demands.
- [ ] **Step 3: Lint** — `cargo clippy -p naves --all-targets --locked -- -D warnings`: clean.
- [ ] **Step 4: Commit** — `refactor: the editor's map data and edit session are shared, not copied`

---

### Task 2: The token and the endpoint

**Files:**
- Create: `crates/naves-core/src/mcp_token.rs` (pure: the token and its line), `pub mod mcp_token;` in `lib.rs`
- Create: `crates/naves/src/mcp/endpoint.rs` (bind, accept, authenticate, serve, connect; `#[cfg(unix)]` and
  `#[cfg(windows)]` halves)
- Modify: `crates/naves-core/Cargo.toml` (`cargo add getrandom subtle -p naves-core`)
- Modify: `docs/research/2026-11-04-dependency-reviews.md` (reviews of `getrandom` and `subtle`)
- Create: `fuzz/fuzz_targets/mcp_token_line.rs`, `fuzz/corpus/mcp_token_line/{valid,short,long,no-newline,not-hex}`;
  `[[bin]]` in `fuzz/Cargo.toml`; `mcp_token_line_seeds` in `crates/naves-core/tests/fuzz_seeds.rs`
- Test: `crates/naves-core/tests/mcp_token.rs`; unit tests in `endpoint.rs` (`#[cfg(test)] mod tests`, tokio tests)

**Interfaces:**
- Produces (`naves_core::mcp_token`):
  - `pub const TOKEN_ENV: &str = "NAVES_MCP_TOKEN";`, `pub const MAX_LINE: usize = 128;`
  - `pub struct Token([u8; 32])` — `Debug` prints `Token(…)`, no `Display`, no `Serialize`.
  - `Token::generate() -> Result<Token, TokenError>` (`getrandom::fill`), `Token::to_hex(&self) -> String`,
    `Token::from_hex(&str) -> Result<Token, TokenError>`
  - `Token::matches_line(&self, line: &[u8]) -> bool`: `line` is the bytes before `\n`; `true` only for exactly
    64 lower-case hex digits that decode to this token, compared in constant time.
  - `TokenError` (`thiserror`): "the token is not 64 hex digits" / "the system has no random numbers: {0}".
- Produces (`crate::mcp::endpoint`):
  - `pub struct Endpoint` (owns the listener and, on Unix, the `TempDir`); `Endpoint::bind(token: Token) -> std::io::Result<Endpoint>` (inside a tokio runtime), `Endpoint::name(&self) -> &str`.
  - `pub trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}` with a blanket impl; `pub type Stream = Box<dyn Duplex>;`
  - `pub async fn serve(endpoint: Endpoint, make_host: impl Fn() -> Host + Send + Sync + 'static)`: accepts until
    the endpoint is dropped or the runtime stops; each connection gets its own task that reads the token line
    (≤ `MAX_LINE` bytes, 5 s), closes the connection on a wrong or missing line, else serves
    `NavesMcp::new(make_host())` on it. Several connections at once.
  - `pub async fn connect(name: &str, token: &Token) -> std::io::Result<Stream>`: connects and sends the line.

- [ ] **Step 1: Review the two crates** (AGENTS.md *Dependencies*: source, advisories, `unsafe`, maintenance,
  licence, build on Linux and Windows) and write both reviews into the dependency-reviews file. Neither adds a
  crate to `Cargo.lock`; say so.
- [ ] **Step 2: Write the failing tests.**

  ```rust
  // crates/naves-core/tests/mcp_token.rs
  #[test] fn a_token_matches_its_own_line()            // generate, to_hex, matches_line(hex.as_bytes()) == true
  #[test] fn a_token_rejects_other_lines()             // another token's hex, upper-case hex, 63 and 65 digits, "", 64 'g' -> false
  #[test] fn hex_round_trips()                         // from_hex(to_hex(t)) matches t's line; from_hex("xyz") is Err
  #[test] fn debug_hides_the_token()                   // format!("{t:?}") does not contain t.to_hex()
  // endpoint.rs, #[tokio::test], served with a StandaloneHost on a synthetic project in a TempDir
  async fn a_right_token_is_served()                   // connect + rmcp client: project_get returns the project
  async fn a_wrong_token_is_closed()                   // raw connect, send another token's line: read returns EOF, no bytes
  async fn a_silent_client_does_not_block_others()     // one raw connect that sends nothing; a second client is served at once;
                                                       // with tokio::time::pause + advance(6 s) the silent one reads EOF
  async fn two_clients_at_once()                        // two rmcp clients on one endpoint both get project_get
  #[cfg(unix)] async fn the_socket_directory_is_private() // metadata of the socket's parent: mode & 0o777 == 0o700
  #[cfg(unix)] async fn the_directory_goes_with_the_endpoint() // drop the endpoint: the parent directory no longer exists
  ```
- [ ] **Step 3: Run them to see them fail** — `cargo test -p naves-core --locked --test mcp_token` and
  `cargo test -p naves --locked --bin naves mcp::endpoint`: FAIL to compile.
- [ ] **Step 4: Implement** `mcp_token.rs` and `endpoint.rs`. Unix: `tokio::net::UnixListener`; Windows:
  `tokio::net::windows::named_pipe` with a new server instance created before each `connect().await` returns.
  Accept errors are logged with `tracing::warn!` without the name.
- [ ] **Step 5: Run the tests** — same commands: PASS. Also `cargo check -p naves --locked --target x86_64-pc-windows-gnu`
  if that target is installed (say in the report if it is not).
- [ ] **Step 6: Fuzz target** `mcp_token_line`: a fixed token (`from_hex` of 64 `a`), `matches_line(data)`; seeds
  `valid` (64 `a`) and one per refusal; the seed test asserts `matches == (name == "valid")`. Run it the Makefile's
  way (`cargo +nightly fuzz run --target "$(rustc +nightly -vV | sed -n 's/^host: //p')" mcp_token_line …
  -- -max_total_time=10`).
- [ ] **Step 7: `make deny`, `make reuse`, clippy, fmt; commit** — `feat: a private, token-guarded endpoint for the
  MCP server` (the commit message carries the review summary of both crates).

---

### Task 3: `naves mcp --attach`

**Files:**
- Modify: `crates/naves/src/cli.rs` (`Mcp { dir: Option<PathBuf>, attach: Option<String> }`), `crates/naves/src/mcp/mod.rs` (`pub async fn attach(name: &str) -> anyhow::Result<()>`)
- Create: `crates/naves/tests/mcp_attach.rs` (`#![cfg(unix)]`)
- Modify: `docs/manual/src/cli.md`, `docs/manual/src/mcp.md`, `CHANGELOG.md`

**Interfaces:**
- Consumes: `endpoint::connect`, `naves_core::mcp_token::{Token, TOKEN_ENV}`.
- Produces: `naves mcp --attach <endpoint>`; `--attach` and a folder together are a clap conflict; neither is the
  error "give a project folder, or --attach <endpoint> to use a running editor". The bridge reads the token from
  `NAVES_MCP_TOKEN` (missing or malformed: "NAVES_MCP_TOKEN is not set or is not a Náves token"), connects, then
  `tokio::io::copy_bidirectional` between `tokio::io::join(stdin(), stdout())` and the stream until either side
  closes; exit 0 then. Cannot connect: "cannot reach the Náves editor: it is not running, or Settings → Agent →
  Let agents use the editor is off" — the endpoint name is not in it.

- [ ] **Step 1: Write the failing tests** in `mcp_attach.rs`. The test plays the editor itself: a `UnixListener` in a
  `TempDir`, it reads the first line, checks it equals the token it put into the child's environment, then echoes
  every byte. Child env as in `tests/mcp.rs` (`HOME`, `XDG_*` to temp dirs).

  ```rust
  #[tokio::test] async fn the_bridge_sends_the_token_then_copies_both_ways()
  // child stdin "hello\n" -> child stdout "hello\n"; the listener saw the token line first
  #[tokio::test] async fn the_bridge_exits_when_the_editor_closes()     // listener drops the connection -> child exits 0 (wait with a generous deadline, 10 min, as `HANG_GUARD`)
  #[tokio::test] async fn the_bridge_says_the_editor_is_not_running()   // path with no listener -> exit != 0, stderr has "cannot reach the Náves editor"
  #[tokio::test] async fn the_bridge_never_prints_the_token()           // the three cases above: neither stdout nor stderr contains the token or the socket path
  #[tokio::test] async fn the_bridge_needs_the_token()                  // no NAVES_MCP_TOKEN -> exit != 0, stderr names NAVES_MCP_TOKEN
  #[test] fn attach_and_a_folder_conflict()                             // assert_cmd: `naves mcp <dir> --attach x` fails
  ```
- [ ] **Step 2: Run them to see them fail** — `cargo test -p naves --locked --test mcp_attach`: FAIL.
- [ ] **Step 3: Implement** the clap change and `attach`; `run_mcp` dispatches on the two forms.
- [ ] **Step 4: Run** `cargo test -p naves --locked --test mcp_attach --test mcp --test cli`: PASS.
- [ ] **Step 5: Document.** `cli.md`: a `naves mcp` section with both forms (it has none today); `mcp.md`: "Two ways
  to run it" (a project folder, or the running editor through `--attach`, set up in Task 7); `CHANGELOG.md` → Added:
  "`naves mcp --attach` connects an MCP client to a running editor." The `clap` help and `cli.md` say the same.
- [ ] **Step 6: Commit** — `feat: naves mcp --attach, the bridge to a running editor`

---

### Task 4: The editor host: requests, light answers, edits

**Files:**
- Create: `crates/naves/src/mcp/editor.rs` (`EditorHost`, `EditorRequest`, `EditorCalls`, `editor_link`)
- Modify: `crates/naves/src/mcp/host.rs` (`Host::Editor(EditorHost)`; every method forwards; `instructions`)
- Create: `crates/naves/src/gui/agent.rs` (`impl NavesApp { pub(super) fn answer_agent(&mut self) }`)
- Modify: `crates/naves/src/gui/mod.rs` (`agent_calls: Option<EditorCalls>` field; `answer_agent()` right after
  `poll_background()` in `show`)
- Create: `crates/naves/src/gui/tests/agent.rs` (kittest + an rmcp client on `tokio::io::duplex`)

**Interfaces:**
- Consumes: Task 1's `EditSession::apply<T>` and `source_arc`.
- Produces (`crate::mcp::editor`):
  - `pub type Reply<T> = tokio::sync::oneshot::Sender<T>;`
  - `pub type EditOp = Box<dyn FnOnce(&mut WayEdits, &Source) -> Result<(), EditsError> + Send>;`
  - `pub enum EditorRequest { Project(Reply<Project>), SetProject { path: String, value: serde_json::Value, reply: Reply<Result<Project, String>> }, Source(Reply<Ready<Arc<Source>>>), Edit { op: EditOp, reply: Reply<Result<Arc<Source>, String>> } }` — Task 5 and 6 add variants.
  - `pub enum Ready<T> { Now(T), NotYet(String), Failed(String) }` (`NotYet` carries the words for a deadline miss).
  - `pub struct EditorCalls` (the receiving end; `pub fn try_next(&self) -> Option<EditorRequest>`).
  - `#[derive(Clone)] pub struct EditorHost` with `editor_link(ctx: egui::Context) -> (EditorHost, EditorCalls)`;
    a `std::sync::mpsc::sync_channel(64)`; a full queue is "The editor is busy, try again"; every send calls
    `ctx.request_repaint()`.
  - `EditorHost` implements the `Host` methods of phase 1 (`project`, `set_project_value`, `source`, `edit_ways`;
    `map`, `build`, `fetch_imagery` in Task 5) and `instructions()`.
- GUI rules (`gui/agent.rs`):
  - `answer_agent` answers at most 32 requests per frame (the rest wait for the next frame, which it requests).
  - `Project` → `self.form.project.clone()`. `SetProject` → `Project::with_value` on a clone; on success it becomes
    `self.form.project` and `settings_changed()` runs (the settings panel shows it, the heightmap reloads); a value
    the form refuses is the error text.
  - `Source` → `Now(session.source_arc())` when the session is ready; `NotYet("The map data is still being read")`
    while it loads; `Failed(...)` for `EditState::Failed` and for `EditState::None` ("The project has no elevation
    data yet: add DEM files to sources.dem").
  - `Edit` → `self.edit_way(op)` (an error is also a Problems row, as for a hand-made edit), reply the new
    `source_arc()`. After it, a selection whose way or node is no longer in the session is cleared.
  - `edit_ways<T>` in `EditorHost` wraps the caller's op so its `T` goes back through a second oneshot; it holds the
    host's own `writes` (`Arc<tokio::sync::Mutex<()>>`, owned guard) only around the request, so agent edits run in
    order.
- Deadlines: `ask` waits 10 s; `source` re-asks every 200 ms on `NotYet` up to 120 s (`tokio::time::sleep` in the
  host is fine: it is production code, not a test). A dropped `EditorCalls` (editor closed) makes `send` or the
  reply fail: "The editor has closed."
- Instructions (editor): as the standalone text, plus: `view_get` says what the user sees ("here", "the shown
  area"); edits appear on the map at once and the user can undo each with Ctrl+Z; a rebuild (Ctrl+R) shows them in
  the generated roads.

- [ ] **Step 1: Write the failing tests** in `gui/tests/agent.rs`. Helper: a multi-thread tokio runtime, an app on
  the `with_roads` fixture with `agent_calls` from `editor_link(harness ctx)`, the server
  `NavesMcp::new(Host::Editor(host)).serve(server_half)` and an rmcp client on the other half of
  `tokio::io::duplex(1 << 20)`; `agent_call(harness, rt, client, tool, args)` spawns the call on the runtime and
  steps the harness until the call's `JoinHandle` is finished (deadline `HANG_GUARD`).

  ```rust
  #[test] fn project_get_answers_from_the_editor()        // project_get == the form's project (name changed in the form first, unsaved-but-valid)
  #[test] fn project_set_shows_in_the_settings_panel()     // project_set scale.height 0.75 -> app.form.project.scale.height == 0.75 and naves.toml has it
  #[test] fn road_modify_is_one_undo_step()                // road_modify tags of a way -> session has the edit, edits/ways.toml has by = "ai";
                                                           // app.undo() -> the way's tags are as before, the file too
  #[test] fn user_and_agent_edits_undo_in_order()          // user edit (change_way), agent road_delete, undo -> way back, undo -> user edit gone
  #[test] fn an_agent_edit_keeps_the_users_drawing()       // app.drawing has 2 points; agent road_add elsewhere; drawing still 2 points; finish_drawing adds the way
  #[test] fn an_agent_delete_clears_a_stale_selection()    // select way W; agent road_delete W; app.selection is None (or has no target)
  #[test] fn the_status_line_says_edited_after_an_agent_edit() // status_text() == EDITED_NOTICE
  #[test] fn a_call_after_the_editor_closed_is_an_error()  // drop app (and its EditorCalls); road_add -> is_error, text "The editor has closed."
  #[test] fn a_source_call_waits_for_the_map_data()        // call roads_list while the source job runs; it answers once the job ends (not "not yet")
  #[test] fn the_editor_explains_itself()                  // peer_info().instructions contains "view_get" and "Ctrl+Z"
  ```
- [ ] **Step 2: Run them to see them fail** — `cargo test -p naves --locked --bin naves gui::tests::agent`: FAIL.
- [ ] **Step 3: Implement** `editor.rs`, the `Host::Editor` arms and `gui/agent.rs`.
- [ ] **Step 4: Run** the agent tests, then `cargo test -p naves --locked --bin naves gui::` and `--test mcp`: PASS.
- [ ] **Step 5: Commit** — `feat: an MCP host that works in the running editor` (no user-visible change yet: nothing
  connects to it before Task 7; no CHANGELOG line).

---

### Task 5: The editor host: the map, the build, imagery

**Files:**
- Modify: `crates/naves/src/mcp/editor.rs`, `crates/naves/src/mcp/host.rs`, `crates/naves/src/gui/agent.rs`,
  `crates/naves/src/gui/mod.rs` (build replies), `crates/naves/src/gui/imagery.rs` (`adopt_saved_imagery`)
- Modify: `crates/naves/src/gui/tests/agent.rs`

**Interfaces:**
- Consumes: Task 4's `EditorRequest`, `Ready`, `ask`; Task 1's `Arc` fields of `MapData`.
- Produces — new variants:
  - `Map { needs: MapNeeds, reply: Reply<Ready<host::MapData>> }`: `Now` with the `Arc`s of
    `HeightmapState::Ready` (heightmap, `Some(surfaces)`, imagery) and, when `needs.roads`, of `RoadsState::Ready`.
    `NotYet` while the heightmap loads or the roads generate. When `needs.roads` and the session is `dirty` (edits
    the roads were not built from), the GUI calls `regenerate()` first and answers `NotYet("The roads are being
    generated again after the edits")` — **[my call]**: in the editor the roads tools see the edits, as phase 1's
    standalone server does. `RoadsState::NoOsm` → `roads: None`; `ToolsMissing(t)` → `Failed("Roads need dayzmake: {t}")`; `Failed(e)` → `Failed(e)`.
  - `Build(Reply<Result<(BuildOutput, Vec<String>), String>>)`: refused with "A build is already running" while one
    runs, and while the form has an error (its text); else `start_build()` and the reply is kept in
    `NavesApp.build_replies`, answered in `poll_background` with a clone of the `BuildOutput` and the progress lines
    of that build, or the failure text. The Build tab shows the build as if the button had been pressed.
  - `FetchStarting(Reply<Result<(), String>>)`: "A fetch is already running in the editor" while `self.fetch` runs.
  - `ImageryAdded(Reply<()>)`: runs `adopt_saved_imagery()` — the block `poll_fetch` runs on `FetchMsg::Done`
    (form takes `sources.imagery` from the file, `settings_changed()`), moved into its own method and used by both.
  - `EditorHost::fetch_imagery`: `FetchStarting`, then the same `fetch` call as the standalone host in the blocking
    pool (with the editor's project folder), then `ImageryAdded`.
- Map waits re-ask every 200 ms up to 120 s; the words of the last `NotYet` are the error after the deadline.

- [ ] **Step 1: Write the failing tests** (same helper as Task 4; fakes from `naves_export::testing::FakeEnv` for the
  tools, as `the_build_button_shows_progress_and_the_result` does):

  ```rust
  #[test] fn render_topdown_draws_the_editors_map()     // after the heightmap is ready: render_topdown hillshade returns a PNG of the asked width
  #[test] fn heightmap_stats_match_the_editor()         // min/max equal the GUI's heightmap min_max()
  #[test] fn roads_stats_rebuild_after_an_agent_edit()  // roads ready; agent road_delete; roads_stats waits and differs from before; session.dirty == false
  #[test] fn a_build_from_the_agent_shows_in_the_build_tab() // build -> result has mod_dir; app.log has the Result line
  #[test] fn a_second_build_is_refused()                // start_build() by hand, then the tool -> "A build is already running"
  #[test] fn a_fetch_while_the_editor_fetches_is_refused() // fetching_app with a job running -> imagery_fetch error text
  ```
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the agent tests, `gui::` and `--test mcp`: PASS.
- [ ] **Step 5: Commit** — `feat: the editor answers the map, build and imagery tools`

---

### Task 6: `view_get` and `view_go`

**Files:**
- Modify: `crates/naves/src/mcp/mod.rs` (two tools; the standalone router drops them with `ToolRouter::remove_route`),
  `crates/naves/src/mcp/editor.rs` (`ViewGet`, `ViewGo` requests), `crates/naves/src/mcp/host.rs`,
  `crates/naves/src/gui/agent.rs`
- Modify: `crates/naves/src/gui/tests/agent.rs`, `crates/naves/tests/mcp.rs` (assert the standalone list has
  neither), `docs/manual/src/mcp.md`

**Interfaces:**
- Produces:
  - `editor::ViewState` (`Serialize`): `{rect: {x0, y0, x1, y1}, level, base_map, layers, tool, selection, pointer}` —
    `rect` from the active view's `focus()` and the aspect of `map_rect` (the focus span is the shorter side), the
    whole map when there is no focus yet; `level` = `panel.active.id()`; `base_map` = `stack::overlay_id(panel.base)`;
    `layers` = the ids of `panel.on` in order; `tool` = `self.tool.0`; `selection` = `null` or
    `{level, title, at: [x, y], way: "<id>"|null, node: "<id>"|null}`; `pointer` = `null` or `[x, y]` from `hover`.
    Numbers rounded to 0.01 m.
  - `ViewGoParams { x0, y0, x1, y1, x, y: Option<f64> }` — exactly the four or exactly the two, finite; a rectangle
    needs `x0 < x1`, `y0 < y1`. The rectangle is fitted into the view: with aspect `a = width / height` of `map_rect`,
    `span = if a >= 1 { (y1 - y0).max((x1 - x0) / a) } else { (x1 - x0).max((y1 - y0) * a) }`, centre the middle;
    the point form keeps the span. Errors: "give x0, y0, x1, y1 or x, y", "the rectangle is empty or not finite".
  - `view_go` returns the `view_get` answer after the move. The standalone host answers both with "only in the
    editor" (unreachable, since the tools are not listed there).

- [ ] **Step 1: Write the failing tests.**

  ```rust
  #[test] fn view_get_reports_the_view_and_the_selection() // set focus, panel.active = Roads, select a way, hover set: every field as set
  #[test] fn view_get_without_selection_has_nulls()        // selection and pointer are null
  #[test] fn view_go_frames_a_rectangle()                  // view_go 100,100,300,200 -> the result's rect contains the asked one; centre (200,150)
  #[test] fn view_go_to_a_point_keeps_the_span()           // span before == span after
  #[test] fn view_go_refuses_half_a_rectangle()            // x0 only -> the error text
  // crates/naves/tests/mcp.rs
  #[tokio::test] async fn the_standalone_server_has_no_view_tools() // tool list has neither view_get nor view_go
  ```
- [ ] **Step 2: Run them to see them fail.**
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the agent tests, `gui::`, `--test mcp`: PASS.
- [ ] **Step 5: Document** in `mcp.md`: rows for `view_get` and `view_go` (editor only).
- [ ] **Step 6: Commit** — `feat: view_get and view_go, what the editor shows and moving it`

---

### Task 7: Switching it on: the runtime, the setting, the connection

**Files:**
- Modify: `crates/naves-core/src/prefs.rs` (`AgentPrefs`), `crates/naves-core/tests/prefs*.rs` (whichever holds the
  round-trip tests), `fuzz/corpus/prefs_parse/` (a seed with `[agent]`)
- Create: `crates/naves/src/gui/agent_server.rs` (`AgentServer`)
- Modify: `crates/naves/src/gui/mod.rs` (`agent: Option<AgentServer>`, `agent_error: Option<String>`, start in
  `run` with `cc.egui_ctx`), `crates/naves/src/gui/prefs_window.rs` (tab **Agent**)
- Modify: `crates/naves/src/gui/tests/prefs_window.rs`, `crates/naves/src/gui/tests/agent.rs`
- Modify: `docs/manual/src/settings.md`, `docs/manual/src/mcp.md`, `docs/manual/src/gui.md`, `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 2's `Endpoint`, `serve`, `Token`; Task 4's `editor_link`.
- Produces:
  - `naves_core::prefs::AgentPrefs { pub editor_access: bool /* default true */, #[serde(flatten)] pub other: BTreeMap<String, toml::Value> }`;
    `Preferences.agent` with `skip_serializing_if = "AgentPrefs::is_default"`.
  - `AgentServer::start(ctx: &egui::Context) -> Result<(AgentServer, EditorCalls), String>`: a tokio multi-thread
    runtime with 2 workers named `naves-agent`, a fresh `Token`, `Endpoint::bind` and `serve` with
    `Host::Editor(host.clone())` per connection. `AgentServer::connection_json(&self) -> String`: the entry an MCP
    client needs —
    `{"mcpServers": {"naves": {"command": "<current_exe>", "args": ["mcp", "--attach", "<name>"], "env": {"NAVES_MCP_TOKEN": "<hex>"}}}}`.
    `Drop` shuts the runtime down (`shutdown_background`) and removes the endpoint.
  - `NavesApp::set_agent_access(&mut self, ctx: &egui::Context, on: bool)`: starts or stops the server, keeps the
    setting in `prefs.agent.editor_access` and saves it; a start failure is `agent_error` (shown in the tab) and a
    log warning without the name or token.
- The tab — designed with `frontend-design` when this plan was written (2026-11-28); build it as drawn:

  ```
   Keyboard        │ [x] Let agents use the editor
   Map             │     An MCP client you give the connection to can read the project,
   External tools  │     move the view and edit roads in this window. Ctrl+Z undoes its edits.
  ▌Agent           │
                   │ ● On: clients with the connection can use this window.
                   │
                   │ Connection
                   │ naves mcp --attach ‹private socket›
                   │ NAVES_MCP_TOKEN ••••••••••••••••
                   │ [ Copy connection ]
                   │ It holds a password that works until Náves closes. Paste it into
                   │ the MCP settings of your client, for example .mcp.json.
                   │ Switching off and on makes a new password and disconnects every client.
  ```

  - **Tokens:** only `theme.rs`. Text `INK`, explanations `weak()` (`INK_QUIET`), the state dot `active()` (sky
    blue), a failure `problem()` (vermilion). Nothing new; no brown, no bright fills.
  - **Type:** the window's existing font and sizes. Section names (`Connection`) are `strong()`, as the tool names
    in External tools are. Sentence case everywhere, no capitals for labels, no arrows in button text.
  - **The one emphasised element is the state line**, a dot plus words, never colour alone:
    - `● On: clients with the connection can use this window.`
    - `○ Off: no client can reach this window.`
    - `▲ Could not open the connection: <reason>. Agents cannot use this window.` (problem colour, no name or token
      in `<reason>`)

    Its `WidgetInfo` label says the same words.
  - **The connection preview** shows what will be copied, with the socket replaced by `‹private socket›` and the token
    by 16 bullets. When the setting is off, the Connection block is replaced by one weak line: "Switch it on to copy
    a connection."
  - **Copying:** "Copy connection" runs `ctx.copy_text(connection_json)`. The button then reads "Copied" until the
    pointer leaves it or the tab changes. This is the only motion, and it answers the click.
  - Left aligned, the text held to the window's width (640 px), the keyboard focus ring visible on the checkbox and
    the button (egui's own, as in the other tabs).

- [ ] **Step 1: Invoke `frontend-design:frontend-design`** (AGENTS.md) and check the built tab against the design
  above; take a kittest snapshot of the tab in its three states to look at, and fix what does not match.
- [ ] **Step 2: Write the failing tests.**

  ```rust
  // naves-core prefs tests
  #[test] fn agent_prefs_round_trip()                 // editor_access = false survives save + load; default true is not written
  #[test] fn unknown_agent_keys_are_kept()            // [agent] use = "claude" and [[agent.agents]] survive a save
  // gui tests
  #[test] fn the_agent_tab_switches_the_endpoint()    // click the checkbox off: app.agent is None and the setting is saved; on again: Some
  #[test] fn the_agent_tab_says_the_state_in_words()  // the state line's text for on, off, and a start failure (agent_error set); off shows "Switch it on to copy a connection."
  #[test] fn the_preview_hides_the_socket_and_token() // no label in the tab contains the endpoint name or the token hex; the button reads "Copied" after a click
  #[test] fn the_connection_names_the_bridge()        // connection_json parses; args == ["mcp", "--attach", name]; env has NAVES_MCP_TOKEN of 64 hex
  #[test] fn a_client_through_the_endpoint_edits_the_map() // connect(name, token) + rmcp client: road_delete -> the session has the edit
  #[test] fn the_log_never_holds_the_token()          // after start, a refused client and a stop: no log line contains the token hex or the endpoint name
  ```
- [ ] **Step 3: Run them to see them fail.**
- [ ] **Step 4: Implement** prefs, `AgentServer`, the tab, the start in `run` (when `editor_access`), the stop when
  the window closes (the `NavesApp` drop).
- [ ] **Step 5: Run** the new tests, `cargo test -p naves-core --locked`, `gui::`, `--test mcp`, `--test mcp_attach`: PASS.
- [ ] **Step 6: Document.** `settings.md`: the Agent tab and `[agent] editor_access`; `mcp.md`: "In the editor" —
  switch on, copy the connection into the client's MCP configuration, what changes in the editor (edits drawn at
  once, Ctrl+Z, the agent can move the view), that the client runs with the user's rights; `gui.md`: one paragraph
  pointing there. `CHANGELOG.md` → Added: "The editor serves its MCP server to local MCP clients (Settings → Agent):
  they see what the editor shows, move the view and edit roads, undoable with Ctrl+Z."
- [ ] **Step 7: Run the whole check**

  Run: `systemd-run --user --scope -p MemoryMax=24G -p CPUQuota=1200% env CARGO_BUILD_JOBS=12 make check`
  Expected: every step passes; coverage at or above 85 %.
- [ ] **Step 8: Commit** — `feat: Settings → Agent lets MCP clients use the running editor`

- [ ] **Step 9: By hand, once** (not CI): open the editor on a test project, copy the connection into an MCP client
  configuration (for example Claude Code's `.mcp.json` in a scratch folder under `/var/tmp`), ask it to call
  `view_get` and to delete a road; the road disappears and Ctrl+Z brings it back. Note the result in the report.
