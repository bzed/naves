// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Náves 3D view: the camera, the terrain tiles and the wgpu renderer.
mod camera;
mod gpu;
mod objects;
mod terrain;
pub use camera::{Camera, CameraInput, Ground, Ray, ViewPreset};
/// The vector types of the camera, so that users need no `glam` of their own.
pub use glam::{DVec2, DVec3};
pub use gpu::{
    AMBIENT, DEPTH_CLEAR, Drape, MAX_LAYERS, OffscreenRenderer, RenderError, Renderer,
    SUN_ELEVATION_DEG, Scene, render_offscreen,
};
pub use objects::{
    Hit, Instance, ObjectKey, Objects, Picked, StandInKind, Tile, pick, visible_tiles,
};
pub use terrain::{Terrain, TileDraw, TileMesh};
