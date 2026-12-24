<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 3D Phase 1b: Model Search and Mods Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A general catalog of every model of the game and the project's chosen mods, searchable by class name,
in-game name, description, file name and path, shown in the model browser with categories and mod chips; a per-project
mods list that the build declares in `requiredAddons` and the build output.

**Architecture:** `dayzmake-core` 0.7.1 has the catalogue and the search: `index::catalogue` (`ShapeIndex` per source,
`Catalogue` over the game and the mods: classes, in-game names, descriptions, sizes with fixed proxies) and
`index::find`. `naves-export::model_catalog` joins them for one project: it picks the sources, keeps their caches in
Náves' own cache folder, groups the entries by model and adds the category. The GUI's palette items for models come
from it; `catalog_search` (MCP) uses the same search. The project gains `[[mods]]`; the build collects the mods its
placed and generated models come from.

**Tech Stack:** Rust 1.99; `dayzmake-core` 0.7.1 (bumped from 0.6.3 in all three crates in Task 1) with feature `index`
(new for Náves); `naves-core` (`project`),
`naves-export` (`config`, `build`, `generate`), `naves` (GUI `palette`, `palette_list`, `levels`, MCP `objects`).

**Measured** (2026-12-24, 0.7.0, the maintainer's install, 151 PBOs, other builds running): 13 498 entries; first load
about 7 s, later ones about 1 s; a search 2–6 ms; about 360 MiB of memory, most of it the merged config. The core is
fast enough for this phase.

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` sections 5.0 (items 5–7), 5.1, 5.4 ("The general
catalog"), 5.11, 7 (phase 1b). Phase 1a (`2026-12-02-naves-3d-phase1a-browser-and-mouse.md`) is merged; this plan
extends its browser.

## Global Constraints

- AGENTS.md in full; UI work starts with `/frontend-design:frontend-design`; chrome dark and colourblind-safe.
- Enabling `index` on `dayzmake-core` is a dependency change: review (it pulls `csv`; check RustSec, licence) in the
  commit message, `make deny`.
- No game data in tests: synthetic installs built with `naves_export::testing` PBO helpers and the ODOL test builder;
  real installs only in `#[ignore = "needs DayZ"]` tests.
- Search: the rules and the order of `index::find`: case ignored; words in any order, all must match; class or file
  name first, then the in-game name, the folder names, the description and tags. (Design call 15 had the description
  before the path; the core's order replaces it, so that Náves has no search of its own.) Stringtables resolve `$STR_…`
  in English unless the user setting `language` says otherwise.
- Categories from the model's folder via a mapping table in Náves (design call 14); unknown folders → Props.
- Mods: stored by Workshop id and name (folder-only mods by folder name, found under a per-user mods path setting);
  never an absolute path in the project file. A missing chosen mod that the map uses fails the build with a message
  naming the mod and where to get it (design call 16); an unused chosen mod is a note.
- **Caches in Náves' own folder** (maintainer, 2026-12-24): `CacheOptions::new(tools.cache_dir.join("catalog"), …)` with
  the version of Náves, never a path of dayzmake and never the project. The core keys them on the PBO stamps.
- The game is read with `without_mod_folders()` (files and shapes): Workshop mods inside an install or a server folder
  must not count as vanilla. This needs 0.7.1 (bzed/dayzmake#166).
- What the core lacks, or does too slowly, becomes an issue in bzed/dayzmake with figures, not a copy in Náves
  (maintainer, 2026-12-24).

## Review Focus

1. **A Workshop mod with 20 000 models and broken PBOs**: expected the catalog lists the readable models, warns for
   the rest, and the GUI stays responsive (catalog built on the worker, not the UI thread). Task 1 test
   `a_broken_pbo_in_a_mod_is_a_warning` and Task 3 test `the_catalog_loads_off_the_ui_thread`.
2. **Two sources with the same model path** (a mod that overrides a vanilla model): expected one catalog entry, from
   the source later in load order, with that mod's chip. Task 1 test `a_mod_model_overrides_the_vanilla_path`.
3. **A project opened on a machine without one of its mods**: expected the project opens, the mod is marked missing
   in Project settings, its placed models show as stand-ins and are a problem; the build fails naming the mod. Task 4
   tests `a_missing_mod_is_reported_not_fatal_on_open`, `a_build_using_a_missing_mod_fails_with_its_name`.
4. **A search query of only stop characters or 10 000 characters**: expected no match / clipped query, no hang. Task 2
   test `odd_queries_do_not_hang`.
5. **A `displayName` that is a `$STR_` key missing from every stringtable**: expected the key itself is not shown as a
   name; the file name stands in. Task 1 test `an_unresolved_string_key_falls_back_to_the_file_name`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/naves-export/src/model_catalog.rs` | the core's catalogue for one project: sources, cache folder, models, categories, search |
| `crates/naves-export/src/model_catalog/categories.rs` | folder → category table |
| `crates/naves-export/src/game_files.rs` | `GameFiles`: path lookup over game and mods, batched reads (reused by phases 4 and 7) |
| `crates/naves-core/src/project.rs` | `[[mods]]` |
| `crates/naves/src/gui/levels/objects.rs`, `gui/palette.rs`, `gui/palette_list.rs` | browser rows, categories, chips |
| `crates/naves/src/gui/levels/project.rs` | mods list in Project settings |
| `crates/naves/src/mcp/objects.rs` | `catalog_search` over the general catalog |
| `crates/naves-export/src/config.rs`, `build.rs` | `requiredAddons` and the mods list in the build output |

---

### Task 1: The general catalog

**Files:** Create `crates/naves-export/src/model_catalog.rs`, `model_catalog/categories.rs`, `game_files.rs`; Modify
`Cargo.toml` of `naves-formats`, `naves-export` and `naves` (`dayzmake-core` 0.6.3 → 0.7.1 with `cargo add`; feature
`index` on `naves-export`), `Cargo.lock`; Test `crates/naves-export/tests/model_catalog.rs`

**Interfaces:**
- Consumes: the example in the module documentation of `dayzmake_core::index::catalogue` is the whole recipe:
  `pbo_files_with`, `files`, `cached` + `ShapeIndex::build`, `cached` + `build_source`, `merge_sources`,
  `stringtable::read_source`, `FileLookup::new`, `Catalogue::new`. Each mod adds its files, shapes, config and
  stringtables after those of the game, in load order. The core decides which source wins; do not write an own rule.
- Produces:
  ```rust
  pub struct ModelInfo { pub path: String /* lowercase, `\` */, pub source: ModelSource,
      pub category: Category, pub bounds: Bounds /* dayzmake_core::measure, model space */,
      pub classes: Vec<String>, pub display_name: Option<String>, pub description: Option<String> }
  pub enum ModelSource { Game, Mod { workshop_id: Option<u64>, name: String } }
  pub enum Category { Roads, Buildings, Plants, Props, Military, Water, Rail, Mod(String) }
  pub struct ModelCatalog { /* Catalogue, ConfigLayer, GameFiles, models sorted by path, warnings */ }
  impl ModelCatalog {
      pub fn open(game: &Path, mods: &[ResolvedMod], language: &str, cache_dir: &Path)
          -> Result<ModelCatalog, CatalogReadError>;
      pub fn models(&self) -> &[ModelInfo];
      pub fn model(&self, path: &str) -> Option<&ModelInfo>;
      pub fn warnings(&self) -> &[String];
  }
  ```
  The core has one entry per class, or per model that no placeable class uses. The map places models, so `ModelInfo`
  groups the entries by `catalogue::model_key`: all their classes, the placeable ones first, and the first in-game name
  and description that are not empty.
- `pub fn map_entry(&self, path: &str) -> Option<CatalogueEntry>`: the entry that a world-file object of this model has.
  The game gives such an object the class `Land_<file name>` when that class exists and the model has a `class`
  property (see `measure::reversed_point`); then it is the entry of that class, else `Catalogue::model(path)`, the file
  itself. `bounds` is its `whole.measurement.visual`, and phase 4 draws the same entry. Do not take the box of any other
  class: with `reversed` (3117 entries of the game, no `Land_` class) its x and z have the other sign, and its start
  state can hide other parts.
- Left out: a model that is not found, and a model without a visual box (about 50 helper models that only hold a fire
  geometry or a roadway).
- An unresolved key stays in `display_name` as `$STR_…` (39 entries of the game). It becomes `None`, so the file name
  stands in.
- Cache keys: `shapes-<source>` and `config-<source>`, where `<source>` is `vanilla`, the Workshop id or a hash of the
  folder name; a mod name never becomes a file name. `Catalogue::new` is not cached (0.2 s).
- `GameFiles` holds the `FileLookup` and the root of each source; phases 4 and 7 reuse it for textures and materials:
  ```rust
  impl GameFiles {
      pub fn get(&self, path: &str) -> Option<&FileEntry>;          // case and `/`/`\` insensitive
      pub fn read_many(&self, paths: &[&str]) -> Vec<(String, Result<Vec<u8>, GameFilesError>)>;
  }
  ```
  `read_many` groups the found entries by source and calls `index::files::read_entries` once per source (it takes one
  root per call), with `ReadEntriesOptions::default()`; the result keeps the input order; a path no mounted PBO holds
  is an error of that path only.

- [ ] **Step 1: failing tests**: `models_of_game_and_mod_are_listed_with_their_source`,
  `the_classes_of_a_model_are_grouped`, `categories_follow_the_folder_table`, `a_mod_model_overrides_the_vanilla_path`,
  `a_broken_pbo_in_a_mod_is_a_warning`, `the_caches_are_in_the_given_folder`, `a_mod_name_with_a_separator_is_no_path`,
  `the_land_class_gives_the_box`, `another_reversed_class_does_not_turn_the_box`, `a_model_without_a_visual_mesh_is_left_out`,
  `an_unresolved_string_key_falls_back_to_the_file_name`, `workshop_items_inside_the_game_folder_are_not_vanilla`,
  `game_files_lookup_ignores_case_and_separators`, `game_files_read_many_keeps_the_input_order`,
  `game_files_a_missing_path_is_an_error_of_that_path_only`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make deny`.
- [ ] **Step 5:** Commit `feat: a catalog of every model of the game and the chosen mods` (crate review in the message).

### Task 2: Search

**Files:** Modify `crates/naves-export/src/model_catalog.rs`; Test `crates/naves-export/tests/model_catalog.rs`

**Interfaces:**
- Produces: `impl ModelCatalog { pub fn search(&self, query: &str, limit: usize) -> Vec<&ModelInfo> }`: splits the query
  into words, calls `index::find::find` with `all` (also the classes with a `scope` of 0: design 5.1 searches every class
  of a model) and no limit of hits, and maps the hits to their models. A hit whose model is not in the catalog is left
  out. The first hit of a model gives its place, so the core's order stays; `limit` counts models. A query is cut to 256
  characters. An empty query is no search: the GUI then shows the list.
- The GUI's `palette::search_rank` stays for the small items of a level; model items use `ModelCatalog::search`.
- `find` also takes a regular expression and size limits. They are not part of this plan.

- [ ] **Step 1: failing tests**: `words_match_in_any_order_and_all_must_match`, `class_name_ranks_before_display_name`,
  `a_model_with_many_classes_is_found_once`, `a_class_that_is_not_placeable_finds_its_model`, `the_limit_counts_models`, `odd_queries_do_not_hang`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: search models by class, name, description and path`.

### Task 3: The browser on the general catalog

**Files:** Modify `crates/naves/src/gui/levels/objects.rs` (items from `ModelCatalog`), `gui/palette.rs` (category chips:
Roads, Buildings, Plants, Props, Military, one per chosen mod, All; mod chip on rows), `gui/palette_list.rs` (rows:
in-game name, class in `ink-quiet`, size; file name when no name), `gui/worker.rs` (load the catalog on the worker);
Test `crates/naves/src/gui/tests/` (egui_kittest)

- [ ] **Step 0:** Invoke `/frontend-design:frontend-design` for the chips, rows and mod chip.
- [ ] **Step 1: failing tests**: `model_rows_show_name_class_and_size`, `a_mod_model_carries_its_chip`,
  `category_chips_filter_the_list`, `typing_searches_the_general_catalog`, `the_catalog_loads_off_the_ui_thread`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: the model browser lists every model, by category, with search`.

### Task 4: Mods in the project

**Files:** Modify `crates/naves-core/src/project.rs` (`mods: Vec<ModRef>`), `crates/naves/src/gui/levels/project.rs`
(list, add from Workshop mods found via `index::mods::installed_mods` + `index::steam`, add folder, remove), user
settings (`mods_path`), `crates/naves-export/src/model_catalog.rs` (`resolve_mods(&[ModRef]) -> (Vec<ResolvedMod>,
Vec<MissingMod>)`); manual (project files, GUI pages), CHANGELOG; Test `crates/naves-core/tests/project.rs`,
`crates/naves-export/tests/model_catalog.rs`, GUI tests

**Interfaces:**
- Produces: `pub struct ModRef { pub workshop_id: Option<u64>, pub name: String, pub folder: Option<String> }`
  (`[[mods]]` in `naves.toml`, `#[serde(default)]`, folder names validated: no separators, no `..`).

- [ ] **Step 1: failing tests**: `mods_round_trip_and_default_empty`, `a_folder_with_a_separator_is_rejected`,
  `workshop_mods_are_found_by_id`, `a_missing_mod_is_reported_not_fatal_on_open`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: a project chooses the mods its models may come from`.

### Task 5: The build declares its mods; agents search the catalog

**Files:** Modify `crates/naves-export/src/config.rs` (`requiredAddons` += the `CfgPatches` that provide each used
model's PBO, from `index::config::ConfigPart::patches`, sorted, load order), `crates/naves-export/src/build.rs`
(`build/mods.json`: Workshop ids and names players need; unused chosen mods as notes; a used missing mod →
`BuildError::MissingMod { name, workshop_id }`), `crates/naves/src/mcp/objects.rs` (`catalog_search` over the general
catalog, same ranking, returns category, classes, name, description, mod), `tools/ingame-check/` (load the project's
mods into server and client); manual, CHANGELOG; Test `crates/naves-export/tests/build.rs`, `crates/naves/tests/mcp.rs`

- [ ] **Step 1: failing tests**: `required_addons_include_the_used_mods_patches`, `the_build_lists_the_mods_players_need`,
  `an_unused_chosen_mod_is_a_note`, `a_build_using_a_missing_mod_fails_with_its_name`,
  `catalog_search_finds_by_display_name`, `the_default_build_without_mods_is_unchanged`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: the build declares the mods it uses; catalog_search covers every model`.
