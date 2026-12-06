<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 3D Phase 1b: Model Search and Mods Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A general catalog of every model of the game and the project's chosen mods, searchable by class name,
in-game name, description, file name and path, shown in the model browser with categories and mod chips; a per-project
mods list that the build declares in `requiredAddons` and the build output.

**Architecture:** `naves-export::model_catalog` builds the general catalog from `dayzmake-core`'s `index` feature
(0.6.4: `index::models`, `index::files`, `index::config`, `index::stringtable`, `index::mods`, `index::steam`,
`index::cache`) and `odol` listings (bounding boxes, read with `index::files::read_entries`: one header read per PBO), cached per user keyed on the PBO stamps. The GUI's palette items for models come from
it; `catalog_search` (MCP) searches the same fields with the same ranking. The project gains `[[mods]]`; the build
collects the mods its placed and generated models come from.

**Tech Stack:** Rust 1.99; `dayzmake-core` 0.6.4 (bumped from 0.6.3 in all three crates in Task 1) with feature `index`
(new for Náves); `naves-core` (`project`),
`naves-export` (`config`, `build`, `generate`), `naves` (GUI `palette`, `palette_list`, `levels`, MCP `objects`).

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` sections 5.0 (items 5–7), 5.1, 5.4 ("The general
catalog"), 5.11, 7 (phase 1b). Phase 1a (`2026-12-02-naves-3d-phase1a-browser-and-mouse.md`) is merged; this plan
extends its browser.

## Global Constraints

- AGENTS.md in full; UI work starts with `/frontend-design:frontend-design`; chrome dark and colourblind-safe.
- Enabling `index` on `dayzmake-core` is a dependency change: review (it pulls `csv`; check RustSec, licence) in the
  commit message, `make deny`.
- No game data in tests: synthetic installs built with `naves_export::testing` PBO helpers and the ODOL test builder;
  real installs only in `#[ignore = "needs DayZ"]` tests.
- Search: case ignored; words in any order, all must match; rank class or file name (0), in-game name (1),
  description (2), path (3) (design call 15). Stringtables resolve `$STR_…` in English unless the user setting
  `language` says otherwise.
- Categories from the model's folder via a mapping table in Náves (design call 14); unknown folders → Props.
- Mods: stored by Workshop id and name (folder-only mods by folder name, found under a per-user mods path setting);
  never an absolute path in the project file. A missing chosen mod that the map uses fails the build with a message
  naming the mod and where to get it (design call 16); an unused chosen mod is a note.
- Catalog cache in the per-user cache dir, never in the project; keyed on PBO stamps and the tool version.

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
   name; the file name stands in. Task 2 test `an_unresolved_string_key_falls_back_to_the_file_name`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/naves-export/src/model_catalog.rs` | general catalog: models, classes, names, categories, bbox, mod; cache |
| `crates/naves-export/src/model_catalog/categories.rs` | folder → category table |
| `crates/naves-export/src/game_files.rs` | `GameFiles`: path lookup over game and mods, batched reads (reused by phases 4 and 7) |
| `crates/naves-core/src/model_search.rs` | the search and ranking over catalog entries (no I/O) |
| `crates/naves-core/src/project.rs` | `[[mods]]` |
| `crates/naves/src/gui/levels/objects.rs`, `gui/palette.rs`, `gui/palette_list.rs` | browser rows, categories, chips |
| `crates/naves/src/gui/levels/project.rs` | mods list in Project settings |
| `crates/naves/src/mcp/objects.rs` | `catalog_search` over the general catalog |
| `crates/naves-export/src/config.rs`, `build.rs` | `requiredAddons` and the mods list in the build output |

---

### Task 1: The general catalog

**Files:** Create `crates/naves-export/src/model_catalog.rs`, `model_catalog/categories.rs`, `game_files.rs`; Modify
`Cargo.toml` of `naves-formats`, `naves-export` and `naves` (`dayzmake-core` 0.6.3 → 0.6.4 with `cargo add`; feature
`index` on `naves-export`), `Cargo.lock`; Test `crates/naves-export/tests/model_catalog.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct ModelInfo { pub path: String /* lowercase, `\` */, pub source: ModelSource, pub pbo: String,
      pub category: Category, pub bbox_min: [f32; 3], pub bbox_max: [f32; 3], pub classes: Vec<String>,
      pub display_name: Option<String>, pub description: Option<String> }
  pub enum ModelSource { Game, Mod { workshop_id: Option<u64>, name: String } }
  pub enum Category { Roads, Buildings, Plants, Props, Military, Water, Rail, Mod(String) }
  pub struct ModelCatalog { pub models: Vec<ModelInfo> /* sorted by path */, pub warnings: Vec<String> }
  pub fn model_catalog(game: &Path, mods: &[ResolvedMod], language: &str, cache_dir: &Path)
      -> Result<ModelCatalog, CatalogReadError>;
  ```
  Classes: every config class (game + mods, merged in load order with `index::config::merge_sources`) whose `model`
  property names the `.p3d` (compare lowercase, with and without extension); names via `index::stringtable::resolve`.
  Which source a model path comes from is decided by `index::files::FileLookup::new([game, mods in load order])`
  built from the unfiltered `index::files::FileIndex` of each source (cached with `index::cache::cached`, one cache
  key per source); do not write an own override rule. The lookup and the root of each source live in
  `naves-export::game_files`, which phases 4 and 7 reuse for textures and materials:
  ```rust
  pub struct GameFiles { /* FileLookup + BTreeMap<source name, root> */ }
  impl GameFiles {
      pub fn open(game: &Path, mods: &[ResolvedMod], cache_dir: &Path) -> Result<GameFiles, GameFilesError>;
      pub fn get(&self, path: &str) -> Option<&FileEntry>;          // case and `/`/`\` insensitive
      pub fn read_many(&self, paths: &[&str]) -> Vec<(String, Result<Vec<u8>, GameFilesError>)>;
  }
  ```
  `read_many` groups the found entries by source and calls `index::files::read_entries` once per source (it takes
  one root per call), with `ReadEntriesOptions::default()`; the result keeps the input order; a path no mounted PBO
  holds is an error of that path only. The bounding boxes of the catalog are read with `read_many`.

- [ ] **Step 1: failing tests**: `models_of_game_and_mod_are_listed_with_their_source`, `classes_names_and_descriptions_attach`,
  `categories_follow_the_folder_table`, `a_mod_model_overrides_the_vanilla_path`, `a_broken_pbo_in_a_mod_is_a_warning`,
  `the_catalog_is_cached_and_invalidated_by_stamps`, `game_files_lookup_ignores_case_and_separators`,
  `game_files_read_many_keeps_the_input_order`, `game_files_a_missing_path_is_an_error_of_that_path_only`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make deny`.
- [ ] **Step 5:** Commit `feat: a catalog of every model of the game and the chosen mods` (crate review in the message).

### Task 2: Search

**Files:** Create `crates/naves-core/src/model_search.rs`; Test `crates/naves-core/tests/model_search.rs`

**Interfaces:**
- Produces: `pub struct SearchEntry<'a> { pub path: &'a str, pub file: &'a str, pub classes: &'a [String],
  pub name: Option<&'a str>, pub description: Option<&'a str> }`,
  `pub fn rank(entry: &SearchEntry<'_>, query: &str) -> Option<u8>` (0–3 as Global Constraints, `None` = no match),
  `pub fn search<'a>(entries: impl Iterator<Item = SearchEntry<'a>>, query: &str, limit: usize) -> Vec<(u8, &'a str)>`
  (stable: rank, then path). The GUI's `palette::search_rank` delegates to it for model items.

- [ ] **Step 1: failing tests**: `words_match_in_any_order_and_all_must_match`, `class_name_ranks_before_display_name`,
  `case_is_ignored`, `odd_queries_do_not_hang`, `an_unresolved_string_key_falls_back_to_the_file_name`.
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
