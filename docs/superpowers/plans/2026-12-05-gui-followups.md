<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>

SPDX-License-Identifier: AGPL-3.0-or-later
-->

# GUI follow-ups after the 3D view (2026-12-05) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix the agent start that hides the model choice, give the map fixed views to return to, give the side
panels a clear structure, and make a project (the Berchtesgaden example first) get every input and every generated
level without manual steps.

**Architecture:** Four independent parts, each on its own branch and worktree, merged one by one: A (agent
arguments), B (view presets: `naves-render` camera maths, the `Viewport` trait, an overlay on the map), C (a section
helper and the reordered left and right panels), D (a fact-finding task, then automatic level generation on open,
`naves landcover fetch`, `naves osm fetch` and `naves fetch`).

**Tech Stack:** Rust 1.99, egui/eframe 0.37 + `egui_kittest`, `naves-render` (wgpu, glam `DVec3`), `ureq`,
`serde_json`, existing `naves-export` fetch helpers (`imagery_fetch::{Limited, with_tries, http_error}`).

**Spec:** none separate; the maintainer's requests of 2026-12-05 (quoted under each part) and the design decisions
written in this plan. AGENTS.md applies in full.

## Global Constraints

- AGENTS.md rules: test first, `make check` green, coverage ≥ 85 %, no `unwrap`/`expect`/indexing on untrusted data,
  `#[expect(..., reason)]` only, docs + CHANGELOG line in the same commit as user-visible changes.
- No new dependencies. Every part reuses crates already in the workspace.
- Build/test with `CARGO_BUILD_JOBS=12`, inside `systemd-run --user --scope -p MemoryMax=24G -p CPUQuota=1200%`.
  Worktrees and scratch go under `/var/tmp`, never `$HOME`.
- GUI chrome stays dark by default and colourblind-safe: only the tokens in `crates/naves/src/gui/theme.rs`
  (`GROUND`, `PANEL`, `RAISED`, `INK`, `INK_QUIET`, `ACTIVE`, `PROBLEM`, `BOX`). No new colours.
- Shortcut defaults stay on the left half of the keyboard. This plan adds no new shortcuts.
- Network fetchers send the generic User-Agent the existing fetchers use, retry with `with_tries`, and cap answers
  with `Limited`. Tests never touch the network (fake server or `file://` seam, as `tests/dem_fetch.rs` does).

## Who does what

- **Implementation of Tasks A1, A2, B1, B2, B3, D3, D4, D5:** Mistral Vibe `deepseek-v4-1-flash-1017` through
  `delegate_task` (mode auto-approve). Each brief points at this plan and the task number and gives the absolute paths
  of the linux-basics skill (`/home/bzed/.claude/skills/linux-basics/SKILL.md`) and AGENTS.md.
- **Tasks C1–C3 (side panel design and build) and D1–D2 (fact finding, automatic levels):** Opus. These need
  judgement that the plan cannot pin down fully.
- **Review of every task:** Opus. For B3 and C1–C3 the review includes a screenshot from a headless sway (recipe at
  the end).

## Review Focus

- A project whose `settings.toml` already holds `args = [""]` (the maintainer's own file): the agent must start
  without editing the file by hand. Test in A1.
- A 3D view button pressed before the terrain is loaded (no camera yet): the preset must take effect once the
  terrain is there, not be lost. Test in B2.
- A map with a huge height range (2048 grid, 0.5 height scale, Alps): top-down must show the whole map, the side
  views must not put the eye under the ground. Tests in B1.
- The left panel on a 900 px-tall window with every Project section open: it scrolls, and no section header is
  drawn twice or overlapped. Test in C2.
- `naves fetch` on a project that already has some inputs (the example lists Copernicus DEM files): it fetches only
  what is missing and never rewrites a listed source. Test in D5.

---

## Part A: agent arguments (maintainer: "missing the model selector in the acp connector")

Root cause, corrected during execution 2026-12-05: the first guess (an `args = [""]` reaching `vibe-acp`) was
wrong; the loader has dropped blank arguments since 4177f6f (2026-12-01). The maintainer's `settings.toml` was never
saved again after that, so no agent session ran in their editor after phase 5, and the model choice inside the agent
dropdown is only filled from a session's `configOptions` (vibe-acp 3.2.1 sends `mode`, `model` with 4 choices,
`thinking`). A session opened only with the first message. Added Task A3: the chat starts its agent when the panel
opens. A1 shrank to keeping non-blank arguments as typed.

Branch `agent-args`, worktree `/var/tmp/naves-followups/agent-args`.

### Task A1: empty arguments are never passed to an agent

**Files:**
- Modify: `crates/naves-core/src/prefs.rs` (where `AgentCommand` is read)
- Modify: `crates/naves/src/gui/prefs_agents.rs:85-100` (draft → `AgentCommand`)
- Test: `crates/naves-core/tests/prefs.rs`, `crates/naves/src/gui/tests/prefs_window.rs`

**Interfaces:**
- Produces: loading prefs drops every arg that is empty or only whitespace. The settings draft does the same when it
  turns into an `AgentCommand`. An arg with spaces around real text is kept as it is.

- [ ] **Step 1: Write the failing tests**
  - `prefs.rs`: `an_empty_agent_argument_is_dropped_on_load`: a settings file with
    `args = ["", "  ", "--x"]` loads with `args == ["--x"]`.
  - `prefs_window.rs`: `an_empty_argument_row_is_not_saved`: open Settings → Agent, press "+" for a new argument,
    leave it empty, save; the saved prefs have no empty argument.
- [ ] **Step 2: Run them, both fail.** `cargo test -p naves-core --test prefs an_empty_agent` and
  `cargo test -p naves --lib an_empty_argument_row`.
- [ ] **Step 3: Implement.** Filter with `!arg.trim().is_empty()` in both places.
- [ ] **Step 4: Run them, both pass.**
- [ ] **Step 5: Commit** `fix: empty agent arguments are not passed to the agent`, with a CHANGELOG line under Fixed.

### Task A2: an agent that exits during start says why in the chat

**Files:**
- Test: `crates/naves/src/gui/tests/agent_chat.rs`, using the fake agent `crates/naves/examples/fake_acp_agent.rs`
- Modify (only if the test fails): `crates/naves/src/agent/client.rs`, `crates/naves/src/gui/agent_chat.rs`

- [ ] **Step 1: Write the test** `an_agent_that_exits_at_start_shows_its_error`: give the fake agent a mode that
  writes `usage: fake [-h]\nfake: error: unrecognized arguments` to stderr and exits 2 before `initialize`. After
  sending a message, the conversation holds a row containing `unrecognized arguments` and the agent toggle reads
  `Agent ?`.
- [ ] **Step 2: Run it.** If it passes, keep the test, commit it as `test:` and stop here.
- [ ] **Step 3 (only on failure):** carry the last 20 stderr lines (already redacted by the client) into the
  `Stopped` event's text and show it as the conversation's error row.
- [ ] **Step 4: Run it, it passes. Commit** `fix: the chat says why an agent stopped during start`, with a CHANGELOG line.

After merging part A: rebuild `target/debug/naves` on main (memory rule) and ask the maintainer to recheck the
model choice inside the agent dropdown.

---

## Part B: default views (maintainer: "5 buttons (eagle eye, from north / east / west / south)"; decided: the 3D view gets the five, the 2D map gets "fit map")

Branch `view-presets`, worktree `/var/tmp/naves-followups/view-presets`.

Design (Opus, frontend-design pass done 2026-12-05). The buttons form a compass rose in the top-right corner of the
map, 8 px from both edges, so it reads as part of the map and not as a toolbar. It is a 3×3 grid of 28 px square
buttons with no gaps: `N` top middle, `W` middle left, `◎` centre (from above), `E` middle right, `S` bottom middle,
corners empty. Behind the grid: a `PANEL` rectangle, radius 4, 92 % opaque, so the letters stay readable over bright
relief. Buttons use `RAISED` fill and `INK` text. Hover and keyboard focus get a 2 px `ACTIVE` outline. The button of
the preset last used stays outlined in `ACTIVE` until the camera moves. A letter is the side the camera stands on;
the tooltip and accessible name spell it out: "View from the north", "View from the east", "View from the south",
"View from the west", "View from above". In the 2D map the same corner holds one 28 px button `⤢`, named
"Show the whole map".

### Task B1: camera presets in `naves-render`

**Files:**
- Modify: `crates/naves-render/src/camera.rs`
- Test: `crates/naves-render/tests/camera.rs` (create if absent; else the existing camera test file)

**Interfaces:**
- Produces:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum ViewPreset { Above, North, East, South, West }
  impl Camera {
      /// A camera that shows the whole box `bounds` (map metres, z = height) from `preset`.
      pub fn preset(preset: ViewPreset, bounds: (DVec3, DVec3), ground: &dyn Ground) -> Self;
  }
  ```
  Values: `Above` → pitch −89°, yaw 0 (north up). Side views → pitch −35°. The yaw is where the camera looks
  (clockwise from north): North → π (looks south), East → −π/2 (looks west), South → 0, West → π/2. Then
  `frame(bounds)`, then `keep_above(ground)`.

- [ ] **Step 1: Write the failing tests** (a flat `Ground` stub at z = 0 and a box `(0,0,0)–(8192,8192,1800)`):
  - `above_looks_straight_down_with_north_up`: pitch < −88°, |yaw| < 1e-9.
  - `side_presets_look_across_the_map`: for each side, yaw as listed (compare with `rem_euclid(TAU)`), pitch = −35°.
  - `every_preset_shows_all_corners`: each of the 8 box corners projects (via `view_proj(1.0, 1.0, 1e6)`) inside NDC
    x, y ∈ [−1, 1] for every preset.
  - `presets_stay_above_the_ground`: with a stub ground of 5000 m everywhere, `eye.z ≥ 5000 + MIN_CLEARANCE`.
  - `a_box_with_nan_leaves_a_usable_camera`: bounds with NaN give a finite eye (frame already skips; pin it).
- [ ] **Step 2: Run, they fail** (`cargo test -p naves-render --test camera`).
- [ ] **Step 3: Implement `Camera::preset`.**
- [ ] **Step 4: Run, they pass. Commit** `feat(render): camera presets from above and from the four sides`.

### Task B2: the views take a preset

**Files:**
- Modify: `crates/naves/src/gui/viewport/mod.rs` (trait), `crates/naves/src/gui/viewport/terrain.rs`
- Modify: `crates/naves/src/gui/mod.rs` (app methods)
- Test: `crates/naves/src/gui/tests/viewport3d.rs`, `crates/naves/src/gui/tests/viewport.rs`

**Interfaces:**
- Consumes: `ViewPreset`, `Camera::preset` (B1).
- Produces:
  - `Viewport::show_preset(&mut self, preset: ViewPreset) -> bool`, default `false` (a view without presets).
    `TerrainViewport` returns `true`. It builds the bounds from its heightmap: x, y from 0 to the map size, z from
    the min to the max height. Without a scene yet it keeps the preset in a new `pending_preset: Option<ViewPreset>`
    field and applies it at the first `show` that has a scene, before the `pending` focus.
  - `NavesApp::show_whole_map(&mut self)`: sets the active view's focus to
    `ViewFocus { center: (size/2, size/2), span_m: size }`, where `size` is the map size in metres from the project
    (the value the Project panel shows as "Map: 8192 m").
  - `NavesApp::view_preset(&mut self, preset: ViewPreset)`: calls `show_preset`; when it returns `false`, calls
    `show_whole_map`.

- [ ] **Step 1: Write the failing tests:**
  - `viewport3d.rs`: `a_preset_before_the_terrain_is_kept` (call `show_preset(Above)` before the first frame, run
    frames until the scene exists, camera pitch < −88°); `the_north_preset_looks_south` (yaw ≈ π).
  - `viewport.rs`: `show_whole_map_centres_the_2d_map` (after panning away, focus centre = map centre ± 1 m,
    span = map size ± 1 m).
- [ ] **Step 2: Run, they fail.**
- [ ] **Step 3: Implement as above.**
- [ ] **Step 4: Run, they pass. Commit** `feat(gui): views can be put on a preset camera`.

### Task B3: the compass rose and the whole-map button

**Files:**
- Create: `crates/naves/src/gui/view_presets.rs` (`pub(super) fn overlay(app: &mut NavesApp, ui: &mut egui::Ui, map: egui::Rect)`)
- Modify: `crates/naves/src/gui/mod.rs` (call it at the end of `map_ui`, after the view has drawn)
- Test: `crates/naves/src/gui/tests/view_presets.rs` (+ `mod view_presets;` in `tests/mod.rs`)
- Docs: `docs/manual/src/gui.md` (a short "Finding your way back" paragraph); `CHANGELOG.md` (Added)

**Interfaces:**
- Consumes: `NavesApp::view_preset`, `NavesApp::show_whole_map` (B2).

- [ ] **Step 1: Write the failing tests** (kittest, accessibility labels from the design above):
  - `the_2d_map_has_a_whole_map_button`: label "Show the whole map" exists, "View from above" does not.
  - `the_3d_view_has_five_preset_buttons` (GPU harness as in `viewport3d.rs`): all five labels exist.
  - `pressing_view_from_above_turns_the_camera_down`: click it, run frames, pitch < −88°.
  - `the_whole_map_button_resets_the_2d_view`: pan, click, focus = map centre.
- [ ] **Step 2: Run, they fail.**
- [ ] **Step 3: Implement the overlay** exactly as in the design (sizes, tokens, names). Use `egui::Area` anchored to
  `map.right_top()` with offset (−8, 8), order `Foreground`, so map clicks under the empty corners still reach the
  map.
- [ ] **Step 4: Run, they pass.** Opus takes a screenshot (recipe below) of both views before review.
- [ ] **Step 5: Commit** `feat(gui): compass rose with five views in 3D, whole-map button in 2D`.

---

## Part C: side panel structure (maintainer: "the panes on the left and right side need a bit better structuring, too much information without a break between different topics/settings")

Branch `panel-sections`, worktree `/var/tmp/naves-followups/panel-sections`. Implemented by Opus.

Current state, from a screenshot of the example on 2026-12-05: the left panel runs the item list (Earthwork, 9
shapes, also on level 0 where nothing can be placed) straight into the Project form. The form has nine fields, a
summary line and four file lists, separated only by blank lines. Long file names wrap in the middle. The right panel
puts the base maps, the Problems switch and the level stack in one column with no headings.

Design (Opus, frontend-design pass 2026-12-05). The stack on the right is already the memorable element: a
geologist's column of coloured strata. The panels borrow from it instead of adding decoration.
- **Level head (the one bold move):** the left panel opens with the active level as a stratum. A 4 px bar in the
  level's colour (`band_colour()`), then the digit and name in strong `INK` ("4 Roads and paths"), then the level's
  status line in `INK_QUIET` under it. It matches the active row in the stack, so the two panels read as one object.
- **Sections:** a title in strong `INK` at body size + 1 pt. A count or summary sits right-aligned in `INK_QUIET`
  ("2 files", "8192 m"). Under the title, a 1 px `BOX` rule at 50 % alpha. 14 px above each section except the
  first, 6 px between rule and body. A section folds with a click on its title (a ▸/▾ chevron in `INK_QUIET`). The
  folded state lives in egui memory per section id, for the session. No boxes, no cards, no shadows.
- **File lists:** the file name only, one line, truncated with "…" at the end. The full path in the tooltip.
  Actions (Import, Refresh…) in one row under the list.
- **Copy:** sentence case, the names people use ("Elevation", not "DEM"; "Map size", not "grid").

Section layout:
```
LEFT (level 0 Project)          LEFT (levels 1–7)              RIGHT
▌0 Project                      ▌4 Roads and paths             Base map
 Project settings are on…        Placing roads…                 ◉ Relief ○ Slope ○ Height
▾ Place                         ▾ Items          124 items     ○ Ground ○ Imagery
  Name / Latitude / Longitude     search, scope, list          ☑ Problems on the map
  Real extent                   ▾ Roads           (level body) Levels
▾ Map size          8192 m        stats / status                (the stack, unchanged)
  Horizontal / Height scale     ▸ Earthwork shapes  9          Selected        (only with a
  Terrain grid / Material grid                                   (properties)    selection)
  "vertex every 4.00 m"
▾ Imagery
  Brightness
▾ Sources            4 kinds
  Elevation (2) … names
  Land cover (1)
  OpenStreetMap (2)  [Import][Refresh…]
  Imagery (2)
```
Earthwork shapes leave the item list of levels 1–7 for a section of their own, folded by default. Level 0 shows no
items.

### Task C1: the section helper and the level head

**Files:**
- Create: `crates/naves/src/gui/section.rs`:
  - `pub(super) fn section(ui: &mut egui::Ui, id: &str, title: &str, aside: Option<&str>, default_open: bool, body: impl FnOnce(&mut egui::Ui)) -> bool` (returns whether it is open)
  - `pub(super) fn level_head(app: &NavesApp, ui: &mut egui::Ui)`
  - `pub(super) fn file_row(ui: &mut egui::Ui, path: &str)` (name only, truncated, path in tooltip)
- Test: `crates/naves/src/gui/tests/section.rs`

- [ ] **Step 1: Failing tests:** `a_section_title_folds_its_body` (the body label disappears after clicking the
  title and comes back after a second click); `a_file_row_shows_the_name_and_the_path_on_hover` (label
  `copy.osm.pbf`, hover text `osm/copy.osm.pbf`); `the_level_head_names_the_active_level` ("0 Project" on open,
  "4 Roads and paths" after activating Roads).
- [ ] **Step 2: Run, they fail. Step 3: implement. Step 4: pass.**
- [ ] **Step 5: Commit** `feat(gui): panel sections and the level head`.

### Task C2: the left panel in sections

**Files:**
- Modify: `crates/naves/src/gui/mod.rs` (`left_panel`, `settings_ui`), `crates/naves/src/gui/levels/*.rs` (each
  `panel` wraps its body in sections), `crates/naves/src/gui/palette.rs` (earthwork shapes out of the item list into
  their own section; no list on level 0)
- Test: `crates/naves/src/gui/tests/levels.rs`, `crates/naves/src/gui/tests/palette.rs`, existing tests adjusted
  only where a label moved
- Docs: `docs/manual/src/gui.md` (panel description), CHANGELOG (Changed)

- [ ] **Step 1: Failing tests:** `the_project_panel_has_four_sections` (titles Place, Map size, Imagery, Sources);
  `level_0_shows_no_items`; `earthwork_shapes_are_a_section_of_their_own` (on Terrain: section "Earthwork shapes"
  exists folded, item list has no "Pad"); `a_short_window_scrolls_the_left_panel` (900 px window, all sections
  open: the last section's title is reachable by scrolling and appears once).
- [ ] **Step 2–4: fail, implement, pass.** Opus screenshot of levels 0, 1, 4, 7.
- [ ] **Step 5: Commit** `feat(gui): the left panel is grouped into sections`.

### Task C3: the right panel in sections

**Files:**
- Modify: `crates/naves/src/gui/stack.rs`, `crates/naves/src/gui/mod.rs` (`properties_ui` inside a "Selected" section)
- Test: `crates/naves/src/gui/tests/stack.rs`

- [ ] **Step 1: Failing tests:** `the_right_panel_has_base_map_and_levels_sections`;
  `selected_appears_only_with_a_selection`; the Problems checkbox is labelled "Problems on the map".
- [ ] **Step 2–4: fail, implement, pass.** Screenshot.
- [ ] **Step 5: Commit** `feat(gui): the right panel is grouped into sections`.

---

## Part D: a project gets everything automatically (maintainer: "the example project needs to have osm data and streets and all other items we can do automatically already"; "I tasked naves to download osm data then, … everything else after that is missing")

Branch `auto-project`, worktree `/var/tmp/naves-followups/auto-project`.

Known on 2026-12-05: on open, the GUI is on level 0 with the hint "Press 1 to read the terrain". The OSM copy is
there (made 2026-12-04 23:06), but no generated roads, bridges or objects were visible to the maintainer. Road
generation at 2048 takes about 10 min (606 s measured 2026-11-28) and shows only a spinner on the Roads panel. There
is no fetcher for land cover or OSM: the README uses `curl`. The 2D map also smears the DEM's edge rows across the
area outside the elevation data (stripes left and right of the map); D1 checks whether that is the map or the margin.

### Task D1 (Opus): find out what stops the levels after OSM

- [ ] Drive the GUI on a copy of the example (`cp -a` to `/var/tmp/naves-followups/example`, own `XDG_*` dirs) through
  a kittest e2e test (see `gui/edit/e2e.rs`), since keys do not reach a headless sway window. Record which levels
  start by themselves, which wait for a key, how long each takes, and the `RoadsState` after an OSM import
  (Generating / Failed / ToolsMissing / Ready).
- [ ] Write the findings into this plan under D1 (a short list) and fix D2's file list from them. A bug found here
  (e.g. roads not restarted after an import) gets its own red-green fix commit before D2.

### Task D2 (Opus): every level is generated on open, with visible progress

Behaviour (decided here): when a project opens, or an input changes (import, fetch, edit saved), every level whose
inputs exist starts in the background in stack order, without a key press. Level 0 stays active. In the stack, a
level still working shows a spinner in place of its digit, and a failed one shows `▲` in `PROBLEM` with the reason
in its tooltip. The level head (C1) of a working level says what it is doing ("Placing roads, 3 of 5 stages").
Generated layers are drawn as soon as they arrive.

- [ ] **Step 1: Failing e2e tests** (fixture project, fake tools): `opening_a_project_generates_every_level` (no
  key pressed; after polling with a deadline, the roads state is Ready and the Objects layer has items);
  `a_failed_level_says_why_in_the_stack`; `an_osm_import_regenerates_the_roads`.
- [ ] **Step 2–4: fail, implement (files per D1), pass.**
- [ ] **Step 5: Commit** `feat(gui): every level is generated when a project opens`, manual + CHANGELOG.

### Task D3: `naves landcover fetch`

**Files:**
- Create: `crates/naves-export/src/landcover_fetch.rs` (+ `pub mod` in `lib.rs`)
- Modify: `crates/naves/src/cli.rs` (subcommand `landcover fetch <project>`)
- Test: `crates/naves-export/tests/landcover_fetch.rs`, `crates/naves/tests/cli.rs`
- Docs: `docs/manual/src/cli.md`, CHANGELOG

**Interfaces:**
- Produces:
  ```rust
  pub fn worldcover_tiles(window: &GeoWindow) -> Vec<String>; // e.g. "N45E012", sorted, deduplicated
  pub fn worldcover_url(base: &str, tile: &str) -> String;
  pub fn fetch_landcover(project_dir: &Path, project: &Project, base: &str, progress: &dyn Fn(&str)) -> Result<Vec<PathBuf>, FetchError>;
  ```
  Tiles are 3° × 3°, named by the south-west corner (`floor(lat/3)*3`, `floor(lon/3)*3`). `N`/`S` and two digits,
  `E`/`W` and three digits. URL: `{base}/v200/2021/map/ESA_WorldCover_10m_2021_v200_{tile}_Map.tif`, with
  `base = https://esa-worldcover.s3.eu-central-1.amazonaws.com`. Files go to `landcover/`, written atomically. Each
  is added to `sources.land_cover` if not listed, and the project file is saved atomically. A file already there is
  not fetched again. Cap: 200 MiB per tile.
- [ ] **Step 1: Failing tests:** `the_example_window_needs_one_tile` (Berchtesgaden window → `["N45E012"]`);
  `a_window_across_the_equator_and_meridian` (lat −1..1, lon −1..1 → `N00E000, N00W003, S03E000, S03W003`);
  `fetch_writes_and_lists_the_tile` (local fake server, the seam the `dem_fetch` tests use);
  `an_existing_tile_is_not_fetched_again`.
- [ ] **Step 2–4. Step 5: Commit** `feat: naves landcover fetch (ESA WorldCover)`.

### Task D4: `naves osm fetch`

**Files:**
- Create: `crates/naves-export/src/osm_fetch.rs`
- Modify: `crates/naves/src/cli.rs` (`osm fetch <project>`), `crates/naves/src/gui/osm_import.rs` (a "Fetch OSM data"
  button, shown when `sources.osm` is empty)
- Test: `crates/naves-export/tests/osm_fetch.rs`, fuzz target `fuzz/fuzz_targets/osm_overpass_json.rs`
- Docs: `docs/manual/src/cli.md`, CHANGELOG

**Interfaces:**
- Consumes: `osm_import::import_window`, `naves_formats::osm_pbf::write_pbf`, `naves_formats::osm::OsmData`,
  `osm_import::import_with`.
- Produces:
  ```rust
  pub fn overpass_query(window: &GeoWindow) -> String;
  pub fn osm_from_overpass_json(reader: impl Read) -> Result<(OsmData, usize /* skipped */), OsmFetchError>;
  pub fn fetch_osm(project_dir: &Path, project: &Project, endpoint: &str, progress: &dyn Fn(&str)) -> Result<PathBuf, OsmFetchError>;
  ```
  Query, exactly: `[out:json][timeout:600][maxsize:1073741824];(nwr(S,W,N,E););(._;>;);out body;` (degrees with 7
  decimals). It is sent as the POST form field `data` to `https://overpass-api.de/api/interpreter`. The answer is
  capped at 1 GiB. Elements without `id`, nodes without `lat`/`lon` and unknown member types are skipped and
  counted. The result goes to `osm/overpass.osm.pbf` (atomic), gets listed in `sources.osm` (project saved
  atomically), and then `import_with(.., refresh = false, ..)` runs.
- [ ] **Step 1: Failing tests:** `the_query_names_the_window`; `overpass_json_becomes_osm_data` (small fixture
  with a node, a way and a multipolygon relation); `bad_elements_are_skipped_not_fatal`; `fetch_lists_and_imports`
  (fake endpoint); the fuzz target with the fixture as seed (AGENTS.md: untrusted parser).
- [ ] **Step 2–4. Step 5: Commit** `feat: naves osm fetch (Overpass) for projects without extracts`.

### Task D5: `naves fetch` and "Get missing data"; the example uses it

**Files:**
- Modify: `crates/naves/src/cli.rs` (`fetch <project>`), the Sources section of the Project panel (button
  "Get missing data")
- Modify: `examples/berchtesgaden/README.md` (curl blocks replaced by `naves fetch`; DOP40 stays an optional
  `naves imagery fetch bayern-dop40`; the results sections keep their dates and say which inputs they used)
- Test: `crates/naves/tests/cli.rs`, `crates/naves/src/gui/tests/osm_import.rs`
- Docs: `docs/manual/src/getting-started.md` (first steps: `naves new` → `naves fetch` → `naves gui`), CHANGELOG

Behaviour: for each kind with no listed file that exists on disk, fetch it: elevation (`dem fetch`), land cover
(D3), OSM (D4, then import), imagery (`imagery fetch sentinel2-scenes`). A kind that has at least one existing
listed file is left alone. Listed files that are missing are reported by name with the command that fetches them,
never replaced silently. Each kind's failure is reported, and the remaining kinds still run.
- [ ] **Step 1: Failing tests:** `fetch_skips_kinds_that_are_there`; `fetch_reports_a_listed_file_that_is_missing`;
  `one_failing_kind_does_not_stop_the_others` (fake endpoints); GUI `get_missing_data_runs_in_the_background`.
- [ ] **Step 2–4. Step 5: Commit** `feat: naves fetch gets every missing input of a project`.

---

## Screenshot recipe (Opus review of B3, C1–C3, D2)

The same isolation as for Wine: a new headless sway of its own, stopped by PID, never `pkill sway`.
```sh
W=$(mktemp -d /var/tmp/naves-shot.XXXXXX); mkdir -p $W/run $W/cfg $W/cache; chmod 700 $W/run
printf 'output HEADLESS-1 resolution 1920x1080\n' > $W/sway.cfg
XDG_RUNTIME_DIR=$W/run WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 sway -c $W/sway.cfg & echo $! > $W/sway.pid
WAYLAND_DISPLAY=$W/run/wayland-1 XDG_CONFIG_HOME=$W/cfg XDG_CACHE_HOME=$W/cache \
  systemd-run --user --scope -q -p MemoryMax=14G target/debug/naves gui <copy of the project> &
WAYLAND_DISPLAY=$W/run/wayland-1 grim $W/shot.png
```
Keep the user's `XDG_RUNTIME_DIR` for `systemd-run` (only `WAYLAND_DISPLAY` points into `$W`). Keys do not reach the
window (no seat): reach a state through a kittest test or a project file prepared for it, not through `wtype`.

## Order

A first (small, unblocks the maintainer), then B, C and D in parallel worktrees. C merges before D2 (D2 uses the
level head). Each part merges on its own once `make check` is green and Opus has reviewed it; after each merge,
rebuild `target/debug/naves` on main.
