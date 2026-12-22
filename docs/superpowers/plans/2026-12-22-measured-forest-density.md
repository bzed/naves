<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Measured Forest Density Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The forest and the dwarf-pine belt are as dense as satellite data says, place by place, anywhere in the world.

**Architecture:** `naves treecover fetch` (`naves-export`) turns two online sources into plain tree cover GeoTIFFs in the
project; every quirk of a source ends there. `naves-core` reads them (`treecover`), smooths them on the forest grid
(`vegetation::measured`) and gives the fills a closeness, a share and a belt cover per place. Without files nothing changes.

**Tech Stack:** Rust 1.99, `naves-core`, `naves-export`, `naves`; `ureq`, `geotiff-reader`, `tiff` (new feature `lzw`).

**Spec:** `docs/superpowers/specs/2026-12-22-measured-forest-density-design.md`. "9.x" is a section of
`docs/superpowers/specs/2026-11-28-ground-and-vegetation-design.md`.

## Global Constraints

- **Not started yet; later work** (maintainer, 2026-12-22): the two large plans that depend on each other, vegetation
  (`veg-climate-density`) and railways (`railways`), are finished and merged first. Then start from the `main` of that day.
  Names below are those of `veg-climate-density` at a0ee2508; look them up again, they may have moved.
- `AGENTS.md` in full; test first; `make fastcheck` before every commit, its own return code checked (no pipe); never
  `make check`; never a bare `git stash`.
- Every build or test command: `systemd-run --user --scope -q -p MemoryMax=24G -p CPUQuota=400% nice -n 19 ionice -c3
  env CARGO_BUILD_JOBS=4 <cmd>`.
- `VEGETATION_ENABLED` stays `false`. A build never goes online. No network in tests.
- Without a tree cover file the plants are byte for byte those of before.
- Same input, same output, whichever tiles are asked for. New noise uses new lattices: 36 (clumps), 37 (belt); 0, 1, 3 to 9 and
  30 to 35 are taken.
- Distances written "real" are real metres; map metres = real × `scale.horizontal`, real height = height ÷ `scale.height`.
- Tree cover file: one 8-bit band, EPSG:4326, 0 to 100 percent, above 100 no measurement; Náves writes 255.
- The manual and `CHANGELOG.md` change in the commit that changes behaviour. GUI work starts with the
  `frontend-design:frontend-design` skill.

## Review Focus

1. The area is moved after a fetch: the old file no longer covers the map; it is fetched again, not silently random (Task 3).
2. A server that answers an error page or JSON with status 200: an error naming the source, no file, `naves.toml` unchanged
   (Tasks 3 and 4).
3. A map that is flat, all forest, or all water: no tree limit, no moved bands, no panic (Task 7).
4. A narrow wood (12 to 24 m real) or a tree row the data does not see (0 %): it keeps trees by the 10 % floor (Task 6).
5. `density = 0`, `density = 2` and a project's own `[[fill]] id = "forest"` together with tree cover files (Task 6).

## Files

| File | Responsibility |
|---|---|
| `crates/naves-core/src/byte_raster.rs` (new) | the window of an 8-bit EPSG:4326 GeoTIFF, moved out of `landcover.rs` |
| `crates/naves-core/src/treecover.rs` (new) | the tree cover files of a project, asked by position |
| `crates/naves-core/src/vegetation/measured.rs` (new) | smoothed cover per cell, tree limit, assumed belt, cover to spacing |
| `crates/naves-core/src/vegetation/{bands,fills}.rs`, `fill/crowns.rs` | use them |
| `crates/naves-export/src/treecover_fetch.rs` (new) | the command's work: files, order, `naves.toml` |
| `crates/naves-export/src/treecover_fetch/{hansen,eu}.rs` (new) | one source each |
| `crates/naves-export/src/{geotiff_write,fetch_missing,vegetation_stage,build}.rs`, `crates/naves/src/cli.rs`, GUI | wiring |

---

### Task 1: The EU licence (gate for Task 4 only)

**Files:** modify the spec (section 3, "Licences") and `docs/research/2026-11-06-imagery-sources.md` (new section "Tree cover").

- [ ] **Step 1:** Read the product page of Tree Cover Density 2018 on `land.copernicus.eu` and the catalogue record
  <https://sdi.eea.europa.eu/catalogue/srv/api/records/486f77da-d605-423e-93a9-680760ab6791>. Note, quoted with the date: licence or
  access conditions, whether commercial use and changed copies are allowed, the credit wording, the DOI, and what the values 0, 254
  and 255 mean.
- [ ] **Step 2:** Show the maintainer the quotes and get a yes or no. If the pages are still down, go on with Tasks 2, 3 and 5 to 9 and
  come back. On a no, drop Task 4: `--source` then has the one value `hansen`.
- [ ] **Step 3:** Commit `docs: licence of the EU tree cover density`.

### Task 2: Tree cover files in the project

**Files:** create `byte_raster.rs`, `treecover.rs`; modify `landcover.rs`, `project.rs`, `lib.rs` in `crates/naves-core/src`; tests
`crates/naves-core/tests/treecover.rs` (new), `tests/project.rs`; manual `project-file.md`.

**Interfaces, produces:**

```rust
// project.rs; in Sources: #[serde(default, skip_serializing_if = "Vec::is_empty")] pub tree_cover: Vec<TreeCoverFile>
pub struct TreeCoverFile {
    pub path: PathBuf, pub attribution: String, pub licence: String,
    #[serde(default)] pub non_commercial: bool,
    /// The data also counts growth under 5 m: where it measures, no belt is assumed.
    #[serde(default)] pub low_growth: bool,
}
// treecover.rs
pub struct Measurement { pub percent: u8, pub file: usize }
impl TreeCover {
    pub fn open(project_dir: &Path, files: &[TreeCoverFile], window: GeoWindow) -> Result<TreeCover, TreeCoverError>;
    /// The first file with a measurement at the place.
    pub fn at(&self, lat: f64, lon: f64) -> Option<Measurement>;
    /// The largest measurement of all files at the place.
    pub fn highest_at(&self, lat: f64, lon: f64) -> Option<u8>;
    /// The same from the files with `low_growth` only / from the others only.
    pub fn low_growth_at(&self, lat: f64, lon: f64) -> Option<u8>;
    pub fn tall_only_at(&self, lat: f64, lon: f64) -> Option<u8>;
    #[cfg(any(test, feature = "test-util"))]
    pub fn from_fns(files: Vec<(bool, Box<dyn Fn(f64, f64) -> u8>)>, window: GeoWindow, pixel_deg: f64) -> TreeCover;
}
```

- `ImageryFile::validate` and the new type share one check (path inside the project, credit and licence rules, "NC").
- `byte_raster` keeps the limits and messages of `landcover.rs`; `LandCover`'s public API and its fuzz target do not change.
- `with_value` (project.rs) also adds an empty `tree_cover` list to the document, like `imagery`.

- [ ] **Step 1: failing tests.** `tests/treecover.rs`: `zero_is_a_measurement` (0 → `Some(0)`, 101 and 255 → `None`);
  `the_first_file_with_a_measurement_wins` (file 0: 255 west, 40 east; file 1: 70 → west `{70, 1}`, east `{40, 0}`; `highest_at` east 70);
  `low_growth_is_asked_apart`; `outside_every_file_is_none`; `a_damaged_file_is_named` (truncated file: the error text contains its path).
  `tests/project.rs`: `tree_cover_files_round_trip`; `a_tree_cover_path_outside_the_project_is_refused` (`../x.tif`);
  `an_nc_licence_needs_non_commercial_for_tree_cover`; `a_project_without_tree_cover_saves_as_before` (no `tree_cover` in the text).
- [ ] **Step 2:** `cargo test -p naves-core --test treecover --test project`: they fail to compile.
- [ ] **Step 3:** Implement. **Step 4:** the same command and `--test landcover --test fuzz_seeds` pass.
- [ ] **Step 5:** Commit `feat: a project can list tree cover files`.

### Task 3: `naves treecover fetch` from Hansen

**Files:** create `crates/naves-export/src/treecover_fetch.rs`, `treecover_fetch/hansen.rs`, `crates/naves-export/tests/treecover_fetch.rs`,
`fuzz/fuzz_targets/hansen_tile.rs` with seeds; modify `geotiff_write.rs`, `lib.rs`, `crates/naves-export/Cargo.toml` (`tiff` + `lzw`),
`crates/naves/src/cli.rs`, `crates/naves/tests/cli.rs`; manual `cli.md`, `credits.md`, `vegetation.md`; `CHANGELOG.md`.

**Interfaces, produces:**

```rust
// geotiff_write.rs: one band, 8 bit, EPSG:4326, DEFLATE, NoData 255, atomic
pub struct CoverMosaic { pub width: u32, pub height: u32, pub data: Vec<u8> }
pub fn write_cover(path: &Path, cover: &CoverMosaic, bounds: GeoWindow) -> Result<(), FetchError>;
// treecover_fetch.rs
pub const TREECOVER_DIR: &str = "treecover";
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Source { Eu, Hansen }
pub struct Endpoints<'a> { pub eu: &'a str, pub hansen: &'a str }   // Default: the real ones
pub struct TreeCoverRequest { pub source: Option<Source>, pub refresh: bool }  // None: both
pub fn fetch_treecover(project_dir: &Path, project: &Project, endpoints: &Endpoints<'_>, request: &TreeCoverRequest,
    progress: &dyn Fn(&str)) -> Result<Vec<PathBuf>, FetchError>;
/// Every 0 with no value of 1 to 100 within `reach_m` becomes 255. `pixel_m` is (east, north).
pub(crate) fn unmeasure_far_zeros(cover: &mut CoverMosaic, pixel_m: (f64, f64), reach_m: f64);
// hansen.rs
pub const HANSEN_BASE: &str = "https://storage.googleapis.com/earthenginepartners-hansen/GFC-2025-v1.13";
pub fn hansen_tiles(window: &GeoWindow) -> Vec<String>;  // named by the north-west corner: 50N_010E
pub fn hansen_url(base: &str, layer: &str, tile: &str) -> String;  // {base}/Hansen_GFC-2025-v1.13_{layer}_{tile}.tif
```

**What the signatures do not say:**

- Tiles are 10° × 10°, 40000 × 40000 pixels of 0.00025°, LZW, one row per strip, strips in order. A `Read + Seek` adapter over HTTP
  range requests (blocks of 4 MiB, the last few kept) feeds the `tiff` decoder, which reads only the rows of the window. The decoder's
  limits are set; a tile of another size, sample type or band count is refused. All range answers of a fetch: at most 1 GiB.
- A request with a range must be answered 206 with the asked `Content-Range`; a 200 is the error "does not answer range requests".
  404 for a tile is "no measurement" for its part.
- `treecover2000` above 100 and every pixel with `lossyear` > 0 become 255. Then `unmeasure_far_zeros` with 1000 m. The window is
  `fetch_window(project)` plus 1000 m real on each side, on the source's own pixel grid.
- The file is `treecover/hansen_gfc_v1.13.tif` with `licence = "CC BY 4.0"`, `low_growth = false` and the credit
  `Hansen/UMD/Google/USGS/NASA, Global Forest Change v1.13, https://glad.earthengine.app/view/global-forest-change; changed by Náves`
  (check the wording against the credit on the source's download page).
- A file that exists and whose bounds contain `fetch_window(project)` is kept unless `refresh`. Nothing measured in the whole
  window: no file, a progress line says so. `naves.toml` is saved once, at the end, and only if the list changed; an entry with the same
  path is replaced where it stands.
- CLI: `naves treecover fetch [DIR] [--source <eu|hansen>] [--refresh]`. Until Task 4 `--source` offers `hansen` only, and it is the default.
- The commit message holds the review of `weezl` (the LZW crate that the feature adds): advisories, unsafe, maintenance, licence.

- [ ] **Step 1: failing tests**, against a server on this machine that serves small synthetic tiles with ranges (the size check takes
  the expected side from a test-only setting, so a tile can have 400 × 400 pixels of 0.025°):
  `the_example_needs_one_hansen_tile` (`50N_010E`); `tiles_across_the_equator_and_meridian` (window −1..1, −1..1:
  `00N_000E`, `00N_010W`, `10N_000E`, `10N_010W`); `only_the_rows_of_the_window_are_asked` (bytes served < a tenth of the tile);
  `a_window_over_two_tiles_has_no_seam`; `lost_forest_is_no_measurement`; `a_zero_far_from_trees_is_no_measurement` (900 m stays 0, 1200 m
  becomes 255); `a_missing_tile_is_no_measurement`; `a_server_without_ranges_is_an_error`; `an_error_page_is_an_error_and_changes_nothing`
  (200 with HTML: the error names Hansen, `naves.toml` has the same bytes, no file); `a_second_fetch_asks_nothing`;
  `refresh_fetches_again`; `a_moved_area_is_fetched_again`; `the_file_reads_back_through_tree_cover`. In `crates/naves/tests/cli.rs`:
  `treecover_fetch_help_names_the_source_option`.
- [ ] **Step 2:** `cargo test -p naves-export --test treecover_fetch`: fails to compile.
- [ ] **Step 3:** Implement. **Step 4:** the tests pass; `make deny` passes; the fuzz seeds run in `cargo test`.
- [ ] **Step 5:** By hand, once: fetch for a copy of `examples/berchtesgaden` in a `mktemp -d` folder. The download is under 20 MB, and
  `gdalinfo -stats` of the file shows a mean near 53 over 12.88..13.05 E, 47.52..47.64 N (measured before the loss was taken out).
- [ ] **Step 6:** Commit `feat: naves treecover fetch gets the world's tree cover`.

### Task 4: The EU source (only after a yes in Task 1)

**Files:** create `treecover_fetch/eu.rs`; modify `treecover_fetch.rs`, `cli.rs`; test `tests/treecover_fetch.rs`; manual `cli.md`, `credits.md`,
`vegetation.md`, `troubleshooting.md`; `CHANGELOG.md`.

**Interfaces, produces:** `pub const EU_BASE: &str =
"https://image.discomap.eea.europa.eu/arcgis/rest/services/GioLandPublic/HRL_TreeCoverDensity_2018/ImageServer";` and
`Source::Eu` working in `fetch_treecover`. Consumes `CoverMosaic`, `write_cover`, `unmeasure_far_zeros` of Task 3.

- Request: `{base}/exportImage?bbox=W,S,E,N&bboxSR=4326&imageSR=4326&size=COLS,ROWS&format=tiff&pixelType=U8&interpolation=RSP_NearestNeighbor&f=image`.
  Pixels of 10 m real both ways, pieces of at most 4000 × 4000 pixels on one common grid. The answer must be a TIFF of exactly the asked size
  with one 8-bit band; the service also answers errors as JSON with status 200.
- Window: `fetch_window` plus 1000 m real. Asked only if it touches 27.0..72.4 N, −32.0..46.3 E.
- Values above 100 become 255, then `unmeasure_far_zeros` with 1000 m. Nothing from 1 to 100 left: no file.
- File `treecover/eu_tcd_2018.tif`, `low_growth = true`, credit and licence as settled in Task 1, listed **before** Hansen.
- Default is now both, EU first. A source that fails ends the command with its name and the hint
  `--source hansen` (or `eu`); files already whole stay, `naves.toml` is not changed.

- [ ] **Step 1: failing tests:** `the_eu_map_is_listed_before_hansen`; `pieces_join_without_a_seam` (window of 4100 pixels: two requests, a
  gradient continues); `a_json_error_with_status_200_is_an_error`; `an_answer_of_another_size_is_an_error`;
  `outside_europe_the_eu_is_not_asked` (Colorado: no request, Hansen only); `an_eu_answer_of_zeros_lists_only_hansen`;
  `a_failing_eu_names_the_way_around_it` (text contains `--source hansen`; `naves.toml` unchanged); `source_eu_asks_only_the_eu`.
- [ ] **Step 2:** They fail. **Step 3:** Implement. **Step 4:** They pass.
- [ ] **Step 5:** By hand, once: the example again. Both files are listed, EU first.
- [ ] **Step 6:** Commit `feat: naves treecover fetch uses the EU tree cover density in Europe`.

### Task 5: Get missing data

**Files:** modify `crates/naves-export/src/fetch_missing.rs`, `crates/naves/src/gui/mod.rs`, `gui/levels/ground.rs`, `crates/naves/src/mcp/guide.md`; tests
`crates/naves-export/tests/fetch_missing.rs`, `crates/naves/src/gui/tests/mod.rs`; manual `gui.md`, `getting-started.md`; `CHANGELOG.md`.

**Interfaces:** consumes `fetch_treecover`. Produces `Kind::TreeCover` after `Kind::LandCover` in `Kind::ALL` (now `[Kind; 5]`): name `tree cover`, field
`sources.tree_cover`, command `naves treecover fetch`; `fetch_missing::Endpoints` gets `tree_cover: treecover_fetch::Endpoints<'a>`.

- The kind is missing also when files are listed and on disk but none covers `fetch_window(project)`.
- The source lists of the GUI show a group "Tree cover" after "Land cover", with "None." when empty.

- [ ] **Step 1: failing tests:** `tree_cover_is_fetched_after_the_land_cover`; `a_failed_tree_cover_does_not_stop_the_rest`;
  `a_tree_cover_file_for_another_area_counts_as_missing`; in the GUI `the_sources_list_the_tree_cover_files`.
- [ ] **Step 2:** They fail. **Step 3:** Implement. **Step 4:** They pass, with the updated snapshots looked at.
- [ ] **Step 5:** Commit `feat: missing tree cover is fetched with the other inputs`.

### Task 6: The forest follows the measured cover

**Files:** create `crates/naves-core/src/vegetation/measured.rs`, `crates/naves-core/tests/vegetation_measured.rs`; modify `vegetation.rs`, `vegetation/fills.rs`,
`fill/crowns.rs`, every `StandSpacing { .. }` and `VegetationInput { .. }` literal; move `Veg`, `plain`, `test_crowns` and what they need from
`tests/vegetation.rs` to `tests/common/veg.rs`.

**Interfaces, produces:**

```rust
// measured.rs
pub struct MeasuredCover { /* one byte per forest-grid cell, 255 = none */ }
impl MeasuredCover {
    pub fn new(project: &Project, cover: &TreeCover, forest: &Forest) -> Result<MeasuredCover, SurfaceError>;
    /// The smoothed cover of the forest at the place, 0 to 1; None: random as in 9.9.
    pub fn forest_cover(&self, at: (f64, f64)) -> Option<f64>;
    /// The share of the forest cells that are measured, and the share per file of the project's list.
    pub fn measured_share(&self) -> f64;
    pub fn share_by_file(&self) -> &[f64];
}
pub struct CoverSpacing { pub closeness: f64, pub share: f64 }
pub fn spacing_for_cover(cover: f64) -> CoverSpacing;
// VegetationInput: pub measured: Option<&'a MeasuredCover>
// StandSpacing: pub measured: bool  (the place's slope halving is skipped)
```

- **Smoothing:** the mean of `TreeCover::at` over the forest cells whose centres lie within 25 m real; `None` when fewer than half of
  those cells have a measurement. (On coarse grids the cell itself is always in the disc.)
- **`spacing_for_cover`:** `closeness = clamp(sqrt(C / cover), 0.65, 0.85)`, `share = min(1, cover / (C / 0.85²))`, `C` = 0.45 to start.
- **In `fills.rs`**, only for the crowned default `forest` and only where `forest_cover` is `Some`:
  - first the floor: at least 0.10, unless the site is less than the profile's `thin_over_m` below the tree line, or above it;
  - `spacing_at` returns the closeness of the cover, without `density_variation`, climate factor or the dense stand's 0.65; the 0.0 outside the
    forest zone stays;
  - `share_at("forest")` is `ramp × band.density × clumped_factor(share, clump)`, without the tree line's thinning; `clump` is a value noise on
    lattice 36 with a wavelength of 30 m real. Above the last band with trees it stays 0.
- `in_forest_stand` and everything in `choose.rs` stay as they are: the data never changes a species.
- **Calibration:** an `#[ignore = "prints the calibration"]` test prints the planted cover for closeness 0.65, 0.70, 0.75, 0.80, 0.85 with spruce, beech, oak and a
  mixed stand of `test_crowns` on 9 ha real, tree by tree on a 1 m grid. Set `C` to the mean of cover × k² over the four; put the table in the
  doc comment of `C`.

- [ ] **Step 1: failing tests** in `tests/vegetation_measured.rs`, on forests of 9 ha real, away from the edge, seeds 0 to 4:
  - `the_crowns_cover_what_was_measured`: measured 35, 50, 70 % → every hectare's planted cover averaged over the seeds is within 0.10; 90 % → at least 0.65;
  - `a_step_in_the_data_shows_within_50_m`: 80 % west, 40 % east of a line inside one stand → at 50 m real on either side the cover is within 0.10
    of its value; the share of the main species differs by less than 0.05 between the halves;
  - `a_meadow_does_not_thin_the_edge_of_a_wood`: 80 % in the wood, 0 % on the meadow → `forest_cover` in the outermost forest cells is ≥ 0.78;
  - `half_a_map_without_data_is_random_there`: the plants more than 100 m real into the unmeasured half equal those of the same map without data;
  - `no_file_changes_nothing`: `measured: None` equals the recorded digest of `place_fills` from before this task;
  - `a_narrow_wood_that_the_data_misses_keeps_trees`: 18 m real wide, 0 % → at least 1 tree per 100 m of map;
  - `at_the_tree_line_nothing_may_grow`: 0 %, 100 m real below the line → no tree of the `forest` fill;
  - `density_works_on_top_of_the_data`: 0 plants nothing, 2 does not panic and is not sparser than 1;
  - `a_projects_own_forest_fill_ignores_the_data`; `a_steep_measured_slope_is_not_halved` (40°, 70 %: cover as on the flat);
  - `one_tile_alone_equals_the_tile_of_the_map`.
- [ ] **Step 2:** `cargo test -p naves-core --test vegetation_measured`: fails to compile. Record the digest from the unchanged code first.
- [ ] **Step 3:** Implement with `C` = 0.45, run the calibration, set `C`.
- [ ] **Step 4:** The new tests and all old fill and vegetation tests pass. If a hectare misses by more than 0.10, change the clump noise's
  wavelength, not the tolerance.
- [ ] **Step 5:** Commit `feat: the forest is as dense as the tree cover data says`.

### Task 7: The belt, and the tree line from the highest trees

**Files:** modify `vegetation/measured.rs`, `vegetation/bands.rs`, `vegetation/fills.rs`; test `tests/vegetation_measured.rs`, `tests/vegetation_bands.rs`.

**Interfaces, produces:**

```rust
// measured.rs
pub const BELT_AT_LIMIT: f64 = 0.30;
pub const ASSUMED_BELT_REAL_M: f64 = 150.0;
pub const THICKET_FROM: f64 = 0.60;
/// The highest trees of a map without EU data, in real metres; None when there is no real tree line.
pub fn tree_limit_m(project: &Project, cover: &TreeCover, hm: &Heightmap, forest: &Forest) -> Result<Option<f64>, SurfaceError>;
impl MeasuredCover {
    /// Adds the belt: the cover over all ground, and the assumed belt when `limit_m` is set.
    pub fn with_belt(self, project: &Project, cover: &TreeCover, limit_m: Option<f64>) -> Result<MeasuredCover, SurfaceError>;
    /// The cover of the belt at a place of this effective height, 0 to 1; None: the noise of 9.6 and 9.7.
    pub fn belt_cover(&self, project: &Project, at: (f64, f64), effective_m: f64) -> Option<f64>;
}
// bands.rs
/// The bands with the tree line at `line_m` and a belt of ASSUMED_BELT_REAL_M above it.
pub fn with_tree_line(bands: &[Band], line_m: f64) -> Vec<Band>;
```

- **`tree_limit_m`:** on the cells without a `low_growth` measurement, real heights in steps of 50 m that hold at least 5 ha real; a cell has trees at
  `tall_only_at` ≥ 30. The limit is the top of the highest step with trees on at least 10 % of its ground. `None` unless at least two
  such steps lie above it, it is no lower than the profile's tree line − 400 m, the project has no `[[vegetation.band]]`, and
  `low_growth` data covers less than half of the map.
- **`with_tree_line`:** bands with trees that begin at or above `line_m` go; the last one left ends at `line_m`; the belt band ends at
  `line_m + 150`.
- **`belt_cover`:** (a) `low_growth` measurement within 5000 m real of the place (on a coarse grid of 100 m real): the mean of
  `highest_at` over all cells within 25 m real, a cell without a measurement counting 0; (b) otherwise, with a limit: the larger of that mean and
  `0.30 × (1 − (effective_m − limit) / 150)`, clamped to 0..0.30, × (0.5 + noise), noise in 0..1 on lattice 37 with 150 m real, stretched like
  `density_noise`; (c) otherwise `None`.
- **In `fills.rs`:** where `belt_cover` is `Some(c)`: `in_thicket` = the profile has thickets and `c` ≥ 0.60; `in_patch` = `in_dwarf_patch` with `c` in place of
  `patch_cover`. `choose.rs` asks the same `in_patch`. The Kampfzone's single trees and `belt_ground` stay.

- [ ] **Step 1: failing tests:**
  - `the_highest_trees_are_the_tree_line`: a synthetic slope from 1000 to 3200 m, trees up to 1700 m → limit 1700; up to 2600 m → 2600;
  - `no_tree_line_on_flat_ground_hills_or_all_forest`: flat; forest to the top; a hill of 600 m with a meadow above 500 m; all water → `None`;
  - `own_bands_are_kept`; `a_map_mostly_in_the_eu_keeps_its_bands`;
  - `the_bands_end_at_the_new_line`: 1700 → the bands' tops are 800, 1400, 1700, 1850; 2600 → 800, 1400, 1800, 2600, 2750;
  - `the_assumed_belt_fades_out`: planted ground in patches 0 to 25 m real above the line is 0.2 to 0.4 of the ground, from 200 m above it none
    (mean of seeds 0 to 4);
  - `the_belt_follows_the_eu_down`: 0 % and a measurement 2 km away → no plant of `dwarf_pine` but the Kampfzone's; 20 % → patches on 0.15 to 0.25 of the
    ground; 80 % → a thicket;
  - `far_from_any_measurement_the_belt_keeps_its_noise`: the same plants as without data;
  - `hansen_fills_what_the_eu_misses`: EU 0, Hansen 70 % → a thicket;
  - `the_belt_of_one_tile_equals_that_of_the_map`.
- [ ] **Step 2:** They fail. **Step 3:** Implement. **Step 4:** They pass, with all old vegetation tests.
- [ ] **Step 5:** Commit `feat: the dwarf-pine belt follows the data and the highest trees`.

### Task 8: The build uses it

**Files:** modify `crates/naves-export/src/vegetation_stage.rs`, `generate.rs`, `build.rs`, `crates/naves-core/src/vegetation.rs`; tests
`crates/naves-export/tests/vegetation.rs`, `tests/build.rs`; manual `vegetation.md`, `project-file.md`, `credits.md`, `troubleshooting.md`; `CHANGELOG.md`.

**Interfaces:** consumes `TreeCover::open`, `MeasuredCover`, `tree_limit_m`, `with_tree_line`. Produces `VegetationGround::measured: Option<MeasuredCover>`,
`VegetationReport::{density_measured_share: f64, density_by_source: BTreeMap<String, f64>, tree_limit_m: Option<f64>}` and
`Generated::used_tree_cover: Vec<TreeCoverFile>`.

- In `ground_for_vegetation`, after `close_line_gaps`: open the files (none listed: no reading, one `tracing::info` line that the density is random, with the command),
  build the cover, take the limit, change the bands. Floor, fills and checks (`tree_above_tree_line`) all get the changed bands from `VegetationGround`.
- `ATTRIBUTION.txt` gets a block "Tree cover" with credit and licence of each file, in both places it is written, and `mod.cpp` the
  non-commercial note, only when the vegetation stage ran.

- [ ] **Step 1: failing tests:** `a_build_without_tree_cover_is_unchanged` (the existing digest test, with and without the stage);
  `the_report_says_what_was_measured`; `the_credits_name_the_tree_cover`; `with_the_stage_off_the_credits_do_not`;
  `a_missing_tree_cover_file_stops_the_build` (the error names it); `the_floor_uses_the_moved_tree_line`.
- [ ] **Step 2:** They fail. **Step 3:** Implement. **Step 4:** They pass; `make docs` passes.
- [ ] **Step 5:** Commit `feat: builds plant forests by the project's tree cover files`.

### Task 9: On the real map

**Files:** create `docs/research/2026-12-22-measured-density-results.md`; the stage is switched on locally only, never committed.

- [ ] **Step 1:** Build Berchtesgaden (`terrain_size` 2048) from a copy of the example, with and without the files, in a `mktemp -d` folder under
  `/var/tmp`. Note plants, planting time and peak memory. Planting plus reading takes at most 10 % longer than without.
- [ ] **Step 2:** Compare per hectare the planted crown cover with the smoothed data, by 200 m of real height. Between 400 and 1800 m the median difference is
  within 0.10 for measured cover up to 75 %. Note what the belt covers.
- [ ] **Step 3:** The same numbers without a game for one map with Hansen only (Rocky Mountains, 39.6 N, 105.85 W, 16 km): the tree limit found (real tree line about
  3400 to 3500 m), the bands and the belt.
- [ ] **Step 4:** In the game with `tools/ingame-check` (its README and the notes in `AGENTS.md`; first check that no game of the maintainer runs, stop only
  own processes): a loose wood, a closed wood, the tree line, a site at 1400 to 1800 m with dense growth, each beside the aerial photo; frame rates at sites 4 to 7.
- [ ] **Step 5:** Write the note with an "Open for the maintainer" part: the 30 % of the assumed belt, the bare belt of the example, the 10 % floor. Commit
  `docs: results of the measured forest density`.
