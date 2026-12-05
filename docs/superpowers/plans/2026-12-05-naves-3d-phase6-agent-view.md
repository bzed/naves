<!--
SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 3D Phase 6: The Agent's 3D View Tool Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An MCP tool `render_3d` that returns a PNG of the 3D scene from a camera the agent gives, or from what the
user sees now in the GUI.

**Architecture:** The tool builds the same `naves_render::Scene` the GUI builds (terrain the game gets, drape and
layers, objects as far as the phases before it draw them), places a `Camera` from the arguments and calls
`OffscreenRenderer::render` inside `spawn_blocking`. "What the user sees" comes from the GUI host over the existing
editor bridge (`mcp/editor.rs`), which reports the 3D camera when the 3D view is active.

**Tech Stack:** Rust 1.99; `naves-render` (`Scene`, `Camera`, `OffscreenRenderer`), `naves` MCP (`mod.rs`,
`editor.rs`, `host.rs`), `rmcp` as used today.

**Spec:** `docs/superpowers/specs/2026-12-01-3d-view-design.md` 5.10 (first paragraph), 7 (phase 6); spike note
`docs/research/2026-11-06-3d-view.md` section 4. Phase 2 (merged) gives everything it needs; objects appear once
phases 3/4 land, with no change here.

## Global Constraints

- AGENTS.md in full. No surface, no window: offscreen only; CPU work and the render in `spawn_blocking`; never hold a
  `std::sync::Mutex` across `.await`.
- Without an adapter: a tool error saying "no graphics adapter (a GPU or lavapipe) is available", not a panic.
- Read-only: no approval needed in approval mode.
- `size_px` ≤ 2048 on the long side (as `render_topdown`), default 1024 × 576.
- Positions in map metres from the south-west corner (as every other tool); heights in map metres.

## Review Focus

1. **A camera under the terrain or inside the sky box**: expected the camera is lifted to 2 m above the ground at its
   position and the response says so. Test `a_camera_below_ground_is_lifted_and_says_so`.
2. **`target` equal to `position`, or a NaN coordinate**: expected an argument error naming the field. Test
   `degenerate_or_nan_cameras_are_argument_errors`.
3. **`camera: "user"` while the GUI is closed or showing the 2D map**: expected a tool error saying there is no 3D view
   to copy, and how to give a camera. Test `user_camera_without_a_3d_view_is_an_error`.
4. **Many concurrent calls**: expected one renderer at a time (a semaphore), others wait; no device per call leak.
   Test `concurrent_calls_render_one_at_a_time`.
5. **A project without a built terrain**: expected the edited DEM is drawn (as the view does) and the response says
   which terrain it is. Test `without_a_build_the_dem_is_drawn_and_named`.

---

### Task 1: Camera from arguments

**Files:** Modify `crates/naves-render/src/camera.rs`; Test `crates/naves-render/tests/camera.rs`

**Interfaces:**
- Produces: `pub fn Camera::look(position: [f64; 3], target: [f64; 3], fov_deg: f64) -> Result<Camera, CameraError>`
  (`CameraError::Degenerate`, `::NotFinite { field }`), and `pub fn Camera::clamp_above(&mut self, ground: &dyn Ground,
  min_m: f64) -> bool` (true when it moved the camera).

- [ ] **Step 1: failing tests**: `look_points_the_camera_at_the_target`, `degenerate_or_nan_cameras_are_argument_errors`,
  `a_camera_below_ground_is_lifted_and_says_so`.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5:** Commit `feat: a camera from a position and a target`.

### Task 2: The tool

**Files:** Modify `crates/naves/src/mcp/mod.rs` (`render_3d`), `crates/naves/src/mcp/host.rs` (scene from `MapData`,
same code path as the GUI's `TerrainViewport` scene build — move that into a shared function if it is GUI-only today),
`crates/naves/src/mcp/editor.rs` (`current_3d_camera()`), `crates/naves/src/gui/agent_server.rs` (answers it),
`crates/naves/src/mcp/guide.md`, agent chat tool list, manual (MCP page), CHANGELOG; Test `crates/naves/tests/mcp.rs`

**Interfaces:**
- `render_3d { camera: { position: [x, y, z], target: [x, y, z], fov_deg?: 60 } | "user", size_px?: [w, h],
  layers?: same values as render_topdown }` → PNG + JSON `{ terrain: "built" | "dem", lifted: bool, camera }`.

- [ ] **Step 1: failing tests** (GPU tests run on lavapipe in CI): `render_3d_returns_a_png_of_the_requested_size`,
  `user_camera_without_a_3d_view_is_an_error`, `user_camera_copies_the_gui_camera` (fake editor host),
  `concurrent_calls_render_one_at_a_time`, `without_a_build_the_dem_is_drawn_and_named`,
  `without_an_adapter_it_is_a_tool_error`, `render_3d_needs_no_approval`.
- [ ] **Step 2–4:** FAIL → implement → PASS; `make check`.
- [ ] **Step 5:** Commit `feat: agents can render the 3D view from any camera`.
