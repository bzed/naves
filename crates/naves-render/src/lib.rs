// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Náves 3D view: the camera, the terrain tiles and the wgpu renderer.
mod camera;
mod choose;
mod gpu;
mod models;
mod models_gpu;
mod objects;
mod objects_gpu;
mod terrain;
pub use camera::{Camera, CameraInput, Ground, Ray, ViewPreset};
pub use choose::{Chosen, MIN_PIXELS, TRIANGLE_BUDGET, choose_models};
/// The vector types of the camera, so that users need no `glam` of their own.
pub use glam::{DVec2, DVec3};
pub use gpu::{
    AMBIENT, DEPTH_CLEAR, Drape, LoadedModels, MAX_LAYERS, OffscreenRenderer, RenderError,
    Renderer, SUN_ELEVATION_DEG, Scene, render_offscreen,
};
pub use models::{
    MAX_TEXTURE_SIDE, MeshError, MeshSurface, ModelMesh, ModelTexture, ModelVertex, SurfaceLook,
    TextureUse,
};
pub use objects::{
    Hit, Instance, Marks, ObjectKey, ObjectSet, Objects, Picked, StandInKind, Tile, Tiling, pick,
    visible_tiles,
};
pub use objects_gpu::ObjectLook;
pub use terrain::{Terrain, TileDraw, TileMesh};
