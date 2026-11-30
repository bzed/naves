<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Agent chat, phase 4: the chat panel and Settings → Agent — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The editor gets its chat: a side panel that opens and closes, on either side, where the user talks to the
agent of Settings → Agent and sees, row by row, what the agent changed on the map. The open points of the phase 3
review are fixed first.

**Architecture:**
- Phase 3 left the data side: `AgentClient` (`crates/naves/src/agent/`), `Conversation` (`gui/conversation.rs`)
  and `impl NavesApp` in `gui/agent_chat.rs` (`agent_send`, `agent_answer`, `agent_cancel`, `agent_new_chat`,
  `agent_stop`, `poll_agent_chat`). This phase draws them and fixes them.
- **The panel** is an `egui::Panel` (left or right) added before the level panel or the stack, so that it is the
  outer one. A pure function in `gui/layout.rs` decides whether it stands beside its side's panel or shares that
  slot with tabs.
- **Map edit rows** come from the editor, not from the agent: when the GUI applies an `EditorRequest::Edit`, it
  pushes `Entry::MapEdit` with the undo step's id, the changed place and a label the MCP tool gave.
- The view code is split from the data code: `gui/agent_panel.rs` (frame, header, slot, toggle) and
  `gui/agent_view.rs` (entries, pinned question, text field). Neither holds state that `Conversation` or a small
  `ChatUi` struct does not.

**Tech Stack:** Rust 1.99; egui 0.37 and `egui_kittest`; `naves_ui::UiExt::markdown_ui` for Markdown (already a
dependency of `naves`); the `image` crate (already in the tree, `png` only) for pictures. **No new dependency.**

**Spec:** `docs/superpowers/specs/2026-11-28-agent-chat-design.md`, 5.6 as revised on 2026-11-30 (read it whole
before any task: it has the wireframe, the words and the rules), 5.7, 6 (Chat, Settings), 8; and the open points of
the phase 3 final review (listed in Tasks 1 to 3). The editor UI spec `2026-11-06-naves-editor-ui.md` sections 4 to 6
(layout, keys, look). Phase 3 is on `main` (`e82f0cb`).

**Execution (maintainer, 2026-11-30):** every task is implemented by a Mistral Vibe agent with
`deepseek-v4-1-flash-1017` through `delegate_task` (mode auto-approve); no other Claude model implements. The
planner (Opus) reviews each task and the whole branch. On an error of the delegate, try again a bit later; on a usage
limit, after midnight.

## Global Constraints

- **Project rules:** AGENTS.md in full. Read `/home/bzed/.claude/skills/linux-basics/SKILL.md` first and follow it.
  - Test first; record RED and GREEN in the report.
  - No panics on untrusted input (the agent's text, titles, pictures and diffs are untrusted).
  - `#[expect(lint, reason = "…")]`, not `#[allow]`; `tracing`, not `println!`.
  - The manual, `CHANGELOG.md` and `clap` help change in the commit that changes behaviour.
  - Every UI task starts by invoking `frontend-design:frontend-design` (AGENTS.md), then follows spec 5.6.
- **Look:** GUI chrome only; colours from `gui/theme.rs` (`active`, `problem`, the quiet text colour of the visuals),
  nothing new; dark is the default; state is never colour alone (mark + words + `WidgetInfo`); egui's default font;
  sentence case; no all-caps labels; motion only where the user unfolds something. The map's items keep their look:
  the only thing the chat draws on the map is the dashed outline of 5.6.
- **Keys:** `Ctrl+E` (action id `agent.chat`), left half; nothing else gets a default key. "Move the chat to the other side" is
  a palette entry (and a shortcut-table row without a default key if the table allows one). "Typing is typing".
- **Sizes (spec 5.6/5.7):** panel default 400 px, min 320 px, max half the window; text held to 70 characters
  (`ui.set_max_width` of 70 × the width of `'n'` in the body font); the map keeps at least 360 px or the slot is
  shared; text field 3 lines growing to 8; tool text shows 40 lines before "Show all"; pictures PNG only, at most
  4 096 px on a side and 8 MiB (phase 3 cap).
- **Prefs (`[agent]`):** `panel = "right" | "left"` (default right), `panel_width` (f32, 320 to 2000, default 400),
  `panel_open` (default false). `panel_width` accepts `400` and `400.0`. Out of range is clamped on load, not an
  error; an unknown `panel` value is a damaged
  section like the other prefs errors. Defaults are not written.
- **Words:** exactly the spec's (5.6 "Words on empty and failed states", the placeholder, the labels "Agent",
  "Agent ●", "Agent ?", "New chat", "Start again", "Go to", "Undo", "Show all", "Sent with the view",
  "Thought for a moment", "New messages ▾", "Plan, {done} of {all} done").
- **Builds and tests on this machine:** `CARGO_BUILD_JOBS=6 nice -n 19 ionice -c 3 systemd-run --user --scope --quiet
  -p CPUQuota=600% -p MemoryMax=16G -p MemorySwapMax=1G <cmd>` while other sessions build; the full check with 12
  jobs and 1200 % when it runs alone. Temporary files under `/tmp` or `/var/tmp`. No test starts a real agent or uses
  the network; no `sleep` to wait for state.
- **Branch:** `agent-chat-4`, in a worktree under `/var/tmp/naves-agent-chat4/wt`. After the shared target dir was
  used by other worktrees, `touch` the changed sources before `make check`.

## Review Focus

1. **The window is narrow or resized while the panel is open:** the map never gets less than 360 px while there is
   room to share the slot, nothing overlaps, and the panel comes back beside its neighbour when the window widens.
   Tested in Task 5 (`slot_for` table test, `a_narrow_window_shares_the_slot`).
2. **The agent sends hostile content:** a 1 MiB line without breaks, a picture that is not a PNG or claims
   60 000 × 60 000 px, Markdown with deep nesting, a diff with no newline. Nothing panics, the frame stays drawn,
   the text is wrapped. Tested in Task 6 (`hostile_content_is_drawn_safely`).
3. **Undo from a map edit row after the user edited too:** "Undo" is only offered while that step is the last one;
   it never undoes the user's edit. Tested in Task 4 (`undo_is_offered_only_for_the_last_step`).
4. **The agent stops or is switched while a question waits or a turn runs:** the pinned question goes away, the
   question is answered "cancelled", no button sends to a dead client, Stop never blocks the frame. Tested in Tasks 1
   and 7 (`stop_does_not_block_the_frame`, `switching_agents_cancels_the_question`).
5. **Typing in the chat:** no tool letter, WASD or digit fires; Esc gives the map the keyboard without stopping the
   turn; Ctrl+E closes only when the field has the cursor. Tested in Task 7 (`typing_fires_no_shortcut`).

---

### Task 1: Stopping an agent never blocks; Windows kills the agent's tree

Phase 3 review: `agent_stop` drops the client, so every Stop blocks the GUI up to 500 ms (`DROP_WAIT`) and cuts the
3 s grace; on Windows nothing is killed.

**Files:**
- Modify: `crates/naves/src/agent/client.rs` (`AgentClient::stop`, `Stopping`), `crates/naves/src/agent/process.rs`
- Modify: `crates/naves/src/gui/agent_chat.rs` (`agent_stop`, a `stopping` list polled in `poll_agent_chat`),
  `crates/naves/src/gui/mod.rs` (field `agents_stopping: Vec<Stopping>`; on exit)

**Interfaces:**
- Produces:
  - `AgentClient::stop(self) -> Stopping`: sends `Command::Stop`, returns at once. The session task closes stdin,
    waits `KILL_AFTER` (3 s), then kills the group. `Stopping::is_over(&mut self) -> bool` (non-blocking).
  - `Stopping::finish_now(self)`: for the editor's exit only: waits at most `DROP_WAIT` and kills the group.
    `Drop for AgentClient` keeps today's behaviour (it is the exit path).
  - `process::kill_command(leader: u32) -> (std::ffi::OsString, Vec<std::ffi::OsString>)`: Unix
    `("kill", ["-KILL", "--", "-{leader}"])`; Windows `("taskkill", ["/T", "/F", "/PID", "{leader}"])`.
    `kill_group` runs it with an argument list and returns whether it exited with success.
  - `NavesApp::agent_stop` moves the client into `agents_stopping`; `tick()` drops the ones that are over. Closing
    the project calls `agent_stop`; the editor's exit calls `finish_now` on every entry.

- [ ] **Step 1: Failing tests:**

  ```rust
  // client.rs
  #[tokio::test] async fn stop_returns_at_once_and_keeps_the_grace() // child script "ignore-stdin-close": stop() returns < 50 ms; the child is alive at 2.5 s and gone by 4 s (deadline poll)
  #[test] fn kill_command_names_the_tree()                          // cfg(unix): ("kill", ["-KILL","--","-42"]); cfg(windows): ("taskkill", ["/T","/F","/PID","42"])
  // gui/tests/agent_chat.rs
  #[test] fn stop_does_not_block_the_frame()                        // in-process fake that never answers; agent_stop() + one harness.run() < 100 ms; agents_stopping.len() == 1; drained after the fake ends
  ```
- [ ] **Step 2:** Run them and see them fail: `cargo test -p naves --locked --bin naves -- stop_ kill_command`.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run them, and `agent::` and `gui::tests::agent_chat`: PASS.
- [ ] **Step 5: Commit** `fix: stopping an agent no longer holds up the editor, and Windows ends its whole tree`
  with a CHANGELOG line under Fixed.

---

### Task 2: The smaller client fixes of the phase 3 review

**Files:**
- Modify: `crates/naves/src/agent/client.rs`, `crates/naves/src/agent/events.rs`,
  `crates/naves/src/gui/conversation.rs`

**Interfaces:**
- Produces:
  - **Cancel while starting:** a `Command::Cancel` while the session is still `Starting` removes the `Prompt`s
    queued so far (they are never sent) and emits, per removed prompt,
    `Event::Note("Not sent: you stopped it before the agent was ready.")`. Commands after the Cancel keep their
    order.
  - **JSON-escaped secrets:** `Redactor::new` also hides the JSON-escaped form of each secret
    (`serde_json::to_string(secret)` without its quotes) when it differs from the secret, so the Windows pipe name
    `\\.\pipe\naves-…` printed in an agent's JSON log is hidden too.
  - **Cut diffs:** `ToolContentView::Diff` gets `cut: bool`, set when the 1 MiB cap cut `old` or `new`. `weight()`
    is unchanged.

- [ ] **Step 1: Failing tests** (client.rs, in-process fake):

  ```rust
  #[tokio::test] async fn a_cancel_while_starting_drops_the_queued_prompts() // fake delays initialize; Prompt "a", Cancel, Prompt "b"; fake sees only "b"; one Note with the text above
  #[test] fn a_json_escaped_secret_is_hidden()                               // secret r"\\.\pipe\naves-0123abcd"; stderr chunk containing its JSON-escaped form -> REDACTED, also split across two chunks
  #[tokio::test] async fn a_cut_diff_says_so()                               // tool_call_update with a 2 MiB new text -> Diff { cut: true, .. }; a small one -> cut: false
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `agent::` and `gui::`: PASS.
- [ ] **Step 5: Commit** `fix: a cancelled start sends nothing, escaped secrets are hidden, cut diffs are marked`
  (CHANGELOG Fixed: the first two; the third is not visible before Task 6).

---

### Task 3: The editor follows `edits/terrain.toml` after a turn; a lost editor is said

**Files:**
- Modify: `crates/naves/src/gui/agent_chat.rs` (`Files` gets `terrain`), `crates/naves/src/gui/edit/mod.rs`
  (`adopt` takes both sets), `crates/naves/src/gui/mod.rs` (`set_agent_access`),
  `crates/naves/src/gui/conversation.rs`
- Modify: `docs/manual/src/mcp.md` (one sentence: the editor reads both edit files again after a turn), `CHANGELOG.md`

**Interfaces:**
- Produces:
  - `EditSession::adopt(&mut self, dir: &Path, ways: Option<&WayEdits>, terrain: Option<&TerrainEdits>)`: one undo
    step with what is `Some`, the rest kept; both files count as seen.
  - `AgentProblems` gets `terrain: Option<String>`: "The agent left edits/terrain.toml damaged: {error}. The editor
    keeps its edits; Ctrl+Z still works." (level Terrain). Cleared when the next terrain edit writes the file.
  - `Entry::Lost` (new variant; drawn in Task 7 with its "New chat" button). `set_agent_access` pushes it once
    when an `agent_client` exists and the access really changed. `Conversation::lost(&self) -> bool` is true while
    it is the newest such state (cleared by `clear()`).

- [ ] **Step 1: Failing tests** (`gui/tests/agent_chat.rs`):

  ```rust
  #[test] fn a_terrain_file_changed_by_the_agent_is_one_undo_step() // fake writes edits/terrain.toml with one valid edit; after TurnEnded the session has it; one undo restores the old file's content
  #[test] fn both_files_changed_are_one_undo_step()                  // ways + terrain in one turn -> one undo takes both back
  #[test] fn a_damaged_terrain_file_is_a_problem()                   // garbage -> the Problems row text above, level Terrain; session unchanged
  #[test] fn switching_access_during_a_chat_says_the_editor_is_lost() // agent running, set_agent_access(false) -> Entry::Lost once; again true -> still one
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `gui::`: PASS.
- [ ] **Step 5: Commit** `fix: the editor reads edits/terrain.toml again after an agent's turn`.

---

### Task 4: Map edit rows: what an agent changed, where, and its undo step

**Files:**
- Modify: `crates/naves/src/mcp/host.rs`, `crates/naves/src/mcp/editor.rs`, `crates/naves/src/mcp/mod.rs`
  (the road tools pass a label)
- Modify: `crates/naves/src/gui/edit/mod.rs` (step ids), `crates/naves/src/gui/agent.rs` (push the row),
  `crates/naves/src/gui/conversation.rs`, `crates/naves/src/gui/agent_chat.rs` (go to, undo, highlight),
  `crates/naves/src/gui/edit/overlay.rs` (`LineStyle::Highlight`), `crates/naves/src/gui/mod.rs`
  (`overlay_shapes` adds the highlight on every level)
- Test: `crates/naves/src/gui/tests/agent_edits.rs` (new), `crates/naves/tests/mcp.rs` unchanged and passing

**Interfaces:**
- Produces:
  - `Host::edit_ways(&self, label: String, op)`: the standalone host ignores `label`. `EditorRequest::Edit` gets
    `label: String`. Labels: `road_add` "Added a way", `road_modify` "Changed way {id}", `road_delete`
    "Deleted way {id}", `road_reset` "Reset way {id} to OpenStreetMap".
  - `edit::StepId(u64)`, `EditSession::last_step(&self) -> Option<StepId>`: the id of the step on top of the undo
    stack; ids count up per session and are never reused (an undo then a new edit gives a new id; a redo gives the
    step back its id).
  - `edit::changed_bounds(before: &[ProjectedWay], after: &[ProjectedWay]) -> Option<ViewRect>`: the bounding box,
    in map metres, of every way whose points differ or that exists on one side only, as the existing
    `mcp::editor::ViewRect`.
  - `Entry::MapEdit { label: String, step: StepId, at: Option<ViewRect> }`. The GUI pushes it after a successful
    `EditorRequest::Edit` (taking `projected` before and after), whether or not an `AgentClient` runs.
  - `NavesApp::agent_go_to(&mut self, at: ViewRect)`: frames it with 10 % margin, at least 50 m across, like
    `go_to_problem`. `NavesApp::agent_undo(&mut self, step: StepId) -> bool`: undoes only when
    `last_step() == Some(step)`, through the same path as Ctrl+Z. `NavesApp::chat_highlight: Option<ViewRect>`,
    set by the view every frame (Task 6) and drawn as a closed `OverlayShape::Line` with `LineStyle::Highlight`:
    dashed, 2 px, `theme::active`.

- [ ] **Step 1: Failing tests:**

  ```rust
  // gui/edit unit tests
  #[test] fn changed_bounds_cover_moved_added_and_deleted_ways() // moved way: union of old and new points; added: its points; deleted: its old points; none -> None
  #[test] fn step_ids_count_up_and_survive_redo()                 // apply, apply, undo, redo -> last_step equals the second id; undo, apply -> a third, new id
  // gui/tests/agent_edits.rs (rmcp client on an in-memory pair, as gui/tests/agent.rs does)
  #[test] fn an_agent_edit_adds_a_map_edit_row()                  // road_modify -> Entry::MapEdit { label: "Changed way {id}", at: Some(rect around the way) }
  #[test] fn go_to_frames_the_place()                             // agent_go_to(rect) -> view_state().rect contains it
  #[test] fn undo_is_offered_only_for_the_last_step()             // agent edit (step a), user edit (step b): agent_undo(a) == false and nothing changes; after Ctrl+Z, agent_undo(a) == true
  #[test] fn the_highlight_is_drawn_on_every_level()              // chat_highlight = Some(r); overlay_shapes() on Terrain and Roads contain one Highlight line with 5 points
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `gui::`, `mcp::` and `--test mcp`: PASS.
- [ ] **Step 5: Commit** `feat: the editor records each map edit of an agent with its place and undo step` (no
  CHANGELOG line yet: nothing shows it before Task 6).

---

### Task 5: The chat panel: open, close, side, width, the shared slot

Invoke `frontend-design:frontend-design` first, then build spec 5.6 "Where it is".

**Files:**
- Modify: `crates/naves-core/src/prefs.rs` (`AgentPrefs`: `panel`, `panel_width`, `panel_open`), its tests,
  `fuzz/corpus/prefs_parse/` (a seed with the three keys)
- Modify: `crates/naves/src/gui/layout.rs` (`slot_for`), `crates/naves/src/gui/dock.rs` (the toggle),
  `crates/naves/src/gui/mod.rs` (`show()` adds the panel), `crates/naves/src/gui/shortcuts.rs` (`agent.chat`
  Ctrl+E), `crates/naves/src/gui/command_palette.rs`
- Create: `crates/naves/src/gui/agent_panel.rs` (`ChatUi`, the frame, the header, the slot tabs; the inside is a
  call into `agent_view::body`, an empty stub in this task)
- Create: `crates/naves/src/gui/tests/agent_panel.rs`
- Create: `docs/manual/src/agent.md` (+ `SUMMARY.md`): opening the chat, the side, the narrow window, and that the
  agent runs with the user's rights (spec 5.5; the rest of the page grows in Tasks 6 to 8). Modify
  `docs/manual/src/gui.md`, `shortcuts.md`, `settings.md` (the three keys), `CHANGELOG.md` (Added).

**Interfaces:**
- Produces:
  - `naves_core::prefs::PanelSide { Left, Right }` (serde lowercase), `AgentPrefs { panel: PanelSide,
    panel_width: f32, panel_open: bool, .. }` with the limits of the Global Constraints.
  - `layout::Slot { Beside, Shared }` and `layout::slot_for(window_width: f32, left_folded: bool, panel_width: f32)
    -> Slot`: `Shared` when `window_width - left - rail - right - panel_width < 360`, where `left` is 300 or the
    22 px strip when folded, `rail` is 56 (count it always; it is the worst case), `right` is 230.
  - `ChatUi { open: bool, side: PanelSide, width: f32, shared_tab: SharedTab, follow: bool, draft: String,
    focus_field: bool }` on `NavesApp` as `chat_ui`, filled from the prefs on start; changes saved through
    `save_prefs` when the user closes, moves or finishes resizing (not every frame).
  - `SharedTab { Neighbour, Agent }`: what a shared slot shows. Opening the panel in a shared slot selects `Agent`.
  - `NavesApp::toggle_chat(&mut self)`, `NavesApp::move_chat(&mut self)`.
  - The dock toggle: a selectable label "Agent", "Agent ●" (state `Working`) or "Agent ?" (an unanswered question),
    left of Settings; `WidgetInfo` role `Button`, selected = open, text "Agent, working" / "Agent, a question waits".
  - Order in `show()`: the bottom dock, then the chat panel when `Beside` (so it is the outer one), then the level
    panel and the rail, then the stack. When `Shared`, the side's panel draws the two tabs ("Layers"/"Agent" on the
    right, "Level"/"Agent" on the left) and then the chosen content at its usual width, or at the chat's width when
    the chat is chosen, held so that the map keeps 360 px: `layout::shared_width(window_width, left_folded,
    panel_width) -> f32` = `min(panel_width, max(230, window_width - left - rail - 360))`.

- [ ] **Step 1: Failing tests:**

  ```rust
  // naves-core prefs tests
  #[test] fn panel_keys_round_trip_and_clamp() // left/250/true -> panel Left, width 320, open; defaults not written; panel = "up" -> damaged section naming "panel"
  // layout unit tests
  #[test] fn slot_for_keeps_the_map_wide()     // table: (1600, false, 400) Beside; (1300, false, 400) Shared; (1300, false, 320) Beside; (880, true, 320) Shared
  #[test] fn shared_width_leaves_the_map_360() // (1100, false, 400) -> 384; (900, false, 400) -> 230; (1600, false, 400) -> 400
  // gui/tests/agent_panel.rs (kittest)
  #[test] fn the_toggle_opens_and_closes_the_panel()   // click "Agent" -> a panel with the header; click ✕ -> gone; prefs panel_open saved
  #[test] fn ctrl_e_opens_the_panel_with_the_cursor()   // key Ctrl+E -> open, the text field has focus
  #[test] fn the_panel_moves_to_the_other_side()        // click ⇆ -> its rect is left of the rail; saved as Left
  #[test] fn a_narrow_window_shares_the_slot()          // 1100 x 800 window: tabs "Layers" and "Agent"; the map's rect is >= 360 px wide; "Layers" shows the stack
  #[test] fn the_toggle_says_the_state()                // conversation Working -> "Agent ●"; an unanswered question -> "Agent ?"; WidgetInfo text matches
  #[test] fn agent_chat_is_in_the_palette_and_rebindable() // the palette lists "Agent: open or close the chat" and "Agent: move the chat to the other side"; the shortcut table test for double assignments passes
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `gui::`, the prefs tests and `make docs`: PASS.
- [ ] **Step 5: Commit** `feat: the chat panel opens on either side of the editor`.

---

### Task 6: The conversation in the panel

Invoke `frontend-design:frontend-design` first, then build spec 5.6 "Inside the panel", items 1 to 3.

**Files:**
- Create: `crates/naves/src/gui/agent_view.rs` (`body`, one function per entry kind), `crates/naves/src/gui/picture.rs`
  (decoding a tool picture to a texture, with the caps)
- Modify: `crates/naves/src/gui/conversation.rs` (fold state per entry, `plan()`), `crates/naves/src/gui/agent_panel.rs`
- Test: `crates/naves/src/gui/tests/agent_view.rs` (new)
- Modify: `docs/manual/src/agent.md` (reading the conversation, map edit rows), `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 4's `Entry::MapEdit`, `agent_go_to`, `agent_undo`, `chat_highlight`; Task 2's `Diff { cut }`.
- Produces:
  - `agent_view::body(app: &mut NavesApp, ui: &mut egui::Ui)`: header (agent name or menu, state word, "New chat" or
    "Start again", ⇆, ✕), the plan line, then a `ScrollArea::vertical().stick_to_bottom(app.chat_ui.follow)` with
    the entries; when the user scrolled up and new entries came, the line "New messages ▾" at the bottom sets
    `follow` again.
  - `picture::decode(mime: &str, bytes: &[u8]) -> Result<egui::ColorImage, String>`: `image/png` only, dimensions
    read from the header first and refused above 4 096 px a side; anything else gives the text
    "A picture ({mime}), not shown". Decoded once per entry and kept as a `TextureHandle` in egui's temp data, keyed
    by the entry's position and the conversation's `dropped` count.
  - Folds: `Conversation` keeps a `BTreeSet<usize>` of unfolded entries by absolute index (`dropped + position`), so
    a fold survives trimming.
  - Map edit row: ✎, the label, "Go to", and "Undo" while `last_step() == Some(step)`. While the row is hovered or has
    focus, `app.chat_highlight = at` (reset to `None` at the start of every frame).
  - Tool rows: mark (`✓ completed`, `… pending/in_progress`, `✗ failed`) + title; unfolded: text in monospace
    (40 lines, then "Show all"), the picture, or the diff (old struck through above new, monospace; the cut sentence
    when `cut`).

- [ ] **Step 1: Failing tests:**

  ```rust
  #[test] fn messages_are_drawn_with_names()           // a User and an Agent entry: "You", the agent's name, the texts; "Sent with the view" unfolds to the context
  #[test] fn markdown_is_rendered()                    // "**bold** and `code`" -> labels "bold" and "code", no asterisks
  #[test] fn thoughts_are_folded()                     // "Thought for a moment" shown, the text not; click -> shown
  #[test] fn tool_rows_say_their_state_in_words()      // completed/in_progress/failed -> WidgetInfo "done"/"running"/"failed" with the title
  #[test] fn a_map_edit_row_goes_and_undoes()          // click "Go to" -> view contains the rect; "Undo" only on the newest; click -> the edit is gone
  #[test] fn pointing_at_a_map_edit_row_outlines_it()  // hover the row -> chat_highlight == Some(rect); move away -> None
  #[test] fn the_plan_stays_on_top()                   // Plan of 4 with 2 completed -> "Plan, 2 of 4 done"; unfolds to 4 rows
  #[test] fn the_view_follows_unless_scrolled_up()     // 200 entries: at bottom; scroll up, add one -> not at bottom, "New messages ▾" shown; click -> at bottom
  #[test] fn hostile_content_is_drawn_safely()         // a 1 MiB word, a PNG header claiming 60000x60000, bytes "not a png" as image/png, image/jpeg, a diff without newline, 500 nested "> " -> frames drawn, no panic, the refusal texts shown
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `gui::`: PASS.
- [ ] **Step 5: Commit** `feat: the chat panel shows the conversation and the agent's map edits`.

---

### Task 7: Talking: the text field, Stop, questions, login, starting again

Invoke `frontend-design:frontend-design` first, then build spec 5.6 "Inside the panel", items 4 and 5, the empty
states and "Keys".

**Files:**
- Modify: `crates/naves/src/gui/agent_view.rs`, `crates/naves/src/gui/agent_chat.rs`
  (`agent_restart`, `agent_switch(id)`), `crates/naves/src/gui/shortcuts.rs` (Esc in the field)
- Test: `crates/naves/src/gui/tests/agent_view.rs`
- Modify: `docs/manual/src/agent.md` (sending, Stop, questions, login, troubleshooting with the exact texts),
  `shortcuts.md`, `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 3's `Entry::Lost`, Task 1's non-blocking `agent_stop`.
- Produces:
  - The field: `TextEdit::multiline(&mut app.chat_ui.draft)`, 3 rows growing to 8, the placeholder of the spec.
    Enter sends `agent_send(ctx, draft.trim())` when not working and not empty, then clears the draft; Shift+Enter is
    a newline; while working Enter does nothing and the button is "Stop" (`agent_cancel`).
  - Esc in the field: `ui.memory_mut(|m| m.surrender_focus(id))`; nothing else. Ctrl+E with the field focused:
    close the panel and give up focus.
  - Pinned block above the field: the newest unanswered `Entry::Question` (title, one button per option,
    the first focused when it appears: `request_focus` once, tracked by request id) or `conversation.login`
    (one button per method → `Command::Authenticate`). The pinned question also stays in the conversation as a row
    with its answer once answered.
  - `NavesApp::agent_restart(&mut self, ctx)`: `agent_stop` then `agent_start`; used by "Start again".
    `NavesApp::agent_switch(&mut self, ctx, id: &str)`: sets `prefs.agent.use_agent`, saves, stops the running agent
    (its question is cancelled by the client), clears the conversation; the next message starts the new one.
  - Empty states with the spec's words: no agent (button "Open Settings → Agent" → `open_settings` on the Agent
    tab), set up and empty, no project (field disabled), stopped (stderr tail in monospace, "Start again"), stuck
    cancel ("Start again"), `Entry::Lost` ("New chat").

- [ ] **Step 1: Failing tests:**

  ```rust
  #[test] fn enter_sends_and_shift_enter_breaks()          // type "a", Shift+Enter, "b", Enter -> fake got "a\nb"; field empty
  #[test] fn while_working_the_button_is_stop()             // state Working -> "Stop" shown; click -> the fake got session/cancel; Enter sends nothing
  #[test] fn a_question_is_pinned_and_focused()             // Question with 3 options -> buttons above the field, the first has focus; click "Allow once" -> fake got Selected(id); the pin goes
  #[test] fn login_buttons_authenticate()                   // AuthNeeded([a, b]) -> two buttons; click b -> Command::Authenticate { method: "b" }
  #[test] fn switching_agents_cancels_the_question()        // question pending; agent_switch("other") -> fake saw Cancelled; conversation empty; no pin
  #[test] fn start_again_restarts()                         // Exited { stderr_tail: "boom" } -> "The agent stopped." and "boom"; click "Start again" -> a new fake session
  #[test] fn the_empty_states_say_what_to_do()              // no agents / agents but empty / no project -> the spec's three texts; the settings button opens Settings on Agent
  #[test] fn typing_fires_no_shortcut()                     // field focused: type "wasdqe123gcvbx" -> view and level unchanged, no tool chosen
  #[test] fn esc_gives_back_the_map_without_stopping()      // Working, field focused, Esc -> field not focused, state still Working, no cancel sent
  #[test] fn ctrl_e_in_the_field_closes_the_panel()         // focused field, Ctrl+E -> panel closed, no focus
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `gui::`: PASS.
- [ ] **Step 5: Commit** `feat: talking to the agent in the chat panel`.

---

### Task 8: Settings → Agent: the agents the chat starts

Invoke `frontend-design:frontend-design` first. Spec 5.7. The tab keeps what phase 3 put there (editor access,
"Use Náves from an agent you start yourself", "Other clients"); a new first section "Agents for the chat" goes above
them.

**Files:**
- Modify: `crates/naves/src/gui/prefs_window.rs` (the section; split into `gui/prefs_agents.rs` if the file passes
  1 000 lines), `crates/naves-core/src/prefs.rs` (`AgentCommand::check`)
- Modify: `crates/naves/src/agent/client.rs` (`probe`), `crates/naves/examples/fake_acp_agent.rs` if a script is
  missing
- Create: `crates/naves/src/agent/presets.rs`
- Test: `crates/naves/src/gui/tests/prefs_window.rs`, client.rs unit tests, prefs tests
- Modify: `docs/manual/src/agent.md` (setting up an agent, the preset table with where each agent documents its ACP
  command), `settings.md`, `CHANGELOG.md`

**Interfaces:**
- Produces:
  - `AgentCommand::check(&self) -> Result<(), String>`: the limits phase 3 enforces on load (id 1 to 64 of
    `[a-z0-9-]`, name and each argument at most 1 024 characters, at most 64 arguments, command not empty), as a
    sentence naming the field. The loader and the tab use it; the tab saves only when every row passes and shows the
    sentence under the row otherwise (phase 3 review: "validate AgentCommand before save").
  - `presets::PRESETS: [Preset; 5]`, `Preset { id, name, program, args: &[&str], docs: &str }`. **[verify]** each
    command against the agent's own documentation when building, and write what was found into the commit message:
    Claude Code `claude-code-acp` (Zed's adapter; check whether it is now `claude-agent-acp`), Codex `codex-acp`,
    Gemini CLI `gemini --experimental-acp` (check whether the flag is now `--acp`), Mistral Vibe `vibe-acp`,
    OpenCode `opencode acp`. Whether a preset's program is installed uses `register::find_in` with
    `app.search_path`.
  - `AgentClient::probe(rt: &Handle, agent: &AgentCommand, dir: &Path) -> impl Future<Output = Result<(String,
    Option<String>), String>>`: start, `initialize` (30 s), stop (Task 1's path); no `session/new`. `dir` is the
    open project's folder, else a `tempfile::TempDir` kept until the probe ends.
  - The section: one row per agent (a radio "Use" for `use_agent`, name, command, one text field per argument with
    "Add argument" and a ✕ per argument, so an argument may hold spaces and nothing is split or quoted), "Test" (shows "Claude Code 1.2.3" with ✓ or the error with ▲), "Remove"; under the list "Add" with a
    menu of the presets (installed first, missing ones marked "not installed") and "Other program…". A new agent
    gets the id of its preset, or `custom-{n}` for the first free n. A fresh install shows "No agent yet. Add one to
    talk to it in the chat panel." and has no agent (spec 5.7).

- [ ] **Step 1: Failing tests:**

  ```rust
  // prefs tests
  #[test] fn agent_command_check_names_the_field()   // id "Claude!", 65 args, empty command -> Err texts naming id, arguments, command
  // client.rs
  #[tokio::test] async fn probe_reports_name_and_version() // fake child -> ("fake", Some("0.1")); the child is gone after
  #[tokio::test] async fn probe_names_a_missing_program()  // "no-such-agent" -> the missing-program text
  // gui/tests/prefs_window.rs
  #[test] fn adding_a_preset_fills_the_row()          // Add -> Codex: row with id "codex", command "codex-acp"; saved
  #[test] fn a_bad_row_is_not_saved()                 // clear the command -> the sentence under the row; prefs file unchanged
  #[test] fn use_picks_the_agent_of_the_chat()        // two rows, click Use on the second -> prefs.agent.use_agent
  #[test] fn test_shows_the_answer()                  // Test with the fake child -> "✓" and its name; with a missing program -> "▲" and the text
  #[test] fn a_fresh_install_has_no_agent()           // default prefs -> the empty text; no agent started
  ```
- [ ] **Step 2:** Run them and see them fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `gui::`, `agent::`, the prefs tests: PASS.
- [ ] **Step 5: Commit** `feat: Settings → Agent sets up the agents the chat starts`.

---

### Task 9: The whole branch: docs, check, Windows CI, by hand

**Files:**
- Modify: `docs/manual/src/agent.md` (read it top to bottom as a new user; it covers spec 8's list),
  `docs/superpowers/specs/2026-11-27-editing-design.md` (the one-line note of spec 8 if it is not there yet),
  `CHANGELOG.md` (one coherent set of lines for the chat)

- [ ] **Step 1:** Remove the `expect(dead_code, …)` attributes that phase 3 put on `events.rs`, `conversation.rs`
  and `agent_chat.rs` for "the next phase"; anything still unused is deleted, not silenced.
- [ ] **Step 2: Run the whole check.**
  Run: `touch crates/naves/src/main.rs && CARGO_BUILD_JOBS=12 nice -n 19 ionice -c 3 systemd-run --user --scope
  --quiet -p CPUQuota=1200% -p MemoryMax=16G -p MemorySwapMax=1G make check`
  Expected: every step passes, coverage at or above 85 %.
- [ ] **Step 3: Windows CI.** Push `agent-chat-4` and open a pull request, so that the Windows job compiles the
  phase 3 and 4 code for the first time (it never has). Fix what it finds before merging.
- [ ] **Step 4: By hand** (the maintainer, or the planner with the maintainer's agent): one real agent from a
  preset; the panel on both sides and in a narrow window; a road edit by the agent shows a ✎ row, the outline, Go to
  and Undo; a permission question; Stop; closing the editor during a turn leaves no agent process
  (`pgrep -af '[c]laude-code-acp'` empty after 4 s).
- [ ] **Step 5: Commit** `docs: the agent chat in the manual` (if anything changed), then merge to `main` after the
  final review (standing OK for finished, reviewed, green branches).
