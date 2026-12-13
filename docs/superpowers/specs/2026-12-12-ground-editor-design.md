<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: editing the ground cover

Status: design, 2026-12-12. Builds on `2026-12-12-ground-soft-edges-design.md` (the edge width field) and on the
terrain edits of `2026-11-27-editing-design.md` (5.4: strokes and shapes in real-world terms).

## 1. Intent

The ground class of a cell comes from OSM, the land cover and the slope, altitude and snow rules. That default does not
always fit: a map maker wants a place paved, or grassy, or bare, for reasons of play or looks. Maintainer
(2026-12-12): **the ground cover of cells must be changeable in the GUI, and the change must survive** rebuilds,
changes of the map area and changes of the source data. The brush also changes **how hard the mask's edges are**
(the edge width of the companion design) — with or without changing the class underneath.

Today the Ground level only shows: shares per class, the sources, and the class at a clicked point. It has no tools.

## 2. Goals, non-goals, anti-goals

- Goals:
  - paint a class with a brush, and fill a drawn area with a class;
  - change the edge width (hard ↔ soft) with the same brush and areas, with or without a class;
  - an eraser that returns cells to the automatic class (and the default edge width);
  - edits win over every automatic source except the road beds (5.2) and survive area moves and resizes, DEM and
    source changes;
  - an edit always shows in the game: a painted class gets a slot in its tile.
- Non-goals: flattening or shaping the ground (the terrain tools do that); placing vegetation (vegetation plan);
  changing roads or lots (a car park remains an OSM lot; painting tarmac only changes the ground cover).
- Anti-goals: edits stored per cell or per pixel (they would not survive an area change); edits that silently vanish
  (a painted class merged away, an edit off the map without a word).

## 3. Constraints

- Positions in WGS84 `(lat, lon)`, sizes in real metres times `scale.horizontal`, as the terrain edits
  (`edits/terrain.rs`).
- Untrusted file: counts, lengths and numbers checked on parse (limits as in `edits/terrain.rs`).
- A tile has four slots (`tile_palette`).
- Left-hand shortcuts (left half of a split keyboard); dark, colourblind-safe GUI chrome; map items keep the DayZ look.
- Every UI task starts with the `/frontend-design:frontend-design` skill (AGENTS.md).

## 4. Approaches

- **A. Areas only**: closed ways tagged `naves:ground=<class>` in `edits/ways.toml`. Precise, but clumsy for
  touch-ups.
- **B. Areas and a brush** (chosen by the maintainer, 2026-12-12): both, stored as strokes and areas in lat/lon, applied
  in order, last wins.
- **C. A per-cell override grid**: exact but breaks on any area change. Dropped.

## 5. The design

### 5.1 Storage: `edits/ground.toml`

One ordered list of edits with a shared id counter `next_id`, applied in ascending id order (as `terrain.toml`).

```toml
next_id = 3

[[stroke]]
id = 1
points = [[47.5931, 12.9874], [47.5932, 12.9879]]  # lat, lon
radius_m = 6.0                                      # real metres
class = "tarmac"    # a class name, "auto" (eraser), or absent: keep the class
edge_m = 0.0        # map metres, "auto" (default width), or absent: keep the edge
by = "user"

[[area]]
id = 2
ring = [[47.59, 12.98], [47.59, 12.99], [47.60, 12.99]]
class = "meadow"
by = "ai"
```

- An edit must set `class`, `edge_m` or both; parse rejects one with neither.
- Class names are the `SurfaceClass` names in snake_case; unknown names are a parse error (the file came from a newer
  Náves or was hand-edited wrong).
- `edge_m` uses the range of `[ground] edge_m` (0–32 m).
- Limits: `MAX_STROKES`, `MAX_STROKE_POINTS`, `RADIUS_M` as the terrain file; areas like terrain shapes
  (`MAX_SHAPES`, `MAX_SHAPE_POINTS`, at least 3 distinct points).
- Saved atomically; written in id order, so the file diffs well.
- `[my call]`: a separate file, not `terrain.toml` (different stage, different undo history, terrain parse stays as is)
  and not `ways.toml` (a ground area is not an OSM way and has no tags to classify).

### 5.2 Applying

**Where in the build** (maintainer, 2026-12-12): the build paints the decided ground, then lots, then paths, then road
beds (`generate.rs:2392-2422`). Ground edits go **after the paths and before the road beds**: they win over the
decided ground, lots and paths; the road beds are painted last and stay hard, because clutter grows from the ground
class, not from the road object, and grass must not stand on the road. The function that applies the edits lives in
`naves-core`; `generate.rs` calls it between `paint_paths_with` and `paint_roads`.

**In the GUI and MCP**: their grids come from `project_surfaces*` (`gui/worker.rs:195,229,314`, `mcp/host.rs:659`),
which have no lots, paths or road beds. The edits are applied on that base there **[my call]**; the GUI therefore
shows edits over the decided ground only, as it shows the ground today. Moving lot, path and road-bed painting into
`naves-core` so the GUI shows them too is a separate task. Every terrain preview recomputes the surfaces and replays the
ground edits. The MCP cache is invalidated when `edits/ground.toml` changes, not only by the OSM copy
(`mcp/host.rs:654`).

Steps:

1. keep a copy of the class grid as it is before the edits (in the build: after the paths) for the eraser;
2. replay the edits in id order. A stroke covers every cell whose centre is within `radius_m · scale.horizontal` of its
   polyline (capsules between consecutive points; a radius below half a cell still covers the one nearest cell). An
   area covers every cell whose centre is inside its ring (`SurfaceGrid::fill_polygon`'s rule).
   For each covered cell: `class = Some(c)` sets it, `class = auto` restores the copy's class, absent keeps it; the
   same for `edge_m` against the project default;
3. record per cell whether an edit set its class (a bit grid, for 5.3).

Parts off the map are clipped. An edit entirely off the map is kept in the file and reported
(`ground_edit_off_map`, information), so an area move that brings it back works.

The result is the `SurfaceGrid` and `EdgeGrid` the later stages use (road beds, shares, layers). The edited-cell bit
grid travels with them to `build_layers` (memory: one bit or byte per cell; the builder may store only the edited
cells' tiles).

**Units in one edit**: `radius_m` is real metres times `scale.horizontal` (like the terrain brush), `edge_m` is map
metres (like `[ground] edge_m`). The GUI shows both as map metres; the manual and the MCP tool descriptions say so,
and a test covers a project with `scale.horizontal = 0.5`.

### 5.3 Edited classes get a slot

`tile_counts` (`layers.rs:693`) also counts edited cells per class, and the public `tile_palette` (`layers.rs:506`)
takes both counts. A class gets priority when its **edited** cells in the tile cover at least **16 m² of map
area** **[my call]**: such classes rank before the others (by edited count, then by total count, then by
`SurfaceClass::ALL` order). A smaller edit does not push a large class out of its slot; it is drawn as today
(possibly merged) and, if merged, reported. More than four priority classes in a tile: the rest are merged as today.
Both cases give `ground_edit_merged` (warning, with the tile and the classes).

### 5.4 GUI: the Ground level

Starts with the frontend-design skill. Shape:

- **Rail tools**: Brush (`B`), Area (`V`: clicks make a ring, a drag a rectangle, Alt+drag a circle, as the
  existing Area tool), Select (as now: reads the class, and selects an area edit under the cursor). `B` and `V` are
  bound to `ToolId::BRUSH` and `ToolId::AREA` (`gui/shortcuts.rs:423-433`) and the terrain brush code is tied to
  `BrushTool` and `TerrainEdits` (`gui/edit/brush.rs:73-84`): the Ground level gets its own `ToolDef`s with their own
  event handlers and settings (same keys, per-level dispatch); if the shortcut table cannot bind one key to two
  levels' tools, new `ToolId`s. The builder checks which.
- **Selector** (the item selector of the editing design): the ground classes with their colour swatch and name, plus
  **Automatic** (the eraser's class). Picking one sets the class of the next stroke or area.
- **Tool settings** (status line / settings, like the terrain brush): radius (`,` and `.`, Ctrl for fine), **Class**
  on/off ("change the class"), **Edge** on/off with a slider from *hard* (0) to *soft* (32 m) and an *Automatic*
  choice. Shift while painting = eraser (class and edge back to automatic).
- **Map**: the Ground level's map draws the classes (as now) and, while the level is active, the edited cells with a
  thin outline **[my call]**, so edits can be seen. Strokes draw live (a preview re-applying the edits on the
  affected cells of the cached automatic grid); the shares in the panel follow on release.
- **Properties** of a selected area: class, edge, delete. Strokes are not selectable; they are undone (Ctrl+Z) or
  painted over / erased **[my call]** (as terrain strokes).
- **Undo**: one stroke or one area is one step; saved with the other edits (F5 rebuilds).
- The panel's *Ground cover* section gains a line "Edited: N areas, M strokes" **[my call]**; the shares there are a
  256² sample (`gui/stack.rs:104`) and do not show small edits.

### 5.5 MCP (agent chat)

Tools mirroring the terrain ones: `ground_list`, `ground_stroke_add`, `ground_area_add`, `ground_area_change`,
`ground_delete`, with the same JSON style (map points in metres, as `terrain_stroke_add`). `by = "ai"` on what they
add.

### 5.6 Survival

| Change | What happens |
|---|---|
| rebuild | edits replayed; same result |
| centre moved, map enlarged/shrunk | lat/lon re-projected onto the new grid; parts off the map clipped, whole edits off the map reported and kept |
| terrain size / scale changed | radius scaled by `scale.horizontal`, cells re-covered at the new resolution |
| OSM or land cover changed | edits still win; eraser restores the *new* automatic class |
| DEM changed | nothing (ground edits do not depend on height; the snow line acts before the edits) |

## 6. Testing

- `naves-core` integration tests: parse limits and errors (fuzz target for `edits/ground.toml` with seeds); apply order
  (later wins), eraser, edge-only and class-only edits, area move/resize survival (same lat/lon edit on two projects
  with shifted centres covers the same ground), off-map report.
- `naves-export`: an edited class in a crowded tile gets a slot; `ground_edit_merged` with five edited classes.
- GUI tests (egui_kittest, as the existing `gui/tests`): brush stroke adds one edit and one undo step; Area fills;
  Shift erases; settings shortcuts.
- MCP tests for the five tools.
- Game check: a painted tarmac patch and a hard-edged area, photographed.

## 7. Docs and changelog

Manual: the Ground level's tools, `edits/ground.toml` in the project file reference, MCP tools in the agent guide;
`CHANGELOG.md`.

## 8. Phases

1. Store and apply (no GUI): file, parse, apply, palette priority, reports, CLI build. Needs the soft-edges design's
   `EdgeGrid` (its phases 1–2) for `edge_m`; the class part can come first if the soft edges are late.
2. GUI tools.
3. MCP tools.

## 9. Left to the builder

Preview update strategy; outline drawing; exact setting widgets (after the frontend-design skill); report wording.

## 10. Review

Reviewed 2026-12-12 (builder check and technical review by a second model). Folded in: build order (edits after
paths, before road beds; maintainer's choice), the GUI/MCP base without lots and roads, MCP cache invalidation,
palette priority threshold, per-level tool dispatch, units.

## 11. Designer's calls to check

1. Separate `edits/ground.toml`.
2. Edited classes rank first in a tile's palette from 16 m² of edited area; smaller or more than four → warning.
3. GUI and MCP show edits over the decided ground without lots, paths and road beds (as today); bringing those into
   the GUI is a separate task.
4. Strokes undo-only, areas selectable.
5. Edited cells outlined on the Ground level's map; "Edited: N areas, M strokes" in the panel.
6. Shift = eraser for both class and edge.
