<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Agent chat, phase 5: the agent's settings, switching agents, and the guide — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The chat lets the user pick the agent's model, thinking level and other settings, switch to another agent
(and its models) without losing the conversation, and every agent gets a guide to the editor, its data and its tools.

**Architecture:**
- **ACP client** (`crates/naves/src/agent/client.rs`, `events.rs`): takes the agent's `configOptions` (from
  `session/new`, from `session/set_config_option` answers and from `config_option_update`) and reports them as one
  owned view list, `Event::Settings`; a new `Command::SetSetting` changes one; values remembered in the settings are
  sent right after `session/new`. The guide goes as `systemPrompt` (append) when the agent advertises it, otherwise in
  front of the first prompt of each conversation. A prompt may carry an `earlier` block (the conversation carried
  over from another agent).
- **MCP server** (`crates/naves/src/mcp/`): one guide text, a `guide` tool in both hosts, and shorter server
  instructions that point to it.
- **Settings** (`crates/naves-core/src/prefs.rs`): per agent, `chosen` (option id → value) and `models` (the last
  model choices it offered).
- **GUI** (`gui/agent_panel.rs`, `gui/agent_chat.rs`, `gui/conversation.rs`): the header's picker for agent and
  model, a second header line with the other settings and "New chat", and a switch that keeps the conversation.

**Tech Stack:** Rust 1.99; `agent-client-protocol` 5.6.1 with stable protocol v1 only (`SessionConfigOption`,
`SetSessionConfigOptionRequest`, `ConfigOptionUpdate`, `SystemPrompt`, `SessionCapabilities::system_prompt` are all
stable: **no `unstable_*` feature**); rmcp 3.9; egui 0.37 and `egui_kittest`. **No new dependency.**

**Spec:** `docs/superpowers/specs/2026-11-28-agent-chat-design.md` **5.9** (read it whole before any task), with 5.4,
5.6 and 5.7 for what is already there. Phase 4 is on `main` (`9182374`).

**Execution (maintainer, 2026-11-30, again 2026-12-01):** every task is implemented by a Mistral Vibe agent with
`deepseek-v4-1-flash-1017` through `delegate_task` (mode auto-approve); no other Claude model implements. The
planner (Opus) writes the briefs and reviews each task and the whole branch. On an error of the delegate, try again
a bit later; on a usage limit, after midnight UTC.

## Global Constraints

- **Project rules:** AGENTS.md in full. Read `/home/bzed/.claude/skills/linux-basics/SKILL.md` first and follow it.
  - Test first; record RED and GREEN in the report.
  - No panics on untrusted input: everything the agent sends (option ids, names, values, counts) is untrusted.
  - `#[expect(lint, reason = "…")]`, not `#[allow]`; `tracing`, not `println!`.
  - The manual and `CHANGELOG.md` change in the commit that changes behaviour.
  - UI tasks (6, 7) start with the `frontend-design` skill (its text is in the brief) and follow spec 5.9.
- **Limits (spec 5.9):** at most 16 options, 128 choices per option, 128 remembered models per agent, 16 `chosen`
  entries per agent; ids, names and values cut like the other short texts of the client (`short`, `MAX_SHORT`).
  The carried-over conversation at most 32 000 characters. The guide at most 12 000 bytes.
- **Words:** exactly the spec's: "{agent} did not take this setting: {message}", "Change it when the turn is over",
  "Now talking to {agent}. It gets the conversation so far with your next message.", "Sent with the view and the
  conversation so far", "(earlier messages left out)", the block's first line "Earlier in this conversation the user
  talked to another agent, {agent}. What was said, oldest first:", the labels "Thinking", "Mode", "New chat".
- **Look:** GUI chrome only; colours from `gui/theme.rs` and the visuals' weak text colour; no new colour; sentence
  case; no middle dots; state never colour alone (✓ plus `WidgetInfo`). Glyphs only from the editor's fonts (the
  `SIGNS` test of phase 4: ✓ ▼ are in it; add any new one to that test).
- **Builds and tests on this machine:** `env -u LD_LIBRARY_PATH CARGO_BUILD_JOBS=6 nice -n 19 ionice -c 3
  systemd-run --user --scope --quiet -p CPUQuota=600% -p MemoryMax=16G -p MemorySwapMax=1G <cmd>`; the full check
  with 12 jobs and 1200 % when it runs alone. Temporary files under `/tmp` or `/var/tmp`. No test starts a real agent
  or uses the network; no `sleep` to wait for state.
- **Branch:** `agent-chat-5`, in a worktree under `/var/tmp/naves-agent-chat5/wt`. `touch` the changed sources
  before `make check` when other worktrees used the shared target dir.

## Review Focus

1. **Hostile options:** an agent sends 10 000 options, a choice list of 1 MB, an empty id, a `currentValue` that is
   not among the choices, a grouped select with empty groups, an unknown `type`. Nothing panics; the caps hold; the
   menus show what fits. (Task 4 tests.)
2. **Ordering:** a `SetSetting` while the session is not open yet waits for it; remembered values are sent before
   the first prompt; a `SetSetting` during a turn never reaches the agent (the GUI disables the menus, and the client
   defers it to after the turn like the other commands). (Task 4 tests.)
3. **Switching:** the old agent is gone (`agents_stopping`), the new one starts once, the conversation stays, the
   carried block goes with exactly one prompt, and the old map edit rows still undo. (Task 7 tests.)
4. **The guide is true:** every tool it names exists, every tool is named (test), and its facts match the manual.
   The planner reads it in full at review.

---

## Task 1: Empty arguments are not saved

**Files:** `crates/naves-core/src/prefs.rs`, `crates/naves-core/tests/prefs.rs`, `crates/naves/src/gui/prefs_agents.rs`
(and its tests), `CHANGELOG.md`.

- [ ] Tests first: `[[agent.agents]]` with `args = ["", "--acp", "  "]` loads as `["--acp"]` (blank and empty
  arguments dropped on load; an argument with inner spaces like `"a b"` is kept as it is). In Settings → Agent, an
  argument row left empty (or only spaces) is not in the saved `AgentCommand`; a saved file has no `""`.
- [ ] Implement: in `TryFrom<RawAgentCommand>` drop arguments that are empty after `trim()`; in `prefs_agents.rs`
  where the draft becomes an `AgentCommand` (`args: self.args.iter().map(|a| a.trim().to_string())…`), filter the
  empty ones.
- [ ] CHANGELOG (Fixed): "An empty argument row in Settings → Agent is no longer passed to the agent program."
- [ ] Commit: `fix: an empty argument of an agent is not passed to its program`

## Task 2: The guide, the `guide` tool and shorter server instructions

**Files:** new `crates/naves/src/mcp/guide.md`; `crates/naves/src/mcp/host.rs` (instructions), `mcp/mod.rs` (tool),
`crates/naves/tests/mcp.rs` (standalone host) and the editor host's MCP tests; `docs/manual/src/mcp.md`,
`docs/manual/src/agent.md`; `CHANGELOG.md`.

- [ ] Read first, to write the guide from facts: `docs/manual/src/` (introduction, getting-started, project-file,
  imagery, gui, mcp, agent, cli) and every `#[tool(description = …)]` in `mcp/mod.rs`.
- [ ] Tests first:
  - the guide is at most 12 000 bytes;
  - the names in its "## Tools" section (each line `- \`name\`: …`) are exactly the names the editor host serves,
    and the standalone variant's are exactly the standalone tools (`view_get`, `view_go` only in the editor's);
  - `guide` is a tool in both hosts, takes no arguments and returns the host's variant as text;
  - the server instructions of both hosts contain "Call the tool `guide` first".
- [ ] Write `guide.md` per spec 5.9: what Náves is; the project folder and `naves.toml`; coordinates (map metres from
  the south-west corner, x east, y north); the data and its sources (OpenStreetMap extracts listed in `sources.osm`
  and copied by `osm_import` into `osm/copy.osm.pbf`; elevation from the Copernicus GLO-30 DEM or Mapterhorn,
  listed in `sources.dem`, fetched with `naves dem fetch` on the command line; imagery from the catalogue of
  `imagery_options`, with licences); levels and layers as the editor shows them; "## Tools", one line per tool, what
  it is for and when to use it, in a sensible order (look first, change, check, build last); road ids, tags and
  what a road edit does; edits and undo; what cannot be done through the tools (say so to the user rather than edit
  project files by hand); keep answers short and say what changed. Plain English, written for a model, no
  marketing. Keep host-specific sentences out of `guide.md`: the variants are built in Rust (`concat!` or
  `format!`) from `guide.md` plus an editor paragraph (the user sees the map, undo with Ctrl+Z, `view_get` for
  "here", `view_go`) or a standalone paragraph (no undo, no view, a build to see edits in the game), with the
  "## Tools" lines of `view_get` and `view_go` only in the editor variant.
- [ ] The server instructions become the guide's first paragraph plus "Call the tool `guide` first: it explains the
  project, the data and which tool to use when." (keep the coordinate sentence: some clients show only the
  instructions).
- [ ] Docs: `mcp.md` lists `guide`; `agent.md` says what the agent is told (the guide, where to read it: the tool,
  or `crates/naves/src/mcp/guide.md` in the source) and that the first message of a conversation carries it when the
  agent takes no system prompt.
- [ ] CHANGELOG (Added): "Agents get a guide to the editor, its data and its tools (the MCP tool `guide`)."
- [ ] Commit: `feat: a guide for agents, as the MCP tool guide`

## Task 3: The guide reaches the agent through ACP

**Files:** `crates/naves/src/agent/client.rs` (and its tests), `crates/naves/src/gui/agent_chat.rs`,
`docs/manual/src/agent.md`, `CHANGELOG.md`.

- [ ] Tests first, against the in-process fake agent:
  - an agent that advertises `sessionCapabilities.systemPrompt` (`{}`) gets `session/new` with `systemPrompt`
    `{mode: "append", content: [text guide]}`, and its first prompt has no guide block;
  - an agent that does not advertise it gets no `systemPrompt` (the protocol forbids sending it), and the first prompt
    of the conversation has the guide as its first text block, the second prompt not; after "New chat" the next
    prompt has it again;
  - without the editor entry (`mcp: None`) neither happens.
- [ ] Implement: `McpEntry` gets `guide: String` (the editor variant from Task 2, set by
  `AgentServer::bridge_entry`); `drive` keeps whether `init.agent_capabilities.session_capabilities.system_prompt`
  is `Some`; `open_session` sets `system_prompt` when it is, else marks the conversation as "guide owed"; the first
  `turn_loop` of a conversation that owes it puts the guide block first. The guide is never logged (it is long, not
  secret).
- [ ] Docs and CHANGELOG are Task 2's lines; adjust `agent.md` if the behaviour differs in detail.
- [ ] Commit: `feat: the agent gets the guide as its system prompt or with its first message`

## Task 4: The agent's settings in the ACP client

**Files:** `crates/naves/src/agent/events.rs`, `crates/naves/src/agent/client.rs` (and its tests), the callers of
`AgentClient::start` (`gui/agent_chat.rs`).

- [ ] Types in `events.rs` (owned, no SDK types):

  ```rust
  /// What a setting is for, so that the GUI can place it (spec 5.9).
  pub(crate) enum SettingKind { Model, Thinking, Mode, Other }
  /// One choice of a select.
  pub(crate) struct SettingChoice { pub value: String, pub name: String, pub group: Option<String> }
  /// The value of a setting, and what it can be.
  pub(crate) enum SettingValue { Select { current: String, choices: Vec<SettingChoice> }, Toggle(bool) }
  /// One setting of the agent's session.
  pub(crate) struct SettingView { pub id: String, pub name: String, pub kind: SettingKind, pub value: SettingValue }
  /// A value the GUI sets or remembers.
  pub(crate) enum Chosen { Value(String), Toggle(bool) }
  ```
  `Event::Settings(Vec<SettingView>)` (the whole list each time; add it to `Event::weight`);
  `Command::SetSetting { id: String, value: Chosen }`. `AgentClient::start` takes the remembered values,
  `chosen: Vec<(String, Chosen)>`.
- [ ] Tests first, against the in-process fake agent:
  - `session/new` with vibe's three options (copy them from spec 5.9: `mode`, `model`, `thinking` with category
    `thinking`) gives one `Event::Settings` with kinds Mode, Model, Thinking, in the agent's order;
  - `SetSetting { id: "model", value: Value("zai-glm-5-3") }` sends `session/set_config_option` with that id and
    value and reports the answer's list; a refusal gives the note "{agent} did not take this setting: {message}"
    and the session goes on;
  - a `config_option_update` notification gives `Event::Settings`;
  - remembered values are sent after `session/new`, model first, then in the agent's order, only for options and
    values the agent offers (one for a model that is not offered is skipped, no note), and **before** a prompt that
    was queued during the start;
  - a `SetSetting` during a turn is deferred until the turn ends; one before the session is open waits for it;
  - hostile lists: 10 000 options (16 kept), 10 000 choices (128 kept), an id longer than `MAX_SHORT`, a
    `currentValue` that is not a choice (kept as current, shown as its id), empty groups: no panic.
- [ ] Implement: `fn settings(options: &[v1::SessionConfigOption]) -> Vec<SettingView>` with the kind rule of spec
  5.9 (category `model` or id `model` → Model; category `thought_level` or category/id in `thinking`,
  `thought_level`, `reasoning`, `effort` → Thinking; category or id `mode` → Mode; else Other); grouped selects are
  flattened with `group` set. The set request goes through `cx.send_request(...).block_task()` with the light-request
  deadline the client already uses for such calls (`SESSION_DEADLINE` or a new 10 s one).
- [ ] No GUI change beyond passing `chosen` (empty until Task 5) and ignoring `Event::Settings` in
  `Conversation::apply` for now.
- [ ] Commit: `feat: the ACP client reads and changes the agent's settings`

## Task 5: Remembered settings and models per agent

**Files:** `crates/naves-core/src/prefs.rs`, `crates/naves-core/tests/prefs.rs`, the `prefs_parse` fuzz corpus,
`crates/naves/src/gui/agent_chat.rs`, `docs/manual/src/settings.md`, `CHANGELOG.md`.

- [ ] `AgentCommand` gets `chosen: BTreeMap<String, ChosenValue>` (`ChosenValue` untagged: string or bool) and
  `models: Vec<ModelChoice { value: String, name: String }>`, both skipped when empty, both with the limits of the
  Global Constraints (over the limit: the first 16 / 128 kept, not an error; an entry with an empty or over-long
  key or value dropped). The TOML shape is spec 5.7's example.
- [ ] Tests first: round trip; limits; an old file without the keys; unknown keys still kept; a fuzz seed with both
  keys.
- [ ] GUI: on `Event::Settings`, the running agent's `models` become the choices of its Model setting (if it has
  one), saved when they differ; `agent_start` passes the agent's `chosen` (as `Chosen`) to `AgentClient::start`.
  A test with the fake agent: an agent that sent models has them in the prefs; a second start sends the chosen
  model.
- [ ] Docs: `settings.md` describes `chosen` and `models` (written by the editor; can be deleted). CHANGELOG with
  Task 6's line.
- [ ] Commit: `feat: the editor remembers each agent's settings and models`

## Task 6: The header: settings line and the picker for the running agent's model

**Files:** `crates/naves/src/gui/agent_panel.rs`, `gui/agent_chat.rs` (`agent_set_setting`), `gui/conversation.rs`
(keep the settings: `Conversation::settings: Vec<SettingView>`), `gui/tests/agent_panel.rs`, `docs/manual/src/agent.md`,
`CHANGELOG.md`.

- [ ] Start with the `frontend-design` skill (text in the brief); follow spec 5.9 "The header".
- [ ] Tests first (kittest, fake agent):
  - with vibe's options: the first line shows "Mistral Vibe" and the model's name; the second line has
    "Thinking", its value, "Mode", its value, and "New chat";
  - choosing a model in the picker sends `SetSetting` and stores it in `chosen`; choosing "Low" under Thinking the
    same;
  - during a turn the menus are disabled and their hover text is "Change it when the turn is over";
  - without options: the name alone and "New chat" on the second line; a boolean option is a checkbox;
  - the current model is marked with ✓ and its `WidgetInfo` says selected.
- [ ] Implement: `Conversation` keeps the last `Event::Settings` (cleared on stop and on switch). The picker is one
  `egui::ComboBox` (or `menu_button`) whose closed text is the agent's name (strong) and the current model's name
  (weak); its menu lists every agent with its models indented under it (other agents: from `models` in the prefs;
  choosing one of them goes to Task 7's switch, which you call through a stub `agent_switch_to(id, model)` that
  for now does what `agent_switch` did plus remembering the model). "New chat" moves to the second line.
- [ ] Docs: `agent.md` (the picker, the settings line, that the values are remembered per agent). CHANGELOG
  (Added): "The chat's header lets you choose the agent's model, thinking level and its other settings; they are
  remembered per agent."
- [ ] Commit: `feat: choose the agent's model and thinking level in the chat`

## Task 7: Switching agents keeps the conversation

**Files:** `crates/naves/src/gui/agent_chat.rs`, `gui/conversation.rs`, `gui/agent_view.rs` (the folded line),
`crates/naves/src/agent/events.rs` and `client.rs` (`Command::Prompt { earlier }`), tests, `docs/manual/src/agent.md`,
`CHANGELOG.md`.

- [ ] Tests first:
  - `Conversation::transcript(agent)`: users, agents and map edits in order, no thoughts, tools, pictures or notes;
    cut to the last 32 000 characters at a line start with "(earlier messages left out)"; the exact first line of
    spec 5.9;
  - switching (kittest, two fake agents in a row): the first agent is stopped, the second starts at once, the
    conversation stays with the note "Now talking to {agent}. …", the next prompt carries the block in front of the
    context (the fake agent sees three text blocks: earlier, context, text), the one after it does not; the folded
    line says "Sent with the view and the conversation so far" and unfolds both;
  - "New chat" after a switch drops the block; switching twice before a message keeps one block naming the agent
    that last answered;
  - a map edit row of the first agent still has "Go to" and, while newest, "Undo" after the switch;
  - choosing a model of another agent in the picker switches and stores the model in that agent's `chosen`, so it
    is sent when its session opens.
- [ ] Implement: `agent_switch_to(id, model: Option<String>)` replaces `agent_switch`: remembers the model, sets
  `use_agent`, stops the running agent, keeps the entries, sets `carry = Some(transcript)` when there was anything
  to carry, adds the note, starts the new agent (`agent_start`). `agent_send` puts `carry.take()` into
  `Command::Prompt { earlier }` and into `Entry::User` (a new field `earlier: String`, shown in the fold).
  `agent_new_chat` clears `carry`. The client puts `earlier` (when not empty) as the first text block, before the
  context block (after the guide block of Task 3 when that is owed).
- [ ] Docs: `agent.md` (switching, what the new agent gets). CHANGELOG (Changed): "Switching to another agent in
  the chat keeps the conversation, and the new agent gets it with your next message."
- [ ] Commit: `feat: switching agents keeps the conversation`

## Task 8: Final check

- [ ] Run `make check` (12 jobs, 1200 %), fix what fails, commit fixes as `fix:`/`style:` commits.
- [ ] Planner: review the whole branch against spec 5.9 and the Review Focus; read the guide in full.
- [ ] Push, open the PR, wait for CI (Linux, Windows, coverage).
- [ ] By hand (maintainer): with Mistral Vibe, change the model and thinking; check in a new chat that they were
  kept; switch to OpenCode and ask "what did we talk about?"; ask the agent what Náves is and which data the project
  uses (it should answer from the guide); `pgrep -af '[v]ibe-acp'` shows no agent of this editor after the switch.
- [ ] Merge to `main` after the maintainer's check.
