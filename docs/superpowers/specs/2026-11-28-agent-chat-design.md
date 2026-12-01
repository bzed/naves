<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: talking to an agent in the editor (ACP client, chat, the editor's MCP server)

Date: 2026-11-28, 5.6 revised 2026-11-30, 5.9 added 2026-12-01. Status: phases 1 to 4 built; 5.9 draft for approval. Extends `2026-11-04-naves-design.md` (5.10 MCP server),
`2026-11-06-naves-editor-ui.md` (dock, settings, shortcuts) and `2026-11-27-editing-design.md` (5.7 and phase 5);
where this document and those disagree, this one wins. UI parts made with the `frontend-design` skill.

Marks: **[decided]** the maintainer said so; **[my call]** I chose it, correct me; **[verify]** check when building.

## 1. Intent

The map maker wants to say what they want in words, while looking at the map, and have an agent do it in the open
editor. The maintainer's examples (2026-11-28):

- "in the shown forest area, change the forest to match the original location. search the web for references"
- "osm data shows a large school here, build one with the school and office models dayz provides. add the (Lenin?)
  statue in the middle of the place, also add a well"

Both speak about what the editor **shows** ("the shown area", "here") and both **change the map**. Today neither is
possible: `naves mcp <dir>` is a separate process that does not know the running editor, and it has no edit tools.

Maintainer's decisions (2026-11-28):

- Náves integrates the **Agent Client Protocol (ACP)** and gets a **chat window**. **[decided]**
- The MCP server connection and similar details are **passed to the agent automatically**. **[decided]**
- The GUI needs an **MCP connection that can edit things**. **[decided]**
- This design covers **the basic integration only**. Editing forests, placing models and every other kind of edit
  gets its MCP tools when that feature is built. **[decided]**

A note on the roles, because the request said "connect to the ACP server": in ACP the editor is the **client** and
the agent (Claude Code, Gemini CLI, Codex, Mistral Vibe, OpenCode, …) is a **subprocess** that speaks JSON-RPC on its
standard input and output. Náves starts the agent. The MCP servers the agent should use are part of the
`session/new` request, and that is where "passed automatically" happens.

## 2. Goals, non-goals, anti-goals

**Goals**

1. A chat in the editor: pick an agent once in the settings, type, read the answer as it streams, stop it.
2. The agent works **in the running editor**: it can ask what is shown and selected, move the view, and its
   changes are drawn at once, saved like a hand-made edit, and undone with Ctrl+Z.
3. No hand configuration: Náves starts the agent in the project folder and hands it the editor's MCP server.
4. One tool table for both ways of running the MCP server (in the editor, and `naves mcp <dir>` without it).
5. Adding an edit tool for a later feature (terrain, placed models, forest) is one more entry in that table plus
   one more request the editor answers. Nothing in the chat or the ACP client changes for it.
6. The first edit tools: roads and paths, the only edit operations that exist today.

**Non-goals (this design)**

- Editing forests, terrain, buildings and objects, and a search over the game's models. They come with their
  features (editing design, phases 3 and 4, and the vegetation work). The two example sentences of section 1 work
  when those tools exist, not at the end of this design.
- The approval mode of 5.10 (proposals drawn on the map, an "AI proposals" tab). This design has the auto mode
  only, plus the permission questions an agent asks itself (5.5). **[my call]**
- Keeping a conversation across a restart of the editor (`session/load`), several chats at once, slash commands,
  agent modes, attaching files or pictures to a message.
- Offering the agent ACP's file and terminal services. Náves declares neither; an agent uses its own tools.
- Installing agents, or a registry of them. The user installs an agent and gives its command.
- An LLM client inside Náves. Náves never talks to a model provider and stores no API key.
- A network port. Nothing listens on TCP.

**Anti-goals** (would make it a failure even if it works)

- A change by the agent that the editor does not show, or that Ctrl+Z does not take back.
- A second code path for edits: the agent must go through `naves_core::edits` and the editor's edit session, as
  the tools on the rail do.
- Anything of the chat or the agent in the build output: builds stay reproducible from the project folder.
- An MCP endpoint another local user can reach.
- A frozen editor while the agent or a tool is busy.
- A chat that covers the map.

## 3. Constraints

- AGENTS.md in full. In particular: everything the agent and the MCP client send is **untrusted input** (no panics,
  limits on sizes and counts, a fuzz target for what we parse ourselves); processes are started with an argument
  list, never a shell; a missing agent program is found up front and named; `tracing` in libraries; test first with
  fakes; coverage at or above 85 %; the manual, the CLI help and `CHANGELOG.md` change in the same commits.
- Dependencies are reviewed before use and the review goes into `docs/research/2026-11-04-dependency-reviews.md`.
- Linux first; everything also builds and works on Windows.
- GUI chrome: dark by default, colourblind-safe, no bright brownish colours (maintainer, 2026-11-27). Defaults for
  keys on the left half of the keyboard (maintainer, 2026-11-28).
- No secrets in logs, error messages, the repo or the settings file.
- The async rules: no `std::sync::Mutex` across `.await`, heavy work in `spawn_blocking`.

## 4. Approaches

The open choice is **how the agent reaches the MCP server that lives inside the editor**. The agent is a child of
the editor, and it starts its MCP servers itself from the list in `session/new`.

**A. A stdio bridge to a local socket (picked).** The editor listens on a Unix domain socket (Windows: a named
pipe). The list in `session/new` has one stdio server: the Náves binary itself, `naves mcp --attach <endpoint>`,
which copies bytes between its standard streams and the socket. Every ACP agent must support stdio servers, so this
works with all of them. No TCP port, and no new dependency for it (tokio has both kinds of endpoint; rmcp serves any
pair of async streams). Cost: one small extra process per MCP connection, and endpoint code for two platforms.

**B. MCP over HTTP on 127.0.0.1 with a token.** The editor serves streamable HTTP. No bridge process. But an agent
supports HTTP servers only if it says so in its capabilities, it opens a TCP port, and it switches on rmcp's HTTP
stack (a web server in the dependency tree), which the dependency review of rmcp explicitly kept off.

**C. MCP over ACP.** The MCP messages travel inside the ACP connection that already exists; no socket, no bridge.
The cleanest design, and the `agent-client-protocol` crate has it, but behind `unstable_mcp_over_acp`, and the
agent must support it too. Not usable as the only way today.

Picked: **A**, because it is the only one that works with every agent now and it keeps Náves off the network. The
maintainer handed me the how, so this is **[my call]**. The seam in 5.2 (a transport is a pair of byte streams)
lets C be added later as a second transport without touching the tools.

Two smaller choices, both **[my call]**:

- **Where the server's tools get their data.** Rejected: a second copy of the project in the server (today's
  `NavesMcp` caches) next to the editor's state; the two would disagree. Picked: a host seam (5.1). In the editor
  the tools ask the editor; standalone they do what they do today.
- **Where the chat is.** Rejected: a floating window (the UI spec rejects floating panels: they cover the map); a
  tab of the bottom dock (the first draft: too low for a conversation). Picked, after the maintainer's word of
  2026-11-28: a side panel that opens and closes, on either side, sharing its side's slot when the window is narrow
  (5.6). The map loses width only while the panel is open.

## 5. Design

```
 editor process                                            child processes
+--------------------------------------------------+
| GUI thread (egui)                                |
|   NavesApp: project, view, selection, edit       |
|   session, workers                               |
|        ^  requests, answered at frame start      |
|        |                                         |
| agent runtime (one tokio runtime, own threads)   |
|   +-- ACP client -------- stdin/stdout ----------+--> agent (claude, gemini, ...)
|   |     events -> chat                           |        |
|   +-- MCP server, editor host                    |        | starts, from session/new
|         ^                                        |        v
|         +-------- local socket ------------------+--- naves mcp --attach <endpoint>
+--------------------------------------------------+
```

### 5.1 One MCP server, two hosts

`crates/naves/src/mcp.rs` becomes a module with the tool table and a **host** behind it:

- `Host` is the seam: the project, the map data for rendering (heightmap, surfaces, imagery, generated roads),
  setting a project field, running a build, the edit operations, and the view. An object-safe async trait or an
  enum of the two hosts; the builder picks.
- **`StandaloneHost`** is today's behaviour, moved: it reads the project folder, keeps its caches, writes
  `naves.toml`. `naves mcp <dir>` uses it. Its results stay as they are; `crates/naves/tests/mcp.rs` must pass
  unchanged, apart from the new tools appearing in the tool list.
- **`EditorHost`** holds a channel to the GUI thread and the `egui::Context` (to wake it with `request_repaint`).
  Each tool call becomes a request with a one-shot reply.

How the editor answers:

- The GUI drains the requests at the start of a frame, each within a small time budget, and never blocks on one.
- **Light requests** (view, selection, an edit, a project field) are answered in that frame from `NavesApp`.
- **Heavy reads** (`render_topdown`, `roads_stats`, `validation_list`, `heightmap_stats`): the GUI answers with the
  `Arc`s it already holds (project, heightmap, roads, imagery); the rendering and counting run in the runtime's
  blocking pool. If the editor is still computing what is asked for, the tool waits for it, with a deadline, and
  then says "The roads are still being generated, try again".
- **`project_set`** goes through the same path as a change in the settings panel, so the panel shows the value and
  the heightmap reloads.
- **`build`** starts the editor's build worker, as the Build tab does, and returns when it ends. A build that is
  already running is an error that says so.
- **`imagery_fetch`** runs in the blocking pool; when it ends the editor reads the project again.
- A request the editor cannot answer because no project is open, or because the window closed, is a tool error, not
  a hang: every wait has a deadline.

### 5.2 The endpoint and the bridge

- The editor creates the endpoint when a project is open and "Let agents use the editor" is on (5.7):
  - Unix: a socket with a random name in a new directory with mode 0700, under `$XDG_RUNTIME_DIR` when it is set
    and otherwise under the temporary directory (`tempfile`), removed when the editor closes;
  - Windows: a named pipe with a random name that rejects remote clients.
- A random token (128 bits or more, from the OS) is made per editor run. The first line a client sends must be the
  token; anything else closes the connection. The token is compared in constant time, and neither it nor the
  endpoint name is logged.
- `naves mcp --attach <endpoint>` reads the token from the environment variable `NAVES_MCP_TOKEN`, connects, sends
  it, and then copies bytes both ways until either side closes. It holds no project state. If it cannot connect it
  exits with a message that says the editor is not running. `naves mcp <dir>` is unchanged; `--attach` and a
  directory together are an error.
- Several connections at once are allowed (an agent may start the server again for a sub-agent). All share the one
  editor.
- The server code takes "a pair of byte streams", so the tests use an in-memory pair, and MCP over ACP (approach C)
  can be a second transport later.

### 5.3 Tools

All existing tools stay, with the same names, arguments and results. New, in **both** hosts unless noted:

| Tool | Arguments | Result |
|---|---|---|
| `view_get` (editor only) | none | `{rect: {x0, y0, x1, y1}, level, base_map, layers, tool, selection, pointer}`: what the editor shows, in map metres; `selection` and `pointer` are `null` when there is none |
| `view_go` (editor only) | `x0, y0, x1, y1`, or `x, y` | moves the map view there; returns the new `view_get` |
| `roads_list` | `x0, y0, x1, y1`, `limit`? | `{ways, more}`: the ways that touch the rectangle, edits applied, each with `id`, `origin` (`osm`, `edited`, `new`), `tags` and `points` (map metres) |
| `road_add` | `points`, `tags` | adds a way; returns it with its new `id` |
| `road_modify` | `id`, `points`?, `tags`? | replaces the line, the tags, or both; returns the way |
| `road_delete` | `id` | deletes the way |
| `road_reset` | `id` | drops the edit of this way, so that the OpenStreetMap original is back |

Rules for these tools:

- **Coordinates** are map metres from the south-west corner, as `render_topdown` already has them. The tools
  convert to and from latitude and longitude with the project's projection.
- **The edit tools use `naves_core::edits`** (`add_way`, `modify_way`, `move_node`, `new_node`, `delete_way`,
  `reset_way`) with `By::Ai`. How a new list of points maps onto moved, added and removed nodes is the builder's;
  junction nodes shared with other ways must stay shared when their point did not move.
- **In the editor**, a tool call is one `EditSession::apply`: saved atomically, drawn at once, one undo step, and
  the status line says "Edited: press Ctrl+R to rebuild" as after a hand-made edit. The agent's edits and the
  user's edits are in the same undo history, in the order they happened.
- **Standalone**, the same operation is applied to the edit files in the project folder and written atomically.
  There is no undo there.
- **Limits:** at most 10 000 points per way, 64 tags, 255 bytes per key and value, 1 000 ways per `roads_list`
  answer (with `more: true` when cut), finite coordinates inside the map. A breach is a tool error that names the
  limit. **[my call]** on the numbers; they go to `naves_core::limits` where the edit files' limits are.
- An edit that the edit API refuses is a tool error with its message ("The edit cannot be made: …"), and nothing
  changes.
- `view_get` and `view_go` are not in the tool list of the standalone server.
- **Server instructions:** the server's `instructions` (MCP `initialize`) explain, in a few sentences, the
  coordinates, that `view_get` says what "here" and "shown" mean, that `render_topdown` is how to look, that edits
  apply at once and the user can undo them, and that a build is needed to see edits in the generated roads. This is
  the only "system prompt" Náves gives, so every agent gets it, in the editor or not.

A later feature adds its tools here (for example `forest_*`, `model_place`, `catalog_search`) with a `Host` method
each; phase 5 of the editing design ("MCP edit tools") is replaced by "each phase brings its MCP tools".

### 5.4 The ACP client

A module of the `naves` binary (`crates/naves/src/agent/`), with no egui in it. It runs on the agent runtime and
talks to the GUI through two channels: commands in (start, prompt, answer a permission question, cancel, stop) and
events out (text, thoughts, tool calls, plans, questions, state, errors).

- **Crate:** `agent-client-protocol` (5.6.1, Apache-2.0, the protocol's own Rust SDK, needs Rust 1.88), stable
  protocol **v1** only, no `unstable_*` feature. It is runtime-neutral (`futures`); its `process` feature starts
  the child with `async-process`. **[verify]** in the dependency review: whether to use `process` or to start the
  child with `tokio::process` and hand the crate the streams; the review of AGENTS.md is still to do and may reject
  the crate, in which case the question comes back to the maintainer.
- **Start:** the command and arguments come from the settings (5.7). The program is looked up before starting; if
  it is missing, the error names it and the setting. The child gets the project folder as working directory and the
  editor's environment, unchanged. Its standard error is kept (the last 64 KiB) for error messages and is not
  logged above `debug`.
- **`initialize`:** protocol version 1, client name and version, client capabilities: **none** (no `fs`, no
  `terminal`). A different protocol version in the answer is an error that says the agent is too old or too new.
- **Login:** if the agent answers `session/new` with "authentication required", the chat shows the agent's
  authentication methods as buttons and calls `authenticate` with the chosen one. If that fails, the chat says to
  log in with the agent's own program first, and shows the agent's message.
- **`session/new`:** `cwd` is the project folder. `mcpServers` has one entry when the endpoint exists:

  ```json
  {
    "name": "naves",
    "command": "/full/path/of/the/running/naves",
    "args": ["mcp", "--attach", "<endpoint>"],
    "env": [{ "name": "NAVES_MCP_TOKEN", "value": "<token>" }]
  }
  ```

  The command is `std::env::current_exe()`, so that the agent gets the version of Náves that is running. Without
  the endpoint (the setting is off) the list is empty and the chat says once that the agent cannot see the map.
- **A prompt** is the user's text and, in front of it, one text block that Náves writes: the project's name, the
  view rectangle, the active level, the selection and the pointer position, each on a line. So "here" and "the
  shown area" mean something without a tool call. The chat shows the user's text only; the block can be unfolded
  under it.
- **Updates** (`session/update`) become events: message text, thoughts, tool calls with their status and content,
  plans. Unknown kinds are ignored. Text and tool output are capped per message (1 MiB) and per conversation
  (4 000 entries, the oldest dropped) so that a runaway agent cannot fill the memory.
- **`session/request_permission`** becomes a question in the chat (5.6); the answer is the option the user picked,
  or "cancelled" when the turn was stopped.
- **Stop:** `session/cancel`; the turn ends when the agent says so. If it does not within 5 s the chat offers to
  restart the agent.
- **End:** closing the project or the editor, switching the agent, or "New chat" ends the session; the child's
  standard input is closed, and it is killed if it has not left after 3 s. "New chat" starts a new session in the
  same child when it is alive.
- **The child dies:** the chat says so, with the end of its standard error, and offers "Start again". The
  conversation so far stays readable.
- **After every turn** the editor checks whether `naves.toml` or the files under `edits/` changed on disk without
  it (an agent may use its own file tools) and reads them again. A changed edit file becomes one undo step when the
  new content can be read, and a Problems row when it cannot (the editor keeps what it has). **[my call]**

### 5.5 What the agent may do

- The agent is a program the user chose, and it runs **with the user's rights**. Náves does not sandbox it. An
  agent with its own shell or file tools can do what the user can do. The manual says this in plain words, next to
  the setting.
- Through MCP the agent can do what the tools do: read, render, change settings, edit roads, build.
- **Mode:** auto only. Edits apply at once and are undoable. Whether an agent asks before using a tool is the
  agent's own setting; when it asks, the question appears in the chat with the agent's options (allow once, always
  allow, reject, …). Náves answers nothing on its own: there is no "allow everything" switch in Náves.
- The approval mode of 5.10 (proposals on the map) stays planned; it will sit in `EditorHost`, between the tool
  call and `EditSession::apply`, and needs no change in the tools.

### 5.6 The chat

Revised 2026-11-30 (made with the `frontend-design` skill). The maintainer, 2026-11-28: "probably a side panel that
can be opened/closed whenever needed, or switchable side panels depending on current needs on both sides". This
replaces the dock tab of the first draft. **[decided]** that it is a side panel; the rest is **[my call]**.

**The idea.** The chat is the agent's logbook of the map. What the agent says is read once; what it **changed** is
what someone working on the map comes back to. So the panel is quiet text, and the one thing it does that nothing
else in the editor does is tie its rows to places: pointing at a row that changed the map outlines that place on the
map, a click frames it, and the newest one can be undone from the row.

**Where it is.** A side panel at the outer edge of the window, on the right by default, outside the layer stack:

```
+-----------+---+-------------------------------+------------+--------------------------------+
| level     | Q |                               | Base map   | Claude Code   Working    ⇆  ✕  |
| panel     | W |                               | ...        |--------------------------------|
| 300 px    | E |            the map            | stack      | Plan, 2 of 4 done            ▾ |
|           | R |                               | 230 px     |--------------------------------|
|           |   |        +- - - - - - - +       |            | You                            |
|           |   |        :  outline of  :       |            | The road shown here is too     |
|           |   |        :  the row the :       |            | steep. Lead it along the       |
|           |   |        :  pointer is  :       |            | valley instead.                |
|           |   |        :  on          :       |            | ▸ Sent with the view           |
|           |   |        +- - - - - - - +       |            |                                |
|           |   |                               |            | ✓ Looked at the view           |
|           |   |                               |            | ✓ Rendered slope and roads     |
|           |   |                               |            | ✎ Changed way 8421  Go to Undo |
|           |   |                               |            | … Adding a way                 |
|           |   |                               |            |                                |
|           |   |                               |            | Claude Code                    |
|           |   |                               |            | The upper part climbs 19 %. I  |
|           |   |                               |            | moved it to the east bank ...  |
|           |   |                               |            | ▸ Thought for a moment         |
|           |   |                               |            |--------------------------------|
|           |   |                               |            | ? Run `curl …` in the project  |
|           |   |                               |            |   folder?                      |
|           |   |                               |            | Allow once  Always allow  Reject|
|           |   |                               |            |--------------------------------|
|           |   |                               |            | [Ask about the map, or say   ] |
|           |   |                               |            | [what to change              ] |
|           |   |                               |            |                   Stop   Send  |
+-----------+---+-------------------------------+------------+--------------------------------+
| Build | Problems 7                                                     Agent ●    Settings   |
+---------------------------------------------------------------------------------------------+
```

- **Open and close.** `Ctrl+E` (5.6, Keys), the "Agent" toggle at the right end of the dock's tab row, next to
  Settings, and ✕ in the panel's header. Closed, the map gets the width back; nothing of the chat is lost, and a
  running turn goes on. The toggle carries the state when the panel is closed: "Agent" when idle, "Agent ●" while a
  turn runs, "Agent ?" while a question waits, each also in words for screen readers.
- **Either side.** ⇆ in the header moves the panel to the other side of the window (outside the level panel on the
  left); the side is remembered. Someone who works with the item list on the left can keep the chat on the right,
  someone who watches the stack can put the chat on the left.
- **Width.** 400 px by default, resizable from its inner edge between 320 px and half the window; remembered. The
  text in it is held to about 70 characters, so a wide panel gets margins, not long lines.
- **Narrow windows: the slot is shared.** When the map would get less than 360 px with the panel open (after the
  existing folds of the dock and the left panel), the chat takes the place of the panel on its side instead of
  standing beside it, and the top of that place gets two tabs, "Layers" and "Agent" on the right, "Level" and
  "Agent" on the left. This is the "switchable side panel": the user picks what that side shows. The tabs go away
  again when the window is wide enough.
- **The panel is not floating** and never covers the map (anti-goal of section 2); the map is narrowed, not hidden.
- **Open or closed** is remembered across runs, like the side and the width (5.7).

**Inside the panel**, top to bottom:

1. **Header:** the agent's name (revised in 5.9: the picker for agent and model, which keeps the conversation
   when it switches agents, and a second line with the agent's other settings), its state in words ("Starting", "Ready", "Working", "Stopping", "Stopped"), "New chat", ⇆
   and ✕. "Start again" takes the place of "New chat" when the agent has stopped or did not stop when asked.
2. **The plan**, when the agent sent one: one line "Plan, 2 of 4 done" that unfolds into a checklist (✓ done,
   … running, ○ to do). It stays at the top while the conversation scrolls.
3. **The conversation**, one column, in the order things happened:
   - **Messages:** a name line ("You", or the agent's name) and the text; the agent's as Markdown (through
     `naves_ui`'s `markdown_ui`, which `naves` already depends on; no new dependency). Under a message of the user,
     a folded line "Sent with the view" unfolds to the context block of 5.4.
   - **Thoughts:** one folded line "Thought for a moment" that unfolds.
   - **Tool calls of the agent** (from ACP): one line each, a mark and the agent's title for it; a click unfolds
     the call's content: text (monospace, at most 40 lines shown, then "Show all"), a picture (PNG only, decoded
     with the `image` crate already in the tree, at most 4 096 px on a side; anything else is the line
     "A picture (image/jpeg), not shown"), a diff (old and new, monospace; a diff that was cut says "The change is
     longer than 1 MiB; only its start is shown"). The chat never applies a diff: the agent made it already.
   - **Map edits:** a row the **editor** adds whenever an agent's MCP call changed the map, as the edit is made:
     ✎ and what changed ("Changed way 8421", "Added a way", "Deleted way 312", "Reset way 8421 to OpenStreetMap"),
     with "Go to" (frames the place, as a Problems row does) and, on the newest edit while it is still the last undo
     step, "Undo" (the same as Ctrl+Z). Pointing at the row, or giving it the keyboard focus, draws a dashed outline
     of the place on the map in the GUI's `active` colour; the map's own items keep their look. These rows come from
     the editor's MCP server, not from what the agent says, so they are right whatever the agent calls its tools,
     and edits of an agent that the user started themselves (through `naves mcp --attach`) are listed too.
   - **Notes** from Náves (5.4: the agent cannot see the map, it stopped, …), in the quiet text colour.
   - The view follows new text unless the user scrolled up; then a line "New messages ▾" at the bottom brings it
     back.
4. **Waiting for the user**, pinned above the text field so that it never scrolls away: a permission question
   (its title and the agent's options as buttons) or a login (the agent's methods as buttons). It takes the
   keyboard focus when it appears, the first option has it; Tab moves between the options.
5. **The text field**, three lines high, growing to eight. Enter sends, Shift+Enter is a new line. "Send" is
   disabled while the field is empty; while a turn runs it is "Stop" (`session/cancel`) and Enter sends nothing.
   Placeholder: "Ask about the map, or say what to change".

**State is never colour alone:** ✓ done, … running, ✗ failed, ? waiting for you, ✎ changed the map, each also in
words for screen readers (`WidgetInfo`), in the colours of `theme.rs` (`active`, `problem`, the quiet text colour),
nothing new. No sound; no motion other than the streaming text and the unfolding of what the user unfolds.

**Words on empty and failed states:**

- no agent set up: "No agent is set up. Choose one in Settings → Agent." with the button "Open Settings → Agent";
- set up, nothing said yet: "Ask about the map, or say what to change. {agent} starts with your first message.";
- program missing: "Cannot start gemini: the program was not found. Set its path in Settings → Agent.";
- no project open: "Open a project to talk about it." (the text field is disabled);
- the agent stopped: "The agent stopped." and the end of what it printed, with "Start again";
- it did not stop when asked: "The agent did not stop. Start it again?" with "Start again";
- editor access was switched off or on while it ran: "The agent has lost the editor. Start a new chat to give it the
  editor again." with "New chat" (the bridge it started is gone and agents do not start it again).

**Keys:** `Ctrl+E` opens the panel and puts the cursor in the text field; pressed again while the field has the
cursor, it closes the panel and gives the keyboard back to the map. Esc in the text field gives the keyboard back to
the map; Esc while a turn runs does **not** stop it (too easy to hit while working on the map), "Stop" does. Both
actions are in the command palette ("Agent: open or close the chat", "Agent: move the chat to the other side") and
can be rebound like every other. "Typing is typing": while the text field has the focus, no single-key shortcut
fires (the existing rule).

The agent starts with the first message, not when the editor or the panel opens.

**Rejected:** the dock tab of the first draft (the dock is low, the conversation scrolls in a slot of 150 px, and the
maintainer asked for a side panel); a floating window (covers the map); a panel that replaces the layer stack for
good (the stack is what says what the map shows); a second "what the agent did" column (the panel is narrow; the map
edit rows in the conversation do that job, and the outline on the map is where the eye is anyway).

### 5.7 Settings

A tab **Agent** in the settings window (the UI spec planned it as "AI"), saved in the per-user settings file under
`[agent]`, like the other preferences (unknown keys kept):

```toml
[agent]
use = "claude"            # which one the chat starts
editor_access = true      # "Let agents use the editor": the MCP endpoint of 5.2
panel = "right"           # where the chat panel is: "right" or "left"
panel_width = 400         # 320 to 2000; the panel is held to half the window when drawn
panel_open = false        # whether the chat panel is open

[[agent.agents]]
id = "claude"
name = "Claude Code"
command = "claude-code-acp"
args = []
[agent.agents.chosen]     # 5.9: what the user last chose for the agent's settings, by option id
model = "claude-opus-5-5"
[[agent.agents.models]]   # 5.9: the models the agent offered last time (at most 128)
value = "claude-opus-5-5"
name = "Opus 5.5"
```

- The tab lists the agents (name, command, arguments), with add, remove and "Test", which starts the agent, does
  `initialize`, shows its name and version or the error, and stops it.
- "Add" offers presets that fill in the fields for the common agents (Claude Code, Gemini CLI, Codex, Mistral Vibe,
  OpenCode). The commands of the presets change with the agents' releases: **[verify]** each when building, and the
  manual says where to look when one has changed. A fresh install has **no** agent set up; nothing is started that
  the user did not choose.
- No environment variables and no keys in the settings: the agent inherits the editor's environment and uses its
  own login. **[my call]**
- `editor_access = false` removes the endpoint; chats still work, without the map.
- The settings are per user, not per project: the project file gets nothing, so a shared project never starts a
  program on someone else's machine.

### 5.8 Errors and limits

- Every message from the agent and from MCP clients is parsed by the two SDKs; what we build on top (the token
  line, the tool arguments, the limits of 5.3 and 5.4) returns errors and never panics. The token line gets a fuzz
  target together with the tool-argument parsing of the new tools.
- A line from the agent longer than 16 MiB ends the session with an error (**[verify]** whether the crate can cap
  it; otherwise a capping reader in front of it).
- All waits have deadlines: connecting, `initialize` (30 s), a request to the GUI (10 s for light requests; a
  build has the build's own timeout), ending the child.
- Errors shown to the user name what failed and what to do; they never contain the token.

### 5.9 Model, thinking, switching agents, and what the agent is told

Added 2026-12-01 after the maintainer's first use of phase 4 (made with the `frontend-design` skill). The
maintainer: "model and thinking settings are missing", "agent instructions or maybe a skill is needed to inform it
properly about the features, osm data sources and similar items", "changing model (even across different acp tools)
should be possible"; and, asked whether a different agent gets the conversation so far: "yes". **[decided]** those
four; the rest is **[my call]**.

What the agents offer (checked 2026-12-01 against `vibe-acp` 3.1.5): `session/new` answers with `configOptions`, each
a select with its choices. Vibe sends `mode` (category `mode`: Ask, Accept Edits, Smart Approve, Auto Approve),
`model` (category `model`: Mistral Large 4, GLM 5.3, GLM 5.3 Flash, DeepSeek V4.1 Flash) and `thinking` (category
`thinking`, which is **not** the protocol's `thought_level`: Off, Low, High, Max). Vibe does **not** advertise
`sessionCapabilities.systemPrompt`. Session config options, `session/set_config_option`, the `config_option_update`
notification and `systemPrompt` are all stable protocol v1; nothing here needs an `unstable_*` feature.

#### The agent's settings

- **What the client takes:** the `configOptions` of `session/new`, of every `session/set_config_option` answer and of
  every `config_option_update`; each time the whole list, which replaces the one before. Selects (flat or grouped) and
  booleans; at most 16 options, 128 choices each, ids and names cut like the other short texts. Anything else is
  dropped and logged at `debug`.
- **What it calls them:** by category first, then by id: **model** (category `model`, or id `model`), **thinking**
  (category `thought_level`, or category or id `thinking`, `thought_level`, `reasoning`, `effort`), **mode**
  (category `mode`, or id `mode`); the rest keep the agent's name for them.
- **Changing one** sends `session/set_config_option` with the option's id and the value; the answer's list is what
  the menus show. A refused change leaves the menu at the agent's value and adds the note
  "{agent} did not take this setting: {message}".
- **Remembered per agent** in the settings (5.7): the value the user last chose for each option id. When a session
  opens, the remembered values are sent, model first, then the rest in the order the agent listed them, each only if
  the agent offers that option and that value now (a model that is gone is skipped without a note). A refusal is
  the note above, and the session goes on.
- **Not during a turn:** the menus are disabled while a turn runs, with the hover text "Change it when the turn is
  over". (The protocol would allow it; the agents' behaviour mid-turn is not something to test against.)
- **The model lists of all agents** are remembered too (the last `model` choices each agent sent, at most 128), so
  that the picker below can offer the models of an agent that is not running.

#### The header: one picker for agent and model

The header's first line becomes the picker, the one strong element of the panel; everything else in the header
stays quiet:

```
+--------------------------------------------------+
| Mistral Vibe  DeepSeek V4.1 Flash ▼  Ready  ↔  × |
| Thinking High ▼  Mode Accept edits ▼    New chat |
|--------------------------------------------------|
```

- **The picker** shows the agent's name (strong) and its model's name (the quiet text colour); without a model
  option, the name alone. Its menu lists every agent of the settings; under each agent's name, indented, its
  remembered models, the current one marked with ✓ (and in words for screen readers). An agent with no remembered
  models is the name alone; its models appear after its first session.
- **Choosing a model of the running agent** changes it in the session (above). Choosing one of an agent that is not
  running remembers it for that agent's next session.
- **Choosing another agent** (its name, or one of its models): the running agent is ended, the new one **starts at
  once** (so that its menus fill), the chosen model is applied when its session opens, and the conversation **stays
  on screen** with the note "Now talking to {agent}. It gets the conversation so far with your next message."
- **The second line** has the other options as small menus, label and value ("Thinking High ▼", "Mode Accept
  edits ▼"), thinking first, then mode, then the rest in the agent's order; a boolean is a checkbox with its name.
  "New chat" moves here, at the right end. Without options the second line holds "New chat" alone.
- No middle dots, no colour of its own: the same theme colours, the weak text colour for values.

#### Switching agents keeps the conversation

The first prompt to the new agent carries, in front of the context block, one text block written by Náves:

```
Earlier in this conversation the user talked to another agent, Mistral Vibe. What was said, oldest first:
User: …
Mistral Vibe: …
Editor: Mistral Vibe changed way 8421 (Changed way 8421)
…
```

- Messages of the user and of the agents, and the map edit rows, in order; not thoughts, tool output, pictures or
  notes. At most the last 32 000 characters (cut at a line start, with "(earlier messages left out)" at the top when
  it was cut).
- Under the user's message, the folded line says "Sent with the view and the conversation so far" and unfolds both.
- Only once: the prompt after it goes without. "New chat" drops it (a new chat is a clean start). Switching again
  before a message was sent keeps one block, naming the agent that last answered.
- The undo steps of the earlier agent's map edits stay where they are: the rows keep their "Go to" and "Undo".

#### What the agent is told: the guide

- **One text, `crates/naves/src/mcp/guide.md`**, in plain English, at most 12 000 bytes (a test checks), written for a
  model, not for people: what Náves is (a DayZ terrain generator and map editor), the project folder and
  `naves.toml`, coordinates, the data and where it comes from (OpenStreetMap extracts copied into the project, the
  Copernicus GLO-30 DEM or Mapterhorn, the imagery catalogue with its licences), the levels of the map, what each
  tool is for and which to use first (`view_get` when the user says "here", `render_topdown` to look,
  `roads_list` then the road tools, `osm_kinds` and `osm_features` for other features, `road_report` and
  `road_problems` after a change, `build` last), road ids and tags, edits and undo, what the agent cannot do through
  the tools (and that it should say so instead of editing files by hand), and to keep answers short. The facts come
  from the manual and the tool descriptions. Its section "Tools" has one line per tool, starting with the tool's
  name in backticks; a test checks that these names are exactly the tools the host serves, so the guide cannot name
  a tool that does not exist or miss a new one.
- **Two variants** like the server instructions: the editor's (the user sees the map, edits are undoable, `view_get`
  and `view_go`) and the standalone one of `naves mcp <dir>` (no undo, no view).
- **Served three ways:**
  1. a new MCP tool **`guide`** in both hosts, no arguments, returning the text: every agent can call it, whatever it
     does with server instructions;
  2. the server instructions shrink to the first paragraph of the guide and the sentence "Call the tool `guide`
     first: it explains the project, the data and which tool to use when.";
  3. through ACP: when the agent advertises `sessionCapabilities.systemPrompt`, `session/new` carries the guide as
     `systemPrompt` in `append` mode; otherwise the **first prompt of each conversation** carries the guide as its
     first text block. The chat does not show it (it is the same for every conversation); the manual says so, and
     where to read the guide. Only while agents may use the editor (`editor_access`): without the tools, the guide
     has nothing to explain.
- **Not a skill:** a skill would have to be installed into each agent's own configuration, differently for each,
  and would be stale after an update of Náves. The guide travels with the program.

#### Arguments in Settings → Agent

An empty argument is never saved (the editor's argument rows are trimmed and empty ones dropped), and an empty
argument in the settings file is dropped on load: no agent needs one, and phase 4 wrote `args = [""]` for an argument
row left empty.

## 6. Tests

- **Host seam:** the existing `tests/mcp.rs` against `StandaloneHost`, unchanged. The new road tools against a
  synthetic project: add, modify, delete, reset, the limits, an edit the API refuses.
- **Editor host:** with `egui_kittest` and an rmcp client on an in-memory stream pair: `view_get` reports the view
  and selection that were set; `view_go` moves it; `road_modify` changes the edit session, writes the file, and one
  undo takes it back; an edit by the user and one by the agent undo in order; a request while no project is open is
  an error; a heavy read does not stop frames from being drawn.
- **Endpoint and bridge:** a wrong token is closed; a right one is served; `naves mcp --attach` against a test
  endpoint in a `TempDir` passes a tool call through and exits when the endpoint closes; the socket's directory has
  mode 0700 (Unix).
- **ACP client:** against a **fake agent**: in-process on a stream pair for the cases (initialize, version
  mismatch, login needed, a streamed answer, a tool call, a plan, a permission question and each answer, cancel, a
  message over the cap, garbage), and one test with a real child process (a small test program built with the
  crate) that checks `session/new` carries the working directory and the `naves` MCP entry, and that the child is
  gone after the session ends. No test starts a real agent or uses the network.
- **Chat:** kittest: the panel opens and closes (toggle, ✕, `Ctrl+E`) and moves to the other side; the narrow
  window shares the slot with tabs; the empty states; sending, streaming text, the rows; a map edit row frames the
  place, outlines it while pointed at, and undoes only while it is the last step; a question gets the focus and its
  answer is sent; the toggle's mark; and that typing does not fire tool shortcuts.
- **Settings:** round trip of `[agent]`, unknown keys kept, a damaged section is reported like the others.
- **By hand, once per preset** (`#[ignore = "needs <agent>"]` where it can be automated): the agent starts, sees
  the tools, a road edit shows on the map.
- No `sleep` to wait for state: deadlines and polling helpers, `tokio::time::pause` where it helps.

## 7. Phases

Each phase has its own plan and ends with a working, tested state.

1. **The host seam and the road tools** (no GUI change): `Host`, `StandaloneHost`, `roads_list`, `road_add`,
   `road_modify`, `road_delete`, `road_reset`, the server instructions. Usable at once with `naves mcp <dir>`.
2. **The editor's MCP server:** `EditorHost`, the request queue in the GUI, `view_get`, `view_go`, the endpoint,
   the token, `naves mcp --attach`, the setting. Usable at once from any external MCP client that is given the
   bridge command, which is also how it is tested by hand before the chat exists.
3. **The ACP client** (no chat yet): the dependency review, the module, the fake agent, the reload after a turn.
4. **The chat panel and the settings tab** (5.6 as revised 2026-11-30), the manual pages, the presets, and the open
   points of the phase 3 review.
5. **The agent's settings and the guide** (5.9): model, thinking and the other options; the picker for agent and
   model; the conversation carried over to another agent; the guide as an MCP tool, the server instructions and
   the system prompt; empty arguments.

## 8. Documentation

- `docs/manual/src/mcp.md`: the new tools, `--attach`, the two ways of running the server.
- A new page `docs/manual/src/agent.md` (and `SUMMARY.md`): setting up an agent, the chat, what the agent can do
  and that it runs with the user's rights, troubleshooting (program not found, login, the agent cannot see the
  map).
- `gui.md`, `settings.md`, `shortcuts.md`, `cli.md` (the `--attach` option; `clap` help must agree).
- `CHANGELOG.md` under Unreleased, per phase.
- `2026-11-27-editing-design.md`: phase 5 is replaced by this design (a one-line note there).

## 9. Left to the builder

- The shape of `Host` (trait or enum) and of the request type between the server and the GUI.
- How a new point list maps onto node operations in `road_modify`.
- `process` feature of the ACP crate or `tokio::process`; whether the agent runtime is the runtime the worker
  threads could share later.
- The named-pipe details on Windows.
- The exact wording of the server instructions and of the context block in front of a prompt.
- The exact paddings of the chat panel, within 5.6.

## 10. Calls I made (to check while reading)

1. Approach A, the stdio bridge to a local socket (section 4).
2. Auto mode only; the approval mode of 5.10 is later (2, 5.5).
3. Road edit tools are in both hosts, also in `naves mcp <dir>` (5.3).
4. `view_go`: the agent may move your view (5.3).
5. A context block with view and selection goes in front of every prompt (5.4).
6. Náves offers the agent no file or terminal service; agents use their own (2, 5.4).
7. The chat is a side panel at the outer edge, right by default, movable to the left, sharing its side's slot in
   narrow windows; the editor lists the agents' map edits in it; Esc does not stop a turn (5.6, revised
   2026-11-30).
8. No agent is preset as the default, no environment variables or keys in the settings, settings per user only
   (5.7).
9. The conversation is lost when the editor closes (2).
10. The model search (`catalog_search`) that I first counted in is left to the placed-models phase: today's
    catalogue holds road pieces, junctions and bridges only.
11. The agent's settings menus are disabled during a turn; a different agent starts at once when picked (5.9).
12. The conversation carried to another agent is a transcript of the last 32 000 characters, not a summary made by
    a model (5.9).
13. The guide goes in front of the first prompt when the agent takes no system prompt, and is also an MCP tool
    `guide`; no skill (5.9).
