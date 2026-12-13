<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Náves: soft edges between ground classes

Status: design, 2026-12-12. Companion: `2026-12-12-ground-editor-design.md` (the editor changes the edge width per
place; this design makes the width exist).

## 1. Intent

Every border between two ground classes is a hard line in the game today: each mask pixel (0.83 m) selects exactly one
of the tile's four materials, and the ground grid is coarser than the mask, so a border is also a staircase of cells.
The game check of 2026-12-12 showed it at the snow line of the Watzmann (snow against rock) and the palette test of
`docs/formats/terrain-layers.md` at tile seams. From a distance (beyond `noDetailDist`, 65 m) the satellite image is
drawn and the edges are not visible; up close they look artificial.

Maintainer (2026-12-12): **the mask is smooth by default**; the ground editor's brush can make it harder (or softer)
in places.

## 2. Goals, non-goals, anti-goals

- Goal: every class border in the mask gets a transition band; up close, the two materials (and their clutter) meet
  over a few metres, not on a line or a staircase.
- Goal: the band width is a value per place (the *edge width*), with one project default, so the ground editor can
  change it (0 = hard).
- Goal: the satellite image (where no imagery covers it) follows the same band.
- Non-goal: changing which class a cell has. Classes, shares, palettes and the `ground_class_merged` report are
  decided from the cells exactly as now.
- Non-goal: blending between tiles' palettes (a tile seam where the two palettes differ stays a seam; it shows only up
  close and only where the palettes differ).
- Anti-goal: a non-reproducible build. Same input, same bytes, also across tile overlaps.
- Anti-goal: a band that brings a class into a tile that its palette does not have (a fifth material).

## 3. Constraints

- A tile has four slots, black/red/green/blue (`mask_rgba`); each pixel picks one by its colour, alpha is ignored.
- Tiles overlap by 16 px; an overlap pixel must get the same result in both tiles, or seams appear. Positions from
  `pixel_pos` (`layers.rs:100`) differ by an ulp between tiles, and slot order is per tile: neither may decide a band
  pixel (5.3, 5.4).
- `SurfaceGrid` is `min(terrain_size·4, 8192)` cells per side (about 1 m on Berchtesgaden at 2048); the mask's pixel
  is about 0.5 m there (0.83 m on Livonia). The band is computed at mask pixel resolution from the cells.
- Masks are converted to DXT5 PAAs with mipmaps (`build.rs:460-482`): a 4×4 block with three or more colours is not
  stored exactly, and lower mips average colours. Neither A nor B below survives that unchecked; the game check
  (5.1) goes through the real conversion.
- Scale: a 2048 map has 1024 tiles and about 268 M mask pixels. The per-pixel work must be O(1) for the pixels far
  from any border (about 95 %).
- Memory: a grid per cell at 8192² is 64 M entries; it is held by the build, the GUI's map data and previews, and the
  MCP cache. One byte per cell at most.

## 4. Approaches

- **A. Mixed pixels (dither)**: in the band each pixel picks one of the classes around it at random, weighted by
  distance; a hash of the pixel's map position makes it reproducible and overlap-safe. Works whatever the game does
  with in-between colours, since every pixel stays a pure slot colour.
- **B. Gradient colours**: write the class weights into the mask's channels (e.g. 50 % red, 50 % black), if the game
  blends the materials by channel weight. Looks best (true blend), but only if the game supports it.
- **C. Noise only on the border line** (jitter the border, still hard): cheap, removes the staircase, but keeps the
  hard line.

**Chosen [my call, to confirm by the game check]:** one weight field for both A and B; a game check decides whether
the mask writes the weights as colours (B) or dithers them (A). If B works, the dither is not built. C is folded in:
the weight field has a slight noise so a band does not follow the cell staircase.

## 5. The design

### 5.1 Game check first (Task 0)

A test map (synthetic, Náves-built, through the **real PNG → PAA conversion** of the build) with tiles whose masks
hold: pure slots; 50/50 red/black; a 0→100 % ramp of red over black across 20 m; a 3-way mix; a two-class and a
three-class dither band. Photographed up close, at 30 m and at 60 m (where a lower mip is used) in the game
(`tools/ingame-check`). Results go to `docs/formats/terrain-layers.md` (*Mask colours*). Outcomes:

- in-between colours blend smoothly → **B**;
- they snap to the nearest slot, or look wrong (dark, missing clutter) → **A**, if its dither bands survive DXT5;
- ambiguous (it blends but the clutter or the colour is wrong, or neither survives the conversion): the photos go to
  the maintainer, who decides; nothing is built before that.

Also record what the clutter does in a blended pixel (none, the dominant class's, or mixed).

### 5.2 The edge width field

- `EdgeGrid`: one `u8` per `SurfaceGrid` cell, the band width in **map metres** at that cell in steps of 0.125 m
  (0 = hard, 255 ≈ 32 m). Map metres **[my call]**: the band is about how textures meet at game scale, not a
  real-world distance. Stored as the default plus the cells that differ is also fine (builder's choice).
- Default: `[ground] edge_m` in `naves.toml`, default **4 m** **[my call; to be tuned after the game check]**, range
  0–32 m (checked on load).
- **Hard by default: the cells painted by paths and road beds** (maintainer, 2026-12-12: the road bed keeps clutter
  off the road, so its edge must not let grass in; a 1 m path would fade in a 4 m band). Lots stay soft **[my
  call]**. No class pair is hard by itself.
- Built in `naves-core` next to `build_surfaces` (a field of `SurfaceBuild` or its own struct). It travels with the
  `SurfaceGrid` everywhere the grid goes: `decide_ground` → `Generated.surfaces` (`generate.rs:179`, `2515`) →
  `build_layers` (`build.rs:1402`); the GUI's `MapData` and terrain previews (`gui/worker.rs:195-320`); the MCP cache
  (`mcp/host.rs:654`). `paint_paths_with` and `paint_roads` set the edge of the cells they paint to 0.

### 5.3 The weight field

**Border pre-pass.** One map-wide pass over the cells marks every cell within `32 m + noise amplitude` of a cell of
another class (a distance transform or a dilation of the class-change cells; one byte or bit per cell). A pixel whose
cell is not marked takes its own class at weight 1 without any further reads: the O(1) path for most of the map.

**Positions.** Every band computation (disc samples, noise, dither threshold) starts from the pixel's **integer global
mask coordinate** (`tx·480 + px − 16`, signed, and the same for rows), converted to metres once. Never from
`pixel_pos` or a tile-local index. Cell lookups in the band use integer cell indices, not `SurfaceGrid::at`'s float
floor.

For a marked pixel at map position `p`, with `w = edge(p)` (the edge width of the cell under `p`):

- `w == 0` or every cell within `w/2 + noise amplitude` has the same class: the pixel's own class, weight 1 (today's
  result). The noise amplitude is part of that radius, so this shortcut and the full path agree.
- otherwise the weight of class `c` is the share of the disc of radius `w/2` around `p` that cells of class `c`
  cover, sampled on a fixed pattern of points (e.g. 16 to 32 points; exact count left to the builder), smoothed with a
  falloff so the centre counts more. A border between two cells with different edge widths uses each pixel's own
  `w` (so the band is asymmetric there; acceptable).
- Classes are then mapped to slots with the tile's `TileSlots` (merged classes add to their target's slot), giving
  up to four slot weights per pixel. No class enters a tile that the palette does not have.
- Noise: the disc's centre is offset by a small, hashed, smooth noise of the map position (amplitude about `w/4`), so
  the band wanders instead of following the staircase.
- Hash input: the pixel's **global** mask coordinate (map position in pixel units), never the tile-local index, so
  overlap pixels agree. Pure integer hash (e.g. a fixed `splitmix64`), no RNG state.

### 5.4 Writing the mask

Both write paths decide on **classes in `SurfaceClass::ALL` order first** and map to the tile's slots last, so an
overlap pixel gives the same ground in both tiles even though their palettes order the slots differently.

- **B**: the class weights are rounded to integers summing to 255 in `SurfaceClass::ALL` order (largest remainder,
  ties by that order), then summed per slot; the red, green and blue channels are slots 1–3, slot 0 (black) is what
  remains.
- **A**: the classes' weights are accumulated in `SurfaceClass::ALL` order; the pixel takes the class whose cumulative
  weight passes a threshold hashed from its global coordinate (an ordered/blue-noise threshold is better than white
  noise; the builder picks), then that class's slot.

### 5.5 Satellite image

Where no imagery covers a pixel, its colour is the weighted mix of the class colours (instead of the pixel's own
class colour), then shaded as now. Imagery pixels are unchanged.

### 5.6 Reports and counts

`tile_counts`, `tile_palette` and `merged`/`pixels` count cell classes as now (the band does not change the palette).
The report gains nothing.

### 5.7 Interfaces

- `build_layers` takes the `EdgeGrid` next to the `SurfaceGrid` (or a struct holding both).
- The GUI's map shows classes as now; the band is not drawn on the 2D map **[my call]** (it is sub-cell detail).

## 6. Testing

- Unit/integration tests in `naves-export/tests/layers.rs`: hard edge (`edge_m = 0`) gives today's masks byte for
  byte; a two-class border gives a band of the right width; overlap pixels of neighbouring tiles agree; the same input
  gives the same bytes; no pixel gets a slot the palette lacks; satellite mix.
- Project parsing: `edge_m` range, default, `deny_unknown_fields` still works.
- Game check after the build: the snow/rock edge on the Watzmann and a forest edge, photographed (Task 0's tool).

## 7. Docs and changelog

`docs/manual/` (project file reference: `[ground] edge_m`; the ground chapter: soft edges), `docs/formats/terrain-
layers.md` (the check's result), `CHANGELOG.md` line.

## 8. Left to the builder

Sample pattern and count, falloff curve, noise function and amplitude, dither threshold pattern; how `EdgeGrid` is
stored (own struct or a field of `SurfaceBuild`).

## 9. Review

Reviewed 2026-12-12 (builder check and technical review by a second model). Folded in: data flow through build, GUI
and MCP cache; overlap safety from integer global coordinates and class-first picking; DXT5 and mips in the game
check; border pre-pass and `u8` storage; paths and road beds hard.

## 10. Designer's calls to check

1. Edge width in map metres, default 4 m, range 0–32 m, `u8` steps of 0.125 m.
2. Lots soft; no class pair hard by itself (tarmac too). Paths and road beds hard (maintainer).
3. The 2D map in the GUI does not draw the band.
4. A game check decides gradient vs dither; only one is built; an unclear result goes to the maintainer.
